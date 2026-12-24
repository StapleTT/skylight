using System.Globalization;

namespace Skylight.Core;

/// <summary>Input for the host, as src/server.rs describes it.</summary>
public static class InputMessage {
  /// <summary>Largest position, at the right and bottom edge of the screen.</summary>
  public const int Extent = 65535;
  private static readonly int[] Buttons = [0x110, 0x112, 0x111, 0x113, 0x114];

  public static string Mouse(int x, int y) => $"move {x} {y}";
  /// <summary>Mouse button: 1 left, 2 middle, 3 right, 4 and 5 side.</summary>
  public static string Button(int button, bool down) => $"button {Buttons[button - 1]} {(down ? 1 : 0)}";
  public static string Key(int code, bool down) => $"press {code} {(down ? 1 : 0)}";
  /// <summary>Scrolling in notches of a wheel.</summary>
  public static string Scroll(double right, double down) =>
    string.Create(CultureInfo.InvariantCulture, $"scroll {Math.Round(Math.Clamp(right, -100, 100), 3)} {Math.Round(Math.Clamp(down, -100, 100), 3)}");
  /// <summary>Something is still held. Without a word for a second, the host lets go of everything.</summary>
  public const string Hold = "hold";
  /// <summary>Let go of everything.</summary>
  public const string Release = "release";
}

/// <summary>Physical keys to the numbers that Linux has for them. So the host's layout applies.</summary>
public static class KeyMap {
  /// <summary>Added to the scan code of an extended key.</summary>
  public const int Extended = 0x100;
  /// <summary>Control press that Windows invents before the AltGr key.</summary>
  public const int AltGrControl = 0x21D;

  /// <summary>Number for a scan code, or null for keys that stay on this PC, such as the volume keys.</summary>
  public static int? Code(int scanCode) => Table.TryGetValue(scanCode, out var code) ? code : null;

  /// <summary>Number for one of Windows' own codes for a modifier key.</summary>
  public static IReadOnlyDictionary<int, int> Modifiers { get; } =
    new Dictionary<int, int> { [0xA0] = 42, [0xA1] = 54, [0xA2] = 29, [0xA3] = 97, [0xA4] = 56, [0xA5] = 100, [0x5B] = 125, [0x5C] = 126 };

  private static readonly Dictionary<int, int> Table = Build();

  private static Dictionary<int, int> Build() {
    var table = new Dictionary<int, int>();
    void Row(int first, params ReadOnlySpan<int> codes) {
      foreach (var code in codes) table.Add(first++, code);
    }
    // Linux took over the scan codes of the first PC keyboards.
    for (var code = 0x01; code <= 0x58; code++) {
      if (code is not (0x45 or 0x54 or 0x55)) table.Add(code, code);
    }
    Row(0x45, 119);  // Pause
    Row(0x54, 99);  // Print Screen with Alt
    Row(0x64, 183, 184, 185, 186, 187, 188, 189, 190, 191, 192, 193);  // F13 to F23
    Row(0x73, 89);  // extra key of Brazilian and Japanese keyboards
    Row(0x76, 194);  // F24
    Row(0x7D, 124);  // Yen
    Row(Extended + 0x1C, 96, 97);  // keypad Enter, right Control
    Row(Extended + 0x35, 98, 54, 99, 100);  // keypad /, right Shift as hooks report it, Print Screen, right Alt
    Row(Extended + 0x45, 69, 119, 102, 103, 104);  // Num Lock, Break, Home, Up, Page Up
    Row(Extended + 0x4B, 105);  // Left
    Row(Extended + 0x4D, 106);  // Right
    Row(Extended + 0x4F, 107, 108, 109, 110, 111);  // End, Down, Page Down, Insert, Delete
    Row(Extended + 0x5B, 125, 126, 127);  // Windows keys, Menu
    return table;
  }
}

/// <summary>Shortcuts that stay on this PC: Control-Alt-Shift with the key at the place of R, F, S or Q.</summary>
public enum Shortcut { Keyboard = 19, Fullscreen = 33, Statistics = 31, Disconnect = 16 }

/// <summary>Decides what the keyboard and mouse send to the host, and remembers what is held there so nothing stays pressed.</summary>
/// <param name="send">Sends a message to the host.</param>
/// <param name="run">Runs a shortcut other than the one for the keyboard, which is handled here.</param>
/// <param name="changed">Called when the keyboard starts or stops going to the host.</param>
public sealed class InputCapture(Action<string> send, Action<Shortcut> run, Action changed) {
  public bool Capturing { get; private set; }

  /// <summary>Whether something is held on the host.</summary>
  public bool Holding => keys.Count + buttons.Count > 0;

  /// <summary>Speed the user chose for touchpad scrolling, 1 for the normal one.</summary>
  public double ScrollSpeed { get; init; } = 1;

  private readonly HashSet<int> keys = [], buttons = [];  // held on the host
  private readonly HashSet<int> modifiers = [];  // held on this PC
  private readonly HashSet<int> kept = [];  // held keys that neither side gets
  private double lastFingers = double.NegativeInfinity;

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
    if (Holding) send(InputMessage.Release);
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
    if (KeyMap.Modifiers.Values.Contains(code)) {
      if (down) modifiers.Add(code); else modifiers.Remove(code);
    }
    if (!down) {
      if (kept.Remove(code)) return true;
      // Whichever side got the press gets the release too.
      if (!keys.Remove(code)) return false;
      send(InputMessage.Key(code, false));
      return true;
    }
    if (kept.Contains(code)) return true;
    if (Held(42, 54) && Held(29, 97) && Held(56, 100) && !keys.Contains(code) && Enum.IsDefined((Shortcut)code)) {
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
    if (!Capturing) return false;
    if (keys.Add(code)) send(InputMessage.Key(code, true));  // the host repeats held keys itself
    return true;
  }

  private bool Held(int left, int right) => modifiers.Contains(left) || modifiers.Contains(right);

  /// <summary>Handle a mouse button: 1 left, 2 middle, 3 right, 4 and 5 side.</summary>
  /// <returns>True while any button is held.</returns>
  public bool Button(int button, bool down) {
    if (down) Set(true);
    if (down ? buttons.Add(button) : buttons.Remove(button)) send(InputMessage.Button(button, down));
    return buttons.Count > 0;
  }

  /// <summary>Handle scrolling, where 120 is one notch of a wheel.</summary>
  /// <param name="vertical">Amount up.</param>
  /// <param name="horizontal">Amount to the right.</param>
  /// <param name="time">Current time in seconds.</param>
  /// <remarks>
  /// Windows reports a touchpad as a mouse, but its steps are finer than notches. One of them can still happen to be a
  /// whole notch, so everything shortly after a fine step counts as fingers too.
  /// </remarks>
  public void Scroll(int vertical, int horizontal, double time) {
    if (vertical % 120 != 0 || horizontal % 120 != 0) lastFingers = time;
    var speed = time - lastFingers > 0.5 ? 1 : ScrollSpeed;
    send(InputMessage.Scroll(horizontal * speed / 120, -vertical * speed / 120));
  }
}

/// <summary>Where a picture is shown in an area.</summary>
public readonly record struct Fit(double X, double Y, double Width, double Height) {
  /// <summary>Largest centred place with the picture's shape. One that nearly fills the area keeps its size, as stretching it a little would blur it.</summary>
  public static Fit Of(int width, int height, int areaWidth, int areaHeight) {
    var (spareX, spareY) = (areaWidth - width, areaHeight - height);
    if (spareX is >= 0 and < 32 && spareY is >= 0 and < 32) return new(spareX / 2, spareY / 2, width, height);
    var scale = Math.Min((double)areaWidth / width, (double)areaHeight / height);
    var (w, h) = (Math.Round(width * scale), Math.Round(height * scale));
    return new(Math.Round((areaWidth - w) / 2), Math.Round((areaHeight - h) / 2), w, h);
  }

  /// <summary>Position on the host's screen for a point in the area, from 0 to <see cref="InputMessage.Extent"/>. Points beside the picture move to its edge.</summary>
  public (int X, int Y)? OnPicture(int x, int y) {
    if (Width <= 0 || Height <= 0) return null;
    static int Along(double part) => (int)Math.Round(Math.Clamp(part, 0, 1) * InputMessage.Extent);
    return (Along((x - X) / Width), Along((y - Y) / Height));
  }
}
