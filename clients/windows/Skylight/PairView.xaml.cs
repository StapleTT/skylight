using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace Skylight;

/// <summary>Takes the code that a host shows, and tells how far pairing is.</summary>
public sealed partial class PairView : UserControl {
  /// <summary>The user entered all six digits.</summary>
  public event Action<string>? Entered;

  public PairView() => InitializeComponent();

  /// <summary>The host shows its code now.</summary>
  public void AskForCode() {
    Contacting.Visibility = Visibility.Collapsed;
    Asking.Visibility = Code.Visibility = Visibility.Visible;
    Code.Focus(FocusState.Programmatic);
  }

  private void OnCode(object sender, TextChangedEventArgs e) {
    var digits = string.Concat(Code.Text.Where(char.IsAsciiDigit));
    if (digits.Length != 6 || Code.IsReadOnly) return;
    Code.IsReadOnly = true;
    Problem.IsOpen = false;
    Entered?.Invoke(digits);
  }

  /// <summary>Tell what went wrong. The user can correct the code if there is one.</summary>
  public void ShowProblem(string text) {
    Contacting.Visibility = Visibility.Collapsed;
    Code.IsReadOnly = false;
    Code.SelectAll();
    Problem.Message = text;
    Problem.IsOpen = true;
  }

#if TESTING
  /// <summary>Enter a code as the user would.</summary>
  public void Type(string code) => Code.Text = code;
#endif
}
