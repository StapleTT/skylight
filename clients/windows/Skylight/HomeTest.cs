#if TESTING
using Skylight.Core;
using Windows.Graphics.Imaging;
using Windows.Win32;
using Windows.Win32.Foundation;
using Windows.Win32.Graphics.Gdi;

namespace Skylight;

public sealed partial class HomeWindow {
  private PairView? pairing;  // the one on screen

  /// <summary>Shows the page in different states with made-up hosts and takes pictures of it.</summary>
  /// <param name="folder">Where the pictures go.</param>
  /// <remarks>With <c>--connect host:port</c> it then pairs with that host, streams for some seconds and quits.</remarks>
  internal async Task TestAsync(string folder) {
    _ = Task.Delay(60000).ContinueWith(_ => Environment.Exit(1));  // nobody answers dialogs here
    try {
      Directory.CreateDirectory(folder);
      foreach (var host in store.List.Hosts.ToList()) store.List.Remove(host.Id);
      store.Settings = new() { Statistics = true, ScrollSpeed = 130 };
      Refresh();
      await Task.Delay(1500);
      Picture(folder, "empty");
      await Task.Delay(5000);  // finds the hosts on the network
      Log.Write($"test: found {string.Join(", ", announced.Select(h => $"{h.Name} {h.Address.Authority} [{string.Join(' ', h.Numeric)}] answers {online.Contains(h.Address)}"))}");
      Picture(folder, "found");
      var desk = store.List.Save(SavedHost.New("Workstation", new("192.0.2.10", 48100)) with { Fingerprint = "00", Token = HostStore.Protect("secret") });
      store.List.Save(SavedHost.New("A host with a rather long name", new("living-room-pc.local", 48990)));
      Log.Write($"test: token {(HostStore.Unprotect(desk.Token) == "secret" ? "survives" : "is lost")}");
      Keep();
      online = [desk.Address];
      Refresh();
      await Task.Delay(300);
      Picture(folder, "hosts");
      ShowSettings(true);
      await Task.Delay(700);
      Picture(folder, "settings");
      ((Microsoft.UI.Xaml.Controls.ScrollViewer)Preferences.Content).ChangeView(null, 10000, null, true);
      await Task.Delay(400);
      Picture(folder, "settings-end");
      Preferences.Changed += _ => Log.Write("test: a setting was changed");
      ((Microsoft.UI.Xaml.Controls.ToggleSwitch)Preferences.FindName("Fullscreen")).IsOn = false;
      await Task.Delay(100);
      Log.Write($"test: saved {new HostStore(Path.Combine(Path.GetTempPath(), "skylight-test")).Settings}");
      ((Microsoft.UI.Xaml.Controls.ToggleSwitch)Preferences.FindName("Fullscreen")).IsOn = true;
      ShowSettings(false);
      var view = new PairView();
      view.AskForCode();
      view.Type("123 45");
      var dialog = new Microsoft.UI.Xaml.Controls.ContentDialog { Title = "Pair with “Workstation”", Content = view, CloseButtonText = "Cancel" };
      _ = ShowAsync(dialog);
      await Task.Delay(700);
      Picture(folder, "code");
      dialog.Hide();
      await Task.Delay(500);
      Add(this, new());
      await Task.Delay(700);
      Picture(folder, "add");
      foreach (var popup in Microsoft.UI.Xaml.Media.VisualTreeHelper.GetOpenPopupsForXamlRoot(Page.XamlRoot)) (popup.Child as Microsoft.UI.Xaml.Controls.ContentDialog)?.Hide();
      await Task.Delay(500);
      if (Environment.GetCommandLineArgs() is [_, _, _, "--connect", var target, ..]) {
        var address = HostAddress.Parse(target)!;
        var trying = PairAsync(SavedHost.New(address.Host, address));
        var code = await App.CodeAsync();
        pairing!.Type(code == "000000" ? "111111" : "000000");
        await Task.Delay(700);
        Picture(folder, "wrong-code");
        pairing.Type(code);
        if (await trying is not { } paired) throw new InvalidOperationException("not paired");
        Log.Write($"test: paired as {paired.Name}, saved {File.ReadAllText(Path.Combine(Path.GetTempPath(), "skylight-test", "hosts.json")).Contains(paired.Fingerprint!)}");
        store.List.SetLimit(paired.Id, 10);
        paired = store.List.Hosts.Single(h => h.Id == paired.Id);
        _ = StreamPicturesAsync(folder);
        await OpenAsync(paired);
        await Task.Delay(500);
        Picture(folder, "after");
        foreach (var (name, broken) in new[] { ("unpaired", paired with { Token = HostStore.Protect(new('0', 64)) }), ("changed", paired with { Fingerprint = new('0', 64) }) }) {
          _ = OpenAsync(broken);
          await Task.Delay(2500);
          Picture(folder, name);
          foreach (var popup in Microsoft.UI.Xaml.Media.VisualTreeHelper.GetOpenPopupsForXamlRoot(Page.XamlRoot)) (popup.Child as Microsoft.UI.Xaml.Controls.ContentDialog)?.Hide();
          await Task.Delay(500);
        }
      }
      Log.Write("test: done");
    } catch (Exception e) {
      Log.Write($"test: {e}");
    }
    Microsoft.UI.Xaml.Application.Current.Exit();
  }

  private async Task StreamPicturesAsync(string folder) {
    await Task.Delay(4000);
    Picture(folder, "stream", (HWND)stream!.Handle);
    await Task.Delay(4500);  // tests drop the connection now
    if (stream != null) Picture(folder, "stream-later", (HWND)stream.Handle);
    await Task.Delay(5500);
    if (stream != null) Picture(folder, "stream-end", (HWND)stream.Handle);
    stream?.Close();
  }

  /// <summary>Save a picture of one window only, also when others cover it.</summary>
  private unsafe void Picture(string folder, string name, HWND window = default) {
    if (window.IsNull) window = Handle;
    PInvoke.GetWindowRect(window, out var area);
    var screen = PInvoke.GetDC(HWND.Null);
    var memory = PInvoke.CreateCompatibleDC(screen);
    var bitmap = PInvoke.CreateCompatibleBitmap(screen, area.Width, area.Height);
    var before = PInvoke.SelectObject(memory, bitmap);
    PInvoke.PrintWindow(window, memory, (Windows.Win32.Storage.Xps.PRINT_WINDOW_FLAGS)2 /* PW_RENDERFULLCONTENT */);
    PInvoke.SelectObject(memory, before);
    var info = new BITMAPINFO { bmiHeader = new() { biSize = (uint)sizeof(BITMAPINFOHEADER), biWidth = area.Width, biHeight = -area.Height, biPlanes = 1, biBitCount = 32 } };
    var pixels = new byte[area.Width * area.Height * 4];
    fixed (byte* start = pixels) PInvoke.GetDIBits(memory, bitmap, 0, (uint)area.Height, start, &info, DIB_USAGE.DIB_RGB_COLORS);
    PInvoke.DeleteObject(bitmap);
    PInvoke.DeleteDC(memory);
    PInvoke.ReleaseDC(HWND.Null, screen);
    _ = SaveAsync(Path.Combine(folder, name + ".png"), pixels, area.Width, area.Height);
  }

  private static async Task SaveAsync(string file, byte[] pixels, int width, int height) {
    using var stream = File.Create(file).AsRandomAccessStream();
    var encoder = await BitmapEncoder.CreateAsync(BitmapEncoder.PngEncoderId, stream);
    encoder.SetPixelData(BitmapPixelFormat.Bgra8, BitmapAlphaMode.Ignore, (uint)width, (uint)height, 96, 96, pixels);
    await encoder.FlushAsync();
  }
}
#endif
