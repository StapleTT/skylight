using System.Text;

namespace Skylight.Core;

/// <summary>Text split over several control messages, as src/browser/session.h describes.</summary>
public static class ClipboardText {
  /// <summary>Largest text in UTF-8 bytes, the same cap as the host's.</summary>
  public const int Limit = 1 << 20;

  /// <summary>Split text into pieces whose messages stay under the host's 64 KiB cap, never inside a character.</summary>
  public static List<string> Chunks(string text, int size = 8192) {
    List<string> pieces = [];
    for (var start = 0; start < text.Length;) {
      var length = Math.Min(size, text.Length - start);
      if (start + length < text.Length && char.IsHighSurrogate(text[start + length - 1])) length--;
      pieces.Add(text.Substring(start, length));
      start += length;
    }
    return pieces;
  }

  /// <summary>Joins pieces from the host.</summary>
  public sealed class Joiner {
    private readonly StringBuilder text = new();
    private int bytes;

    /// <summary>Add a piece. Returns the whole text after the last one, or null when it was empty or over the limit.</summary>
    public string? Add(string piece, bool more) {
      if (bytes <= Limit) {
        text.Append(piece);
        bytes += Encoding.UTF8.GetByteCount(piece);
      }
      if (more) return null;
      var whole = bytes is 0 or > Limit ? null : text.ToString();
      text.Clear();
      bytes = 0;
      return whole;
    }
  }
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
