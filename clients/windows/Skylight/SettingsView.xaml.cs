using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Skylight.Core;

namespace Skylight;

/// <summary>Page with the user's settings.</summary>
public sealed partial class SettingsView : UserControl {
  /// <summary>The user changed something.</summary>
  public event Action<Settings>? Changed;
  private bool filling;

  public SettingsView() {
    InitializeComponent();
    filling = true;  // the slider moves its value into the range
    Quality.ItemsSource = Core.Quality.All.Select(q => q.Name).ToList();
    (Scroll.Maximum, Scroll.Minimum) = (Settings.MaxScrollSpeed, Settings.MinScrollSpeed);
    filling = false;
  }

  public void Show(Settings settings) {
    filling = true;
    Quality.SelectedIndex = Core.Quality.IndexOf(settings.BitrateKbps);
    Fullscreen.IsOn = settings.Fullscreen;
    Statistics.IsOn = settings.Statistics;
    Awake.IsOn = settings.KeepAwake;
    Scroll.Value = settings.ScrollSpeed;
    ScrollText.Text = $"{settings.ScrollSpeed} %";
    Sound.IsOn = settings.Sound;
    Copying.IsOn = settings.Clipboard;
    filling = false;
  }

  private void Change(object sender, RoutedEventArgs e) => Report();

  private void ChangeScroll(object sender, RangeBaseValueChangedEventArgs e) {
    ScrollText.Text = $"{e.NewValue:F0} %";
    Report();
  }

  private void Report() {
    if (filling) return;
    Changed?.Invoke(new() {
      BitrateKbps = Core.Quality.All[Math.Max(0, Quality.SelectedIndex)].Kbps, Fullscreen = Fullscreen.IsOn, Statistics = Statistics.IsOn, KeepAwake = Awake.IsOn,
      ScrollSpeed = (int)Scroll.Value, Sound = Sound.IsOn, Clipboard = Copying.IsOn,
    });
  }
}
