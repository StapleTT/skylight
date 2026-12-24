using System.Text;
using System.Text.RegularExpressions;

namespace Skylight.Core;

/// <summary>Text as one line, as src/clipboard.rs has it.</summary>
public static partial class ClipboardText {
  /// <summary>Largest text in UTF-8 bytes, the same as the host's.</summary>
  public const int Limit = 1 << 20;

  public static string Escape(string text) => text.Replace("\\", "\\\\").Replace("\n", "\\n").Replace("\r", "\\r");

  public static string Unescape(string line) => Escaped().Replace(line, m => m.Groups[1].Value switch { "n" => "\n", "r" => "\r", var other => other });

  [GeneratedRegex(@"\\(.)")]
  private static partial Regex Escaped();
}

/// <summary>Keeps this PC's clipboard and the host's the same, without sending text back where it came from.</summary>
/// <param name="send">Sends text to the host.</param>
/// <param name="write">Puts text on this PC's clipboard.</param>
public sealed class ClipboardSync(Action<string> send, Action<string> write) {
  private string? shared;  // text both sides already have

  /// <summary>The host copied text.</summary>
  public void FromHost(string text) {
    text = Lines(text);
    if (text == shared) return;
    shared = text;
    write(text.Replace("\n", "\r\n"));
  }

  /// <summary>This PC has text on its clipboard.</summary>
  public void FromHere(string text) {
    text = Lines(text);
    if (text.Length == 0 || text == shared || Encoding.UTF8.GetByteCount(text) > ClipboardText.Limit) return;
    shared = text;
    send(text);
  }

  /// <summary>Line ends as the host uses them.</summary>
  private static string Lines(string text) => text.Replace("\r\n", "\n");
}
