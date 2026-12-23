using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Markup;

namespace Skylight;

/// <summary>One setting with its explanation on the left and a control on the right, as in Windows' own settings.</summary>
[ContentProperty(Name = nameof(Control))]
public sealed partial class SettingRow : UserControl {
  public string Glyph { get; set; } = "";
  public string Title { get; set; } = "";
  public string Detail { get; set; } = "";
  public Visibility HasDetail => Detail.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
  public FrameworkElement? Control { get; set; }

  public SettingRow() {
    InitializeComponent();
    Loading += (_, _) => {
      if (Control == null) return;
      AutomationProperties.SetName(Control, Title);
      AutomationProperties.SetHelpText(Control, Detail);
    };
  }
}
