using Windows.Win32;
using Windows.Win32.Foundation;
using Windows.Win32.Graphics.Gdi;

namespace Skylight;

/// <summary>White text on black as a picture, to be drawn over a stream.</summary>
/// <remarks>A window on top would do too, but Windows then combines it with the stream, which costs a refresh of delay.</remarks>
internal readonly record struct TextImage(byte[] Pixels, int Width, int Height) {
  /// <summary>Draw lines of text. A tab starts a second column.</summary>
  /// <param name="text">The text.</param>
  /// <param name="unit">Display scaling, 1 for 100 %.</param>
  public static unsafe TextImage Of(string text, double unit) {
    var lines = text.Split('\n').Select(line => line.Split('\t')).ToArray();
    var columns = Enumerable.Range(0, lines.Max(l => l.Length)).Select(i => string.Join('\n', lines.Select(l => l.ElementAtOrDefault(i) ?? ""))).ToArray();
    var look = new LOGFONTW { lfHeight = (int)(-14 * unit), lfWeight = 400, lfQuality = FONT_QUALITY.CLEARTYPE_QUALITY };
    look.lfFaceName = "Segoe UI";
    var screen = PInvoke.GetDC(HWND.Null);
    var memory = PInvoke.CreateCompatibleDC(screen);
    var font = (HGDIOBJ)PInvoke.CreateFontIndirect(&look).Value;
    var fontBefore = PInvoke.SelectObject(memory, font);
    const DRAW_TEXT_FORMAT Format = DRAW_TEXT_FORMAT.DT_NOPREFIX | DRAW_TEXT_FORMAT.DT_NOCLIP;
    var (across, down) = ((int)(16 * unit), (int)(8 * unit));
    var places = new RECT[columns.Length];
    var (width, height) = (across, 0);
    for (var i = 0; i < columns.Length; i++) {
      RECT place = default;
      fixed (char* start = columns[i]) PInvoke.DrawText(memory, start, columns[i].Length, &place, Format | DRAW_TEXT_FORMAT.DT_CALCRECT);
      places[i] = new(width, down, width + place.Width, down + place.Height);
      (width, height) = (places[i].right + across, Math.Max(height, places[i].bottom + down));
    }
    var bitmap = PInvoke.CreateCompatibleBitmap(screen, width, height);
    var bitmapBefore = PInvoke.SelectObject(memory, bitmap);
    var all = new RECT(0, 0, width, height);
    PInvoke.FillRect(memory, &all, (HBRUSH)PInvoke.GetStockObject(GET_STOCK_OBJECT_FLAGS.BLACK_BRUSH).Value);
    PInvoke.SetTextColor(memory, new(0xFFFFFF));
    PInvoke.SetBkMode(memory, BACKGROUND_MODE.TRANSPARENT);
    for (var i = 0; i < columns.Length; i++) {
      fixed (char* start = columns[i]) fixed (RECT* place = &places[i]) PInvoke.DrawText(memory, start, columns[i].Length, place, Format);
    }
    PInvoke.SelectObject(memory, bitmapBefore);
    PInvoke.SelectObject(memory, fontBefore);
    var pixels = new byte[width * height * 4];
    var info = new BITMAPINFO { bmiHeader = new() { biSize = (uint)sizeof(BITMAPINFOHEADER), biWidth = width, biHeight = -height, biPlanes = 1, biBitCount = 32 } };
    fixed (byte* start = pixels) PInvoke.GetDIBits(memory, bitmap, 0, (uint)height, start, &info, DIB_USAGE.DIB_RGB_COLORS);
    PInvoke.DeleteObject(bitmap);
    PInvoke.DeleteObject(font);
    PInvoke.DeleteDC(memory);
    PInvoke.ReleaseDC(HWND.Null, screen);
    return new(pixels, width, height);
  }
}
