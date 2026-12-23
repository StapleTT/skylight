using System.Buffers.Binary;

namespace Skylight.Core;

/// <summary>Input messages for the host. The format is documented in src/browser/input.h.</summary>
public static class InputMessage {
  public static byte[] Mouse(int x, int y, int width, int height) => Pack(1, x, y, width, height);
  public static byte[] Button(int button, bool down) => [3, (byte)button, down ? (byte)1 : (byte)0];
  public static byte[] Key(int code, bool down, int modifiers) => [4, (byte)code, 0, down ? (byte)1 : (byte)0, (byte)modifiers];
  /// <summary>Turn of a wheel, where 120 is one notch.</summary>
  public static byte[] Scroll(int vertical, int horizontal) => Pack(5, vertical, horizontal);
  /// <summary>Movement on a touchpad in tenths of a logical pixel.</summary>
  public static byte[] FingerScroll(int vertical, int horizontal) => Pack(10, vertical, horizontal);

  private static byte[] Pack(byte type, params ReadOnlySpan<int> values) {
    var message = new byte[1 + values.Length * 2];
    message[0] = type;
    for (var i = 0; i < values.Length; i++) BinaryPrimitives.WriteUInt16LittleEndian(message.AsSpan(1 + i * 2), unchecked((ushort)values[i]));
    return message;
  }
}

/// <summary>Physical keys to the Windows key codes of a US keyboard, which the host expects. So the host's layout applies.</summary>
public static class KeyMap {
  /// <summary>Added to the scan code of an extended key.</summary>
  public const int Extended = 0x100;
  /// <summary>Control press that Windows invents before the AltGr key.</summary>
  public const int AltGrControl = 0x21D;

  /// <summary>Key code for a scan code, or null for keys that stay on this PC, such as the volume keys.</summary>
  public static int? Code(int scanCode) => Table.TryGetValue(scanCode, out var code) ? code : null;

  private static readonly Dictionary<int, int> Table = Build();

  private static Dictionary<int, int> Build() {
    var table = new Dictionary<int, int>();
    void Row(int first, params ReadOnlySpan<int> codes) {
      foreach (var code in codes) table.Add(first++, code);
    }
    Row(0x01, 0x1B, '1', '2', '3', '4', '5', '6', '7', '8', '9', '0', 0xBD, 0xBB, 0x08);  // Escape to Backspace
    Row(0x0F, 0x09, 'Q', 'W', 'E', 'R', 'T', 'Y', 'U', 'I', 'O', 'P', 0xDB, 0xDD, 0x0D);  // Tab to Enter
    Row(0x1D, 0xA2, 'A', 'S', 'D', 'F', 'G', 'H', 'J', 'K', 'L', 0xBA, 0xDE, 0xC0);  // left Control to `
    Row(0x2A, 0xA0, 0xDC, 'Z', 'X', 'C', 'V', 'B', 'N', 'M', 0xBC, 0xBE, 0xBF, 0xA1);  // left Shift to right Shift
    Row(0x37, 0x6A, 0xA4, 0x20, 0x14);  // keypad *, left Alt, Space, Caps Lock
    Row(0x3B, 0x70, 0x71, 0x72, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79);  // F1 to F10
    Row(0x45, 0x13, 0x91);  // Pause, Scroll Lock
    Row(0x47, 0x67, 0x68, 0x69, 0x6D, 0x64, 0x65, 0x66, 0x6B, 0x61, 0x62, 0x63, 0x60, 0x6E);  // keypad 7 to .
    Row(0x54, 0x2C);  // Print Screen with Alt
    Row(0x56, 0xE2, 0x7A, 0x7B);  // extra ISO key, F11, F12
    Row(0x64, 0x7C, 0x7D, 0x7E, 0x7F, 0x80, 0x81, 0x82, 0x83);  // F13 to F20
    Row(Extended + 0x1C, 0x0D, 0xA3);  // keypad Enter, right Control
    Row(Extended + 0x35, 0x6F, 0xA1, 0x2C, 0xA5);  // keypad /, right Shift as hooks report it, Print Screen, right Alt
    Row(Extended + 0x45, 0x90, 0x13, 0x24, 0x26, 0x21);  // Num Lock, Break, Home, Up, Page Up
    Row(Extended + 0x4B, 0x25);  // Left
    Row(Extended + 0x4D, 0x27);  // Right
    Row(Extended + 0x4F, 0x23, 0x28, 0x22, 0x2D, 0x2E);  // End, Down, Page Down, Insert, Delete
    Row(Extended + 0x5B, 0x5B, 0x5C, 0x5D);  // Windows keys, Menu
    return table;
  }
}

/// <summary>Shortcuts that stay on this PC: Control-Alt-Shift with a letter.</summary>
public enum Shortcut { Keyboard = 'R', Fullscreen = 'F', Statistics = 'S', Disconnect = 'Q' }

/// <summary>Decides what the keyboard and mouse send to the host, and remembers what is held there so nothing stays pressed.</summary>
/// <param name="send">Sends a message to the host.</param>
/// <param name="run">Runs a shortcut other than the one for the keyboard, which is handled here.</param>
/// <param name="changed">Called when the keyboard starts or stops going to the host.</param>
public sealed class InputCapture(Action<byte[]> send, Action<Shortcut> run, Action changed) {
  public bool Capturing { get; private set; }

  /// <summary>How far fingers scroll for a wheel notch: as far as a notch of a real wheel does on Wayland, where apps enlarge it.</summary>
  private const double FingerNotch = 15;

  /// <summary>Speed the user chose for touchpad scrolling, 1 for the normal one.</summary>
  public double ScrollSpeed { get; init; } = 1;

  private readonly HashSet<int> keys = [], buttons = [];  // held on the host
  private readonly HashSet<int> modifiers = [];  // held on this PC
  private readonly HashSet<int> kept = [];  // held keys that neither side gets
  private double restVertical, restHorizontal, lastFingers = double.NegativeInfinity;

  /// <summary>Send the keyboard to the host.</summary>
  /// <param name="held">Codes of the modifier keys that are down already.</param>
  public void Start(IEnumerable<int> held) {
    modifiers.Clear();
    modifiers.UnionWith(held);
    Set(true);
  }

  /// <summary>Give the keyboard back to this PC.</summary>
  public void Release() {
    LetGo();
    Set(false);
  }

  private void Set(bool on) {
    if (Capturing == on) return;
    Capturing = on;
    changed();
  }

  /// <summary>Release everything held on the host.</summary>
  public void LetGo() {
    foreach (var code in keys.Order()) send(InputMessage.Key(code, false, 0));
    foreach (var button in buttons.Order()) send(InputMessage.Button(button, false));
    keys.Clear();
    buttons.Clear();
  }

  /// <summary>Forget all keys, after Windows took the keyboard for itself and swallowed their release.</summary>
  public void Interrupted() {
    LetGo();
    modifiers.Clear();
    kept.Clear();
  }

  /// <summary>Handle a key.</summary>
  /// <param name="scanCode">Scan code, plus <see cref="KeyMap.Extended"/> for an extended key.</param>
  /// <param name="down">Whether it was pressed or repeated.</param>
  /// <returns>True when this PC must not see the key.</returns>
  public bool Key(int scanCode, bool down) {
    if (scanCode == KeyMap.AltGrControl) return Capturing;
    if (KeyMap.Code(scanCode) is not { } code) return false;
    if (code is >= 0xA0 and <= 0xA5 or 0x5B or 0x5C) {
      if (down) modifiers.Add(code); else modifiers.Remove(code);
    }
    var held = Modifiers();
    if (!down) {
      if (kept.Remove(code)) return true;
      // Whichever side got the press gets the release too.
      if (!keys.Remove(code)) return false;
      send(InputMessage.Key(code, false, held));
      return true;
    }
    if (kept.Contains(code)) return true;
    if ((held & 7) == 7 && !keys.Contains(code)) {
      if (Enum.IsDefined((Shortcut)code)) {
        kept.Add(code);
        if ((Shortcut)code != Shortcut.Keyboard) {
          LetGo();
          run((Shortcut)code);
        } else if (Capturing) {
          Release();
        } else {
          Set(true);
        }
        return true;
      }
      // The host has its own shortcuts here: N toggles its cursor and F1 to F12 switch displays.
      if (Capturing && code is 'N' or >= 0x70 and <= 0x7B) {
        kept.Add(code);
        return true;
      }
    }
    if (!Capturing) return false;
    if (keys.Add(code)) send(InputMessage.Key(code, true, held));  // the host repeats held keys itself
    return true;
  }

  private int Modifiers() {
    int Bit(int bit, int left, int right) => modifiers.Contains(left) || modifiers.Contains(right) ? bit : 0;
    return Bit(1, 0xA0, 0xA1) | Bit(2, 0xA2, 0xA3) | Bit(4, 0xA4, 0xA5) | Bit(8, 0x5B, 0x5C);
  }

  /// <summary>Handle a mouse button: 1 left, 2 middle, 3 right, 4 and 5 side.</summary>
  /// <returns>True while any button is held.</returns>
  public bool Button(int button, bool down) {
    if (down) Set(true);
    if (down ? buttons.Add(button) : buttons.Remove(button)) send(InputMessage.Button(button, down));
    return buttons.Count > 0;
  }

  /// <summary>Handle scrolling, where 120 is one notch of a wheel. Keeps fractions, so slow scrolling is not lost.</summary>
  /// <param name="vertical">Amount up.</param>
  /// <param name="horizontal">Amount to the right.</param>
  /// <param name="time">Current time in seconds.</param>
  /// <remarks>
  /// Windows reports a touchpad as a mouse, but its steps are finer than notches. One of them can still happen to be a
  /// whole notch, so everything shortly after a fine step counts as fingers too.
  /// </remarks>
  public void Scroll(int vertical, int horizontal, double time) {
    if (vertical % 120 != 0 || horizontal % 120 != 0) lastFingers = time;
    if (time - lastFingers > 0.5) {
      send(InputMessage.Scroll(vertical, horizontal));
      return;
    }
    restVertical += vertical * FingerNotch * ScrollSpeed * 10 / 120;
    restHorizontal += horizontal * FingerNotch * ScrollSpeed * 10 / 120;
    var (v, h) = ((int)Math.Clamp(restVertical, -32767, 32767), (int)Math.Clamp(restHorizontal, -32767, 32767));
    restVertical -= Math.Truncate(restVertical);
    restHorizontal -= Math.Truncate(restHorizontal);
    if (v != 0 || h != 0) send(InputMessage.FingerScroll(v, h));
  }
}

/// <summary>Where a picture is shown in an area.</summary>
public readonly record struct Fit(double X, double Y, double Width, double Height) {
  /// <summary>Largest centred place with the picture's shape.</summary>
  public static Fit Of(int width, int height, int areaWidth, int areaHeight) {
    var scale = Math.Min((double)areaWidth / width, (double)areaHeight / height);
    var (w, h) = (Math.Round(width * scale), Math.Round(height * scale));
    return new(Math.Round((areaWidth - w) / 2), Math.Round((areaHeight - h) / 2), w, h);
  }

  /// <summary>Position on the host's screen for a point in the area. Points beside the picture move to its edge.</summary>
  public (int X, int Y)? OnPicture(int x, int y, int width, int height) {
    if (Width <= 0 || Height <= 0) return null;
    return ((int)Math.Clamp((x - X) / Width * width, 0, width - 1), (int)Math.Clamp((y - Y) / Height * height, 0, height - 1));
  }
}
