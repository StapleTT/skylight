using System.Collections.Concurrent;
using System.Runtime.InteropServices;
using Skylight.Core;
using Windows.Win32;
using Windows.Win32.Foundation;
using Windows.Win32.System.Memory;
using Windows.Win32.UI.WindowsAndMessaging;

namespace Skylight;

/// <summary>Shares copied text with the host while the user works in the stream.</summary>
/// <remarks>It has a thread of its own, because a program that hangs can hold up whoever reads what it copied.</remarks>
internal sealed unsafe class Clipboard : IDisposable {
  private const string ClassName = "skylight clipboard";
  private const uint UnicodeText = 13;  // CF_UNICODETEXT
  /// <summary>Handles messages for all windows of this kind, because Windows keeps using the function of the first one.</summary>
  private static readonly WNDPROC Procedure = (window, message, w, l) => current!.Receive(window, message, w, l);
  [ThreadStatic]
  private static Clipboard? current;  // each has a thread of its own
  private readonly Thread thread;
  private readonly ClipboardSync sync;
  private readonly ConcurrentQueue<string> received = new();
  private volatile bool active;
  private HWND window;
  private uint seen;
  private string? unwritten;

  /// <param name="send">Sends text to the host.</param>
  public Clipboard(Action<string> send) {
    sync = new(send, text => unwritten = text);
    using var opened = new ManualResetEventSlim();
    thread = new(() => Run(opened)) { Name = "clipboard", IsBackground = true };
    thread.SetApartmentState(ApartmentState.STA);
    thread.Start();
    opened.Wait();
  }

  /// <summary>Whether the user works in the stream. Text that is copied elsewhere is only sent once they do.</summary>
  public void SetActive(bool on) {
    active = on;
    if (on) Update();
  }

  /// <summary>Put text the host copied on this PC's clipboard.</summary>
  public void Receive(string text) {
    received.Enqueue(text);
    Update();
  }

  private void Update() => PInvoke.PostMessage(window, PInvoke.WM_APP, 0, 0);

  private void Run(ManualResetEventSlim opened) {
    current = this;
    fixed (char* name = ClassName) {
      PInvoke.RegisterClassEx(new WNDCLASSEXW {
        cbSize = (uint)Marshal.SizeOf<WNDCLASSEXW>(), lpfnWndProc = Procedure, hInstance = PInvoke.GetModuleHandle((PCWSTR)null), lpszClassName = name,
      });
    }
    window = PInvoke.CreateWindowEx(0, ClassName, "", 0, 0, 0, 0, 0, HWND.HWND_MESSAGE, null, null, null);
    PInvoke.AddClipboardFormatListener(window);
    opened.Set();
    while (PInvoke.GetMessage(out var message, HWND.Null, 0, 0)) PInvoke.DispatchMessage(message);
  }

  private LRESULT Receive(HWND window, uint message, WPARAM w, LPARAM l) {
    switch (message) {
      case PInvoke.WM_APP or PInvoke.WM_CLIPBOARDUPDATE or PInvoke.WM_TIMER:
        PInvoke.KillTimer(window, 1);
        while (received.TryDequeue(out var text)) sync.FromHost(text);
        // Only one program can use the clipboard at a time.
        if (!Write() || active && !Read()) PInvoke.SetTimer(window, 1, 50, null);
        return default;
      case PInvoke.WM_CLOSE:
        PInvoke.RemoveClipboardFormatListener(window);
        PInvoke.DestroyWindow(window);
        PInvoke.PostQuitMessage(0);
        return default;
      default:
        return PInvoke.DefWindowProc(window, message, w, l);
    }
  }

  /// <summary>Put waiting text on the clipboard.</summary>
  /// <returns>False when it has to be tried again.</returns>
  private bool Write() {
    if (unwritten is not { } text) return true;
    if (!PInvoke.OpenClipboard(window)) return false;
    unwritten = null;
    PInvoke.EmptyClipboard();
    var memory = PInvoke.GlobalAlloc(GLOBAL_ALLOC_FLAGS.GMEM_MOVEABLE, (nuint)(text.Length + 1) * sizeof(char));
    if (!memory.IsNull) {
      var target = new Span<char>(PInvoke.GlobalLock(memory), text.Length + 1);
      text.CopyTo(target);
      target[^1] = '\0';
      PInvoke.GlobalUnlock(memory);
      if (PInvoke.SetClipboardData(UnicodeText, (HANDLE)(nint)memory.Value).IsNull) PInvoke.GlobalFree(memory);
    }
    PInvoke.CloseClipboard();
    seen = PInvoke.GetClipboardSequenceNumber();
    return true;
  }

  /// <summary>Send this PC's text if it changed.</summary>
  /// <returns>False when it has to be tried again.</returns>
  private bool Read() {
    var now = PInvoke.GetClipboardSequenceNumber();
    if (now == seen) return true;
    // Password managers mark their entries so that clipboard histories, which the host may run, do not keep them.
    if (PInvoke.IsClipboardFormatAvailable(Excluded) || PInvoke.IsClipboardFormatAvailable(Ignored) || !PInvoke.IsClipboardFormatAvailable(UnicodeText)) {
      seen = now;
      return true;
    }
    if (!PInvoke.OpenClipboard(window)) return false;
    seen = now;
    string? text = null;
    if (HistoryAllowed()) {
      var memory = (HGLOBAL)(nint)PInvoke.GetClipboardData(UnicodeText).Value;
      var start = memory.IsNull ? null : (char*)PInvoke.GlobalLock(memory);
      if (start != null) {
        var whole = new ReadOnlySpan<char>(start, (int)Math.Min(PInvoke.GlobalSize(memory) / sizeof(char), ClipboardText.Limit * 2));
        var end = whole.IndexOf('\0');
        text = new(end < 0 ? whole : whole[..end]);
        PInvoke.GlobalUnlock(memory);
      }
    }
    PInvoke.CloseClipboard();
    if (text != null) sync.FromHere(text);
    return true;
  }

  private static readonly uint Excluded = PInvoke.RegisterClipboardFormat("ExcludeClipboardContentFromMonitorProcessing");
  private static readonly uint Ignored = PInvoke.RegisterClipboardFormat("Clipboard Viewer Ignore");
  private static readonly uint History = PInvoke.RegisterClipboardFormat("CanIncludeInClipboardHistory");

  /// <summary>Whether the open clipboard may be kept in histories: a program can say so with a number that is 0.</summary>
  private static bool HistoryAllowed() {
    if (!PInvoke.IsClipboardFormatAvailable(History)) return true;
    var memory = (HGLOBAL)(nint)PInvoke.GetClipboardData(History).Value;
    var start = memory.IsNull ? null : (int*)PInvoke.GlobalLock(memory);
    if (start == null) return true;
    var allowed = PInvoke.GlobalSize(memory) < sizeof(int) || *start != 0;
    PInvoke.GlobalUnlock(memory);
    return allowed;
  }

  public void Dispose() => PInvoke.PostMessage(window, PInvoke.WM_CLOSE, 0, 0);
}
