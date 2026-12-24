#if TESTING
using System.Runtime.InteropServices;
using Skylight.Core;
using Windows.Win32;
using Windows.Win32.Foundation;
using Windows.Win32.UI.Input.KeyboardAndMouse;

namespace Skylight;

/// <summary>Works the mouse and keyboard of this PC, to see what a stream makes of them.</summary>
internal static class InputTest {
  public static async Task RunAsync(HWND window) {
    foreach (var state in Cursors.States) {
      if (Cursors.For(state).IsNull) Log.Write($"input test: no cursor for {state}");
    }
    PInvoke.GetCursorPos(out var pointer);
    if (PInvoke.WindowFromPoint(pointer) != window) {
      Log.Write("input test: another window is at the pointer");  // never click in it
      return;
    }
    Mouse(MOUSE_EVENT_FLAGS.MOUSEEVENTF_LEFTDOWN);  // a program started from afar only comes to the front by a click
    Mouse(MOUSE_EVENT_FLAGS.MOUSEEVENTF_LEFTUP);
    await Task.Delay(500);
    Mouse(MOUSE_EVENT_FLAGS.MOUSEEVENTF_WHEEL, 120);
    Mouse(MOUSE_EVENT_FLAGS.MOUSEEVENTF_WHEEL, -30);
    Mouse(MOUSE_EVENT_FLAGS.MOUSEEVENTF_HWHEEL, 120);
    Mouse(MOUSE_EVENT_FLAGS.MOUSEEVENTF_XDOWN, 1);
    Mouse(MOUSE_EVENT_FLAGS.MOUSEEVENTF_XUP, 1);
    await Task.Delay(200);
    const int control = 0x1D, alt = 0x38, shift = 0x2A, windows = 0x15B, tab = 0x0F, a = 0x1E, r = 0x13, f = 0x21, s = 0x1F, q = 0x10;
    int[][] combinations = [[a], [windows], [alt, tab], [windows, a], [alt, 0x3E], [control, alt, shift, r], [a], [control, alt, shift, r], [0x138, a], [control, alt, shift, s], [control, alt, shift, s], [control, alt, shift, f], [control, alt, shift, f], [control, alt, shift, q]];
    foreach (var keys in combinations) {
      if (PInvoke.GetForegroundWindow() != window) {
        PInvoke.GetCursorPos(out var at);
        Log.Write($"input test: {Name(PInvoke.GetForegroundWindow())} has the keyboard, {Name(PInvoke.WindowFromPoint(at))} is at the pointer {at}");
        return;
      }
      Log.Write($"input test: {string.Join('+', keys.Select(k => k.ToString("X")))}");
      foreach (var key in keys) Key(key, true);
      foreach (var key in keys.Reverse()) Key(key, false);
      await Task.Delay(400);
      PInvoke.GetWindowRect(window, out var place);
      if (keys[^1] == f) Log.Write($"input test: window {place.Width}x{place.Height}");
    }
  }

  private static void Mouse(MOUSE_EVENT_FLAGS flags, int data = 0, int x = 0, int y = 0) {
    var input = new INPUT { type = INPUT_TYPE.INPUT_MOUSE };
    input.Anonymous.mi = new() { dwFlags = flags, mouseData = unchecked((uint)data), dx = x, dy = y };
    Send(input);
  }

  private static unsafe string Name(HWND window) {
    Span<char> name = stackalloc char[100];
    fixed (char* start = name) return new(name[..PInvoke.GetClassName(window, start, 100)]);
  }

  private static unsafe void Send(INPUT input) {
    if (PInvoke.SendInput([input], sizeof(INPUT)) != 1) Log.Write($"input test: refused, error {Marshal.GetLastPInvokeError()}, size {sizeof(INPUT)}");
  }

  private static void Key(int scanCode, bool down) {
    var input = new INPUT { type = INPUT_TYPE.INPUT_KEYBOARD };
    input.Anonymous.ki = new() {
      wScan = (ushort)(scanCode & 0xFF),
      dwFlags = KEYBD_EVENT_FLAGS.KEYEVENTF_SCANCODE | (scanCode >= KeyMap.Extended ? KEYBD_EVENT_FLAGS.KEYEVENTF_EXTENDEDKEY : 0) | (down ? 0 : KEYBD_EVENT_FLAGS.KEYEVENTF_KEYUP),
    };
    Send(input);
  }
}
#endif
