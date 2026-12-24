using System.Runtime.InteropServices;
using Windows.Win32;
using Windows.Win32.Foundation;
using Windows.Win32.Graphics.Gdi;
using Windows.Win32.System.Power;
using Windows.Win32.UI.Accessibility;
using Windows.Win32.UI.Input.KeyboardAndMouse;
using Windows.Win32.UI.WindowsAndMessaging;
using Skylight.Core;

namespace Skylight;

/// <summary>Window that shows a stream and takes the keyboard and mouse for it. It has its own thread, so the home page never delays input or pictures.</summary>
internal sealed unsafe class StreamWindow {
  private const string ClassName = "skylight stream";
  /// <summary>The user closed the window.</summary>
  public event Action? Closed;
  public event Action<int, int>? Resized;
  /// <summary>The window settled on another size in pixels or another scaling.</summary>
  public event Action<int, int, double>? Settled;
  /// <summary>The window starts or stops covering its screen.</summary>
  public event Action<bool>? FullscreenChanged;
  /// <summary>Input for the host.</summary>
  public event Action<string>? Input;
  /// <summary>The user starts or stops working in the window.</summary>
  public event Action<bool>? FocusChanged;
  /// <summary>There is another message to show over the picture, or none.</summary>
  public event Action<string?>? MessageChanged;
  /// <summary>The user wants to see the statistics, or not any more.</summary>
  public event Action? StatisticsToggled;
  public HWND Handle { get; private set; }
  /// <summary>Display scaling, 1 for 100 %.</summary>
  public double Unit => PInvoke.GetDpiForWindow(Handle) / 96.0;

  /// <summary>Handles messages for all windows of this kind, because Windows keeps using the function of the first one.</summary>
  private static readonly WNDPROC Procedure = (window, message, w, l) => current!.Receive(window, message, w, l);
  [ThreadStatic]
  private static StreamWindow? current;  // each has a thread of its own
  private readonly Thread thread;
  private readonly string title;
  private long picture;  // width and height, which mouse positions refer to
  private RECT windowed;
  private readonly InputCapture input;
  private readonly HOOKPROC keyHook;  // Windows only holds pointers to these two
  private readonly WINEVENTPROC desktopSwitched;
  private HHOOK hook;
  private readonly bool keepAwake;
  private bool focused, reconnecting;
  private (int X, int Y) mouse;
  private volatile string cursorState = "default";
  private HCURSOR cursor;

  /// <summary>Open the window. Returns once it exists.</summary>
  public StreamWindow(string title, Settings settings) {
    this.title = title;
    keepAwake = settings.KeepAwake;
    keyHook = OnKey;
    desktopSwitched = (_, _, _, _, _, _, _) => input!.Interrupted();
    input = new(message => Input?.Invoke(message), Run, ShowInputState) { ScrollSpeed = settings.ScrollSpeed / 100.0 };
    var opened = new ManualResetEventSlim();
    thread = new(() => Run(opened)) { Name = "stream window", IsBackground = true };
    thread.SetApartmentState(ApartmentState.STA);
    thread.Start();
    opened.Wait();
  }

  /// <summary>The picture has another size in pixels.</summary>
  public void SetPicture(int width, int height) => Interlocked.Exchange(ref picture, (long)width << 32 | (uint)height);

  /// <summary>Size in pixels and scaling that a new window has inside.</summary>
  public static (int Width, int Height, double Scale) FirstSize(bool fullscreen) {
    var (width, height, scale) = Screen();
    if (fullscreen) return (width, height, scale);
    var frame = new RECT();
    PInvoke.AdjustWindowRectExForDpi(ref frame, WINDOW_STYLE.WS_OVERLAPPEDWINDOW, false, 0, (uint)(scale * 96));
    return (width * 3 / 4 - frame.Width, height * 3 / 4 - frame.Height, scale);
  }

  /// <summary>Size in pixels and scaling of the screen the user looks at.</summary>
  private static (int Width, int Height, double Scale) Screen() {
    var monitor = PInvoke.MonitorFromWindow(PInvoke.GetForegroundWindow(), MONITOR_FROM_FLAGS.MONITOR_DEFAULTTOPRIMARY);
    var info = Info(monitor);
    PInvoke.GetDpiForMonitor(monitor, Windows.Win32.UI.HiDpi.MONITOR_DPI_TYPE.MDT_EFFECTIVE_DPI, out var dpi, out _);
    var area = info.monitorInfo.rcMonitor;
    return (area.Width, area.Height, dpi / 96.0);
  }

  private static MONITORINFOEXW Info(HMONITOR monitor) {
    var info = new MONITORINFOEXW();
    info.monitorInfo.cbSize = (uint)sizeof(MONITORINFOEXW);
    PInvoke.GetMonitorInfo(monitor, (MONITORINFO*)&info);
    return info;
  }

  public void Close() => PInvoke.PostMessage(Handle, PInvoke.WM_APP, 0, 0);

  private void Run(ManualResetEventSlim opened) {
    current = this;
    var module = PInvoke.GetModuleHandle((PCWSTR)null);
    fixed (char* name = ClassName) {
      PInvoke.RegisterClassEx(new WNDCLASSEXW {
        cbSize = (uint)Marshal.SizeOf<WNDCLASSEXW>(),
        lpfnWndProc = Procedure,
        hInstance = module,
        lpszClassName = name,
      });
      var screen = Screen();
      Handle = PInvoke.CreateWindowEx(
        0, ClassName, title, WINDOW_STYLE.WS_OVERLAPPEDWINDOW, PInvoke.CW_USEDEFAULT, PInvoke.CW_USEDEFAULT, screen.Width * 3 / 4, screen.Height * 3 / 4,
        HWND.Null, null, null, null);
    }
    cursor = Cursors.For(cursorState);
    // Ctrl+Alt+Del and the lock screen take the keyboard without taking the focus.
    var switched = PInvoke.SetWinEventHook(PInvoke.EVENT_SYSTEM_DESKTOPSWITCH, PInvoke.EVENT_SYSTEM_DESKTOPSWITCH, HMODULE.Null, desktopSwitched, 0, 0, PInvoke.WINEVENT_OUTOFCONTEXT);
    opened.Set();
    while (PInvoke.GetMessage(out var message, HWND.Null, 0, 0)) {
      PInvoke.TranslateMessage(message);
      PInvoke.DispatchMessage(message);
    }
    PInvoke.UnhookWinEvent(switched);
  }

  /// <summary>Show Windows' cursor for a state the host reports.</summary>
  public void SetCursor(string state) {
    cursorState = state;
    PInvoke.PostMessage(Handle, PInvoke.WM_APP + 2, 0, 0);
  }

  private void Run(Shortcut shortcut) {
    if (shortcut == Shortcut.Disconnect) Closed?.Invoke();
    // Moving the window takes longer than a keyboard hook may.
    if (shortcut == Shortcut.Fullscreen) PInvoke.PostMessage(Handle, PInvoke.WM_APP + 1, Fullscreen ? 0u : 1u, 0);
    if (shortcut == Shortcut.Statistics) StatisticsToggled?.Invoke();
  }

  private void ShowInputState() {
    PInvoke.KillTimer(Handle, 1);
    if (reconnecting) {
      MessageChanged?.Invoke("Connection lost. Reconnecting…   Ctrl+Alt+Shift+Q disconnects");
    } else if (!focused) {
      MessageChanged?.Invoke(null);
    } else {
      MessageChanged?.Invoke($"Ctrl+Alt+Shift+   Q disconnect   F fullscreen   S statistics   R {(input.Capturing ? "release" : "use")} keyboard");
      if (input.Capturing) PInvoke.SetTimer(Handle, 1, 5000, null);
    }
  }

  private void SetFocused(bool on) {
    if (focused == on) return;
    focused = on;
    FocusChanged?.Invoke(on);
    if (on) {
      // Only a hook gets the Windows key, Alt+Tab and the like before Windows does.
      hook = PInvoke.SetWindowsHookEx(WINDOWS_HOOK_ID.WH_KEYBOARD_LL, keyHook, (HINSTANCE)(nint)PInvoke.GetModuleHandle((PCWSTR)null).Value, 0);
      if (hook.IsNull) Log.Write($"no keyboard hook: error {Marshal.GetLastWin32Error()}");
      PInvoke.SetTimer(Handle, 2, 300, null);
      if (!reconnecting) StartInput();
    } else {
      PInvoke.KillTimer(Handle, 2);
      PInvoke.UnhookWindowsHookEx(hook);
      input.Release();
      ShowInputState();
    }
  }

  private void StartInput() {
    input.Start(KeyMap.Modifiers.Where(m => PInvoke.GetAsyncKeyState(m.Key) < 0).Select(m => m.Value));
  }

  /// <summary>The connection is being restored, or it works again.</summary>
  public void SetReconnecting(bool on) => PInvoke.PostMessage(Handle, PInvoke.WM_APP + 3, on ? 1u : 0u, 0);

  private void Reconnecting(bool on) {
    reconnecting = on;
    input.Release();  // the host let go of everything, and what was pressed meanwhile never reached it
    mouse = (-1, -1);
    if (!on && focused) StartInput();
    ShowInputState();
  }

  /// <summary>Keep the display on while the window is in sight: watching the host does not count as using this PC.</summary>
  private void KeepAwake(bool on) {
    const EXECUTION_STATE Display = EXECUTION_STATE.ES_DISPLAY_REQUIRED | EXECUTION_STATE.ES_SYSTEM_REQUIRED;
    PInvoke.SetThreadExecutionState(EXECUTION_STATE.ES_CONTINUOUS | (on ? Display : 0));  // ends with this thread at the latest
  }

  private LRESULT OnKey(int code, WPARAM w, LPARAM l) {
    if (code >= 0) {
      var key = (KBDLLHOOKSTRUCT*)l.Value;
      var scanCode = (int)key->scanCode + (key->flags.HasFlag(KBDLLHOOKSTRUCT_FLAGS.LLKHF_EXTENDED) ? KeyMap.Extended : 0);
      if (input.Key(scanCode, !key->flags.HasFlag(KBDLLHOOKSTRUCT_FLAGS.LLKHF_UP))) return new(1);
    }
    return PInvoke.CallNextHookEx(hook, code, w, l);
  }

  private static (int X, int Y) Point(LPARAM l) => ((short)(l & 0xFFFF), (short)(l >> 16 & 0xFFFF));

  private void MoveMouse((int X, int Y) point) {
    PInvoke.GetClientRect(Handle, out var area);
    var size = Interlocked.Read(ref picture);
    if (size == 0 || Fit.Of((int)(size >> 32), (int)size, area.Width, area.Height).OnPicture(point.X, point.Y) is not { } at || at == mouse) return;
    mouse = at;  // Windows repeats positions when windows change
    Input?.Invoke(InputMessage.Mouse(at.X, at.Y));
  }

  private void Press(int button, bool down, LPARAM l) {
    MoveMouse(Point(l));  // the click must land where the pointer is
    if (input.Button(button, down)) PInvoke.SetCapture(Handle); else PInvoke.ReleaseCapture();
  }

  private void Scroll(WPARAM w, bool horizontal) {
    // Windows never sees Control while the host has the keyboard, so it means a pinch here.
    if (input.Capturing && (w & 0x8 /* MK_CONTROL */) != 0) return;
    var amount = (int)(short)(w >> 16 & 0xFFFF);
    input.Scroll(horizontal ? 0 : amount, horizontal ? amount : 0, Time.Now);
  }

  /// <summary>Show the window. Call it after subscribing to <see cref="Resized"/>.</summary>
  public void Show(bool fullscreen) => PInvoke.PostMessage(Handle, PInvoke.WM_APP + 1, fullscreen ? 1u : 0u, 0);

  private bool Fullscreen => ((WINDOW_STYLE)PInvoke.GetWindowLongPtr(Handle, WINDOW_LONG_PTR_INDEX.GWL_STYLE) & WINDOW_STYLE.WS_CAPTION) == 0;

  private void SetFullscreen(bool on) {
    if (on == Fullscreen) return;
    if (on) {
      PInvoke.GetWindowRect(Handle, out windowed);
      var info = Info(PInvoke.MonitorFromWindow(Handle, MONITOR_FROM_FLAGS.MONITOR_DEFAULTTONEAREST));
      PInvoke.SetWindowLongPtr(Handle, WINDOW_LONG_PTR_INDEX.GWL_STYLE, unchecked((nint)(WINDOW_STYLE.WS_POPUP | WINDOW_STYLE.WS_VISIBLE)));
      Move(info.monitorInfo.rcMonitor);
      FullscreenChanged?.Invoke(true);
    } else {
      PInvoke.SetWindowLongPtr(Handle, WINDOW_LONG_PTR_INDEX.GWL_STYLE, (nint)(WINDOW_STYLE.WS_OVERLAPPEDWINDOW | WINDOW_STYLE.WS_VISIBLE));
      FullscreenChanged?.Invoke(false);
      Move(windowed);
    }
  }

  private void Move(RECT area) => PInvoke.SetWindowPos(Handle, HWND.Null, area.X, area.Y, area.Width, area.Height, SET_WINDOW_POS_FLAGS.SWP_FRAMECHANGED | SET_WINDOW_POS_FLAGS.SWP_NOZORDER);

  private LRESULT Receive(HWND window, uint message, WPARAM w, LPARAM l) {
    switch (message) {
      case PInvoke.WM_APP:
        PInvoke.DestroyWindow(window);
        return default;
      case PInvoke.WM_APP + 1:
        PInvoke.ShowWindow(window, SHOW_WINDOW_CMD.SW_SHOWNORMAL);
        SetFullscreen(w != 0);
        PInvoke.SetForegroundWindow(window);
        if (focused) ShowInputState();  // in its new place
#if TESTING
        // Started from afar, the window may not come to the front, and the taskbar would cover part of it.
        PInvoke.SetWindowPos(window, new(-1) /* HWND_TOPMOST */, 0, 0, 0, 0, SET_WINDOW_POS_FLAGS.SWP_NOMOVE | SET_WINDOW_POS_FLAGS.SWP_NOSIZE);
#endif
        return default;
      case PInvoke.WM_APP + 3:
        Reconnecting(w != 0);
        return default;
      case PInvoke.WM_TIMER when w == 2:
        if (input.Holding) Input?.Invoke(InputMessage.Hold);
        return default;
      case PInvoke.WM_TIMER when w == 3:
        PInvoke.KillTimer(window, 3);
        PInvoke.GetClientRect(window, out var inside);
        if (inside.Width > 0 && inside.Height > 0) Settled?.Invoke(inside.Width, inside.Height, Unit);
        return default;
      case PInvoke.WM_TIMER:
        PInvoke.KillTimer(window, 1);
        MessageChanged?.Invoke(null);
        return default;
      case PInvoke.WM_DPICHANGED:
        PInvoke.SetTimer(window, 3, 300, null);
        return PInvoke.DefWindowProc(window, message, w, l);
      case PInvoke.WM_SIZE:
        if (keepAwake) KeepAwake(w != PInvoke.SIZE_MINIMIZED);
        if (w == PInvoke.SIZE_MINIMIZED) return default;
        Resized?.Invoke((int)(l & 0xFFFF), (int)(l >> 16 & 0xFFFF));
        PInvoke.SetTimer(window, 3, 300, null);  // it changes many times while a window is dragged
        return default;
      case PInvoke.WM_APP + 2:
        cursor = Cursors.For(cursorState);
        if (PInvoke.GetCursorPos(out var at) && PInvoke.WindowFromPoint(at) == window && PInvoke.SendMessage(window, PInvoke.WM_NCHITTEST, 0, at.Y << 16 | at.X & 0xFFFF) == PInvoke.HTCLIENT) PInvoke.SetCursor(cursor);
        return default;
      case PInvoke.WM_SETCURSOR when (l & 0xFFFF) == PInvoke.HTCLIENT:
        PInvoke.SetCursor(cursor);
        return new(1);
      case PInvoke.WM_SETFOCUS:
        SetFocused(true);
        return default;
      case PInvoke.WM_KILLFOCUS:
        SetFocused(false);
        return default;
      case PInvoke.WM_MOUSEMOVE:
        if (focused) MoveMouse(Point(l));
        return default;
      case PInvoke.WM_LBUTTONDOWN or PInvoke.WM_LBUTTONUP:
        Press(1, message == PInvoke.WM_LBUTTONDOWN, l);
        return default;
      case PInvoke.WM_MBUTTONDOWN or PInvoke.WM_MBUTTONUP:
        Press(2, message == PInvoke.WM_MBUTTONDOWN, l);
        return default;
      case PInvoke.WM_RBUTTONDOWN or PInvoke.WM_RBUTTONUP:
        Press(3, message == PInvoke.WM_RBUTTONDOWN, l);
        return default;
      case PInvoke.WM_XBUTTONDOWN or PInvoke.WM_XBUTTONUP:
        Press((w >> 16 & 0xFFFF) == 1 ? 4 : 5, message == PInvoke.WM_XBUTTONDOWN, l);
        return new(1);
      case PInvoke.WM_MOUSEWHEEL or PInvoke.WM_MOUSEHWHEEL:
        Scroll(w, message == PInvoke.WM_MOUSEHWHEEL);
        return default;
      case PInvoke.WM_ERASEBKGND:
        return new(1);  // pictures cover the whole window
      case PInvoke.WM_CLOSE:
        Closed?.Invoke();
        return default;
      case PInvoke.WM_DESTROY:
        SetFocused(false);
        PInvoke.PostQuitMessage(0);
        return default;
      default:
        return PInvoke.DefWindowProc(window, message, w, l);
    }
  }
}
