using System.Collections.ObjectModel;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Skylight.Core;
using Windows.Win32;
using Windows.Win32.Foundation;

namespace Skylight;

/// <summary>Start page: the user's hosts, and the ones on the local network.</summary>
public sealed partial class HomeWindow : Window {
  private readonly HostStore store = new(App.Testing ? Path.Combine(Path.GetTempPath(), "skylight-test") : HostStore.UserFolder);
  private readonly HostBrowser browser = new();
  private readonly ObservableCollection<HostCard> hosts = [], found = [];
  private readonly SemaphoreSlim dialogs = new(1);  // Windows shows one at a time
  private List<FoundHost> announced = [];
  private HashSet<HostAddress> online = [];
  private TaskCompletionSource look = new();
  private StreamController? stream;
  private Guid connecting;
  private bool closed;

  private HWND Handle => (HWND)WinRT.Interop.WindowNative.GetWindowHandle(this);

  public HomeWindow() {
    InitializeComponent();
    ExtendsContentIntoTitleBar = true;
    SetTitleBar(Bar);
    AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory, "skylight.ico"));
    var unit = PInvoke.GetDpiForWindow(Handle) / 96.0;
    AppWindow.Resize(new((int)(800 * unit), (int)(560 * unit)));
    if (AppWindow.Presenter is OverlappedPresenter presenter) (presenter.PreferredMinimumWidth, presenter.PreferredMinimumHeight) = ((int)(420 * unit), (int)(400 * unit));
    AppWindow.Closing += OnClosing;
    Hosts.ItemsSource = hosts;
    Found.ItemsSource = found;
    Preferences.Changed += settings => {
      store.Settings = settings;
      Keep();
    };
    Refresh();
    browser.Changed += list => DispatcherQueue.TryEnqueue(() => {
      announced = list;
      look.TrySetResult();
    });
    browser.Start();
    _ = WatchAsync();
  }

  /// <summary>Show the page again, in front.</summary>
  public void BringBack() {
    closed = false;
    AppWindow.Show();
    if (AppWindow.Presenter is OverlappedPresenter { State: OverlappedPresenterState.Minimized } presenter) presenter.Restore();
    Activate();
    PInvoke.SetForegroundWindow(Handle);
  }

  private void OnClosing(AppWindow window, AppWindowClosingEventArgs args) {
    if (stream == null) {
      Application.Current.Exit();
      return;
    }
    // The stream goes on, and skylight quits after it.
    args.Cancel = true;
    closed = true;
    window.Hide();
  }

  /// <summary>Keep track of which hosts answer.</summary>
  private async Task WatchAsync() {
    while (true) {
      look = new();
      if (stream == null) {
        HostAddress[] addresses = [.. store.List.Hosts.Select(h => h.Address).Concat(announced.Select(h => h.Address)).Distinct()];
        var answers = await Task.WhenAll(addresses.Select(HostBrowser.AnswersAsync));
        online = [.. addresses.Zip(answers).Where(a => a.Second).Select(a => a.First)];
        Refresh();
      }
      await Task.WhenAny(Task.Delay(4000), look.Task);
    }
  }

  /// <summary>Show the current state of all hosts.</summary>
  private void Refresh() {
    Sync(hosts, store.List.Hosts, true);
    // Windows can take long to notice that an announced host is gone.
    Sync(found, [.. announced.Where(h => online.Contains(h.Address) && !store.List.Has(h)).Select(h => new SavedHost(Guid.Empty, h.Name, h.Address))], false);
    Hosts.Visibility = hosts.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
    FoundTitle.Visibility = found.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
    Empty.Visibility = hosts.Count + found.Count > 0 || InSettings ? Visibility.Collapsed : Visibility.Visible;
  }

  private void Sync(ObservableCollection<HostCard> cards, IReadOnlyList<SavedHost> wanted, bool saved) {
    static bool Same(SavedHost a, SavedHost b) => (a.Id, a.Address) == (b.Id, b.Address);
    foreach (var card in cards.Where(c => !wanted.Any(h => Same(h, c.Host))).ToList()) cards.Remove(card);
    for (var i = 0; i < wanted.Count; i++) {
      // Cards that stay keep the keyboard focus.
      if (i >= cards.Count || !Same(cards[i].Host, wanted[i])) cards.Insert(i, new(wanted[i], saved));
      cards[i].Update(wanted[i], online.Contains(wanted[i].Address), saved && connecting == wanted[i].Id, stream != null);
    }
    while (cards.Count > wanted.Count) cards.RemoveAt(cards.Count - 1);
  }

  private bool InSettings => Preferences.Visibility == Visibility.Visible;

  private void ShowSettings(bool on) {
    if (on) Preferences.Show(store.Settings);
    Preferences.Visibility = on ? Visibility.Visible : Visibility.Collapsed;
    Start.Visibility = on ? Visibility.Collapsed : Visibility.Visible;
    Bar.IsBackButtonVisible = on;
    Refresh();
    if (on) Preferences.Focus(FocusState.Programmatic); else Gear.Focus(FocusState.Programmatic);
  }

  private void OpenSettings(object sender, RoutedEventArgs e) => ShowSettings(true);

  private void CloseSettings(TitleBar sender, object e) => ShowSettings(false);

  private void LeaveSettings(KeyboardAccelerator sender, KeyboardAcceleratorInvokedEventArgs e) {
    if (!InSettings) return;
    e.Handled = true;
    ShowSettings(false);
  }

  /// <summary>List the bitrate limits in a host's menu, with the current one marked.</summary>
  private void FillLimits(object? sender, object e) {
    var menu = (MenuFlyout)sender!;
    var host = Host(menu.Target);
    var list = menu.Items.OfType<MenuFlyoutSubItem>().Single().Items;
    list.Clear();
    foreach (var (name, mbps) in Choices.Limits.Select(l => (Choices.LimitName(l), (int?)l)).Prepend(("As in the settings", null))) {
      var item = new RadioMenuFlyoutItem { Text = name, GroupName = "limit", IsChecked = host.LimitMbps == mbps };
      item.Click += (_, _) => {
        store.List.SetLimit(host.Id, mbps);
        Keep();
      };
      list.Add(item);
    }
  }

  private static SavedHost Host(object sender) => ((HostCard)((FrameworkElement)sender).Tag).Host;

  private async void Open(object sender, RoutedEventArgs e) => await OpenAsync(Host(sender));

  private async void PairAgain(object sender, RoutedEventArgs e) => await PairAsync(Host(sender));

  private async void Add(object sender, RoutedEventArgs e) {
    if (await AskAsync("Add host", "Address", "192.168.0.2 or pc.local", "", "Continue", text => HostAddress.Parse(text) != null) is not { } text) return;
    var address = HostAddress.Parse(text)!;
    await PairAsync(SavedHost.New(address.Host, address));
  }

  private async void Rename(object sender, RoutedEventArgs e) {
    var host = Host(sender);
    if (await AskAsync("Rename host", "Name", "", host.Name, "Rename", text => text.Trim().Length > 0) is not { } name) return;
    store.List.Rename(host.Id, name);
    Keep();
  }

  private async void Remove(object sender, RoutedEventArgs e) {
    var host = Host(sender);
    var sure = new ContentDialog {
      Title = $"Remove “{host.Name}”?", Content = "You need a new pairing code to use it from this PC again.",
      PrimaryButtonText = "Remove", CloseButtonText = "Cancel", DefaultButton = ContentDialogButton.Close,
    };
    if (await ShowAsync(sure) != ContentDialogResult.Primary) return;
    store.List.Remove(host.Id);
    Keep();
  }

  /// <summary>Save the hosts and settings after a change.</summary>
  private bool Keep() {
    var kept = true;
    try {
      store.Write();
    } catch (Exception e) when (e is IOException or UnauthorizedAccessException) {
      Log.Write($"cannot save: {e.Message}");
      kept = false;
      _ = ShowAsync(new() { Title = "Your changes could not be saved", Content = e.Message, CloseButtonText = "OK" });
    }
    Refresh();
    look.TrySetResult();
    return kept;
  }

  private async Task<ContentDialogResult> ShowAsync(ContentDialog dialog) {
    await dialogs.WaitAsync();
    try {
      dialog.XamlRoot = Page.XamlRoot;
      dialog.Style = (Style)Application.Current.Resources["DefaultContentDialogStyle"];
      return await dialog.ShowAsync();
    } finally {
      dialogs.Release();
    }
  }

  /// <summary>Ask for a line of text. Returns null when the user cancels.</summary>
  private async Task<string?> AskAsync(string title, string label, string example, string text, string action, Func<string, bool> isGood) {
    var box = new TextBox { Header = label, PlaceholderText = example, Text = text, IsSpellCheckEnabled = false, MinWidth = 320 };
    box.SelectAll();
    var dialog = new ContentDialog { Title = title, Content = box, PrimaryButtonText = action, CloseButtonText = "Cancel", DefaultButton = ContentDialogButton.Primary, IsPrimaryButtonEnabled = isGood(text) };
    box.TextChanged += (_, _) => dialog.IsPrimaryButtonEnabled = isGood(box.Text);
    return await ShowAsync(dialog) == ContentDialogResult.Primary ? box.Text : null;
  }

  /// <summary>Pair with a host by the code it shows. Returns the host, or null when it did not work.</summary>
  private async Task<SavedHost?> PairAsync(SavedHost host) {
    while (true) {
      var view = new PairView();
      using var client = new PairingClient(host.Address);
      using var stop = new CancellationTokenSource();
      SavedHost? paired = null;
      var dialog = new ContentDialog { Title = $"Pair with “{host.Name}”", Content = view, PrimaryButtonText = "New code", CloseButtonText = "Cancel" };
      async Task Try(Func<Task> work) {
        try {
          await work();
        } catch (Exception e) when (!stop.IsCancellationRequested) {
          Log.Write($"pairing failed: {e}");
          view.ShowProblem(PairingClient.Explain(e));
        } catch (OperationCanceledException) {
          // The user closed the dialog.
        }
      }
      dialog.Opened += (_, _) => _ = Try(async () => {
        await client.ShowCodeAsync(stop.Token);
        view.AskForCode();
      });
      view.Entered += code => _ = Try(async () => {
        var result = await client.PairAsync(code, stop.Token);
        var known = host.Id == Guid.Empty ? host with { Id = Guid.NewGuid() } : host;
        if (result.Name is { Length: > 0 } name && known.Name == known.Address.Host) known = known with { Name = name };  // added by its address
        paired = store.List.Save(known with { Fingerprint = result.Fingerprint, Token = HostStore.Protect(result.Token) });
        online.Add(host.Address);
        dialog.Hide();
      });
#if TESTING
      pairing = view;
#endif
      var answer = await ShowAsync(dialog);
      stop.Cancel();
      if (paired != null) return Keep() ? paired : null;
      if (answer != ContentDialogResult.Primary) return null;
    }
  }

  private async Task OpenAsync(SavedHost host) {
    if (stream != null) return;
    if (host.Fingerprint is not { } fingerprint || HostStore.Unprotect(host.Token) is not { } token) {
      await PairAsync(host);
      return;
    }
    connecting = host.Id;
    stream = new(host.Name, host.Address, fingerprint, token, host.LimitMbps ?? store.Settings.LimitMbps, store.Settings);
    stream.Opened += () => DispatcherQueue.TryEnqueue(() => {
      connecting = default;
      Refresh();
    });
    Refresh();
    var (end, text) = await stream.RunAsync();
    stream = null;
    connecting = default;
    Refresh();
    look.TrySetResult();
    if (end == StreamEnd.Closed) {
      if (closed) Application.Current.Exit(); else BringBack();
      return;
    }
    BringBack();
    var problem = new ContentDialog { CloseButtonText = "OK" };
    (problem.Title, problem.Content) = end switch {
      StreamEnd.Unpaired => ($"“{host.Name}” doesn't know this PC", "It was removed there from the paired devices."),
      StreamEnd.Changed => ($"“{host.Name}” has a different certificate", "Someone may be intercepting the connection. Pair again only if you reinstalled skylight on the host."),
      _ => ($"“{host.Name}” disconnected", text),
    };
    if (end is StreamEnd.Unpaired or StreamEnd.Changed) (problem.PrimaryButtonText, problem.CloseButtonText) = ("Pair again", "Cancel");
    if (await ShowAsync(problem) == ContentDialogResult.Primary) await PairAsync(host);
  }
}
