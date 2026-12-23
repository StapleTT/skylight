using Windows.Win32;
using Windows.Win32.Foundation;
using Windows.Win32.UI.WindowsAndMessaging;

namespace Skylight;

/// <summary>Windows' own cursors for the states a host reports. States are named as in CSS.</summary>
internal static unsafe class Cursors {
  public static readonly string[] States = [
    "default", "pointer", "text", "vertical-text", "wait", "progress", "crosshair", "cell", "help", "context-menu", "copy", "alias", "move",
    "all-scroll", "no-drop", "not-allowed", "grab", "grabbing", "e-resize", "w-resize", "n-resize", "s-resize", "ne-resize", "nw-resize",
    "se-resize", "sw-resize", "ew-resize", "ns-resize", "nesw-resize", "nwse-resize", "col-resize", "row-resize", "zoom-in", "zoom-out",
  ];

  // The user can change the shared cursors at any time, so they are looked up on every change.
  public static HCURSOR For(string state) => state switch {
    "pointer" => System(PInvoke.IDC_HAND),
    "text" or "vertical-text" => System(PInvoke.IDC_IBEAM),
    "wait" => System(PInvoke.IDC_WAIT),
    "progress" => System(PInvoke.IDC_APPSTARTING),
    "crosshair" or "cell" or "zoom-in" or "zoom-out" => System(PInvoke.IDC_CROSS),  // Windows has no magnifier
    "help" => System(PInvoke.IDC_HELP),
    "move" or "all-scroll" or "grab" or "grabbing" => System(PInvoke.IDC_SIZEALL),  // Windows has no open or closed hand
    "not-allowed" or "no-drop" => System(PInvoke.IDC_NO),
    "copy" => Dragging(3),
    "alias" => Dragging(4),
    "e-resize" or "w-resize" or "ew-resize" or "col-resize" => System(PInvoke.IDC_SIZEWE),
    "n-resize" or "s-resize" or "ns-resize" or "row-resize" => System(PInvoke.IDC_SIZENS),
    "ne-resize" or "sw-resize" or "nesw-resize" => System(PInvoke.IDC_SIZENESW),
    "nw-resize" or "se-resize" or "nwse-resize" => System(PInvoke.IDC_SIZENWSE),
    _ => System(PInvoke.IDC_ARROW),
  };

  private static HCURSOR System(PCWSTR name) => PInvoke.LoadCursor(HINSTANCE.Null, name);

  /// <summary>Cursors that Windows shows while dragging are in the library that does the dragging.</summary>
  private static HCURSOR Dragging(ushort id) {
    HMODULE ole;
    fixed (char* name = "ole32.dll") ole = PInvoke.GetModuleHandle(name);
    var cursor = PInvoke.LoadCursor((HINSTANCE)(nint)ole.Value, (char*)id);
    return cursor.IsNull ? System(PInvoke.IDC_ARROW) : cursor;
  }
}
