using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Skylight.Core;

namespace Skylight;

/// <summary>Shows how far pairing with a host is.</summary>
public sealed partial class PairView : UserControl {
  public PairView() => InitializeComponent();

  public void ShowCode(PairingCode code) {
    foreach (var digit in code.Check + code.Proof) {
      Digits.Children.Add(new Border {
        Width = 38, Height = 52, CornerRadius = new(4), BorderThickness = new(1), Margin = new(Digits.Children.Count == 4 ? 14 : 0, 0, 0, 0),
        Background = (Brush)Application.Current.Resources["ControlFillColorDefaultBrush"], BorderBrush = (Brush)Application.Current.Resources["ControlStrokeColorDefaultBrush"],
        Child = new TextBlock { Text = digit.ToString(), FontSize = 28, FontWeight = new(600), HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center },
      });
    }
    AutomationProperties.SetName(Digits, "Pairing code " + string.Join(' ', (code.Check + code.Proof).AsEnumerable()));
    Contacting.Visibility = Visibility.Collapsed;
    Waiting.Visibility = Visibility.Visible;
  }

  public void ShowProblem(string text) {
    Contacting.Visibility = Waiting.Visibility = Visibility.Collapsed;
    Problem.Message = text;
    Problem.IsOpen = true;
  }
}
