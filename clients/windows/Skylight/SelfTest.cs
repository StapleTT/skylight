#if TESTING
using Windows.Win32;
using Windows.Win32.Foundation;

namespace Skylight;

/// <summary>Checks of the parts that need Windows, for <c>Skylight.exe --self-test file</c>. Never touches the user's clipboard.</summary>
internal static unsafe class SelfTest {
  /// <summary>0.2 s of a 1 kHz tone at half volume in 5 ms packets of 40 bytes, made with libopus in the host's low-delay mode.</summary>
  private const string Tone = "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";

  public static void Run(string file) {
    void Say(string line) => File.AppendAllText(file, line + "\n");
    foreach (var (name, test) in new (string, Func<string>)[] { ("decoder", Decoder), ("player", Player), ("clipboard", CopyAndPaste), ("clipboard of a second stream", CopyAndPaste) }) {
      try { Say($"{name}: {test()}"); } catch (Exception e) { Say($"{name}: FAILED {e}"); }
      GC.Collect();  // Windows must not depend on anything from an earlier stream
      GC.WaitForPendingFinalizers();
    }
  }

  private static void Check(bool good, string what) {
    if (!good) throw new InvalidOperationException(what);
  }

  private static IEnumerable<byte[]> Packets() => Convert.FromBase64String(Tone).Chunk(40);

  private static string Decoder() {
    using var decoder = new OpusDecoder();
    decoder.Decode([], _ => throw new InvalidOperationException("sound from nothing"));
    decoder.Decode([0xFF, 0xFF, 0xFF], _ => { });
    List<float> left = [];
    foreach (var packet in Packets()) decoder.Decode(packet, samples => { for (var i = 0; i < samples.Length; i += 2) left.Add(samples[i]); });
    Check(left.Count >= 38 * 240, $"{left.Count} samples");
    var steady = left.Skip(2400).SkipLast(480).ToList();
    var rate = steady.Zip(steady.Skip(1)).Count(p => p.First < 0 && p.Second >= 0) / (steady.Count / 48000.0);
    Check(Math.Abs(rate - 1000) < 20 && Math.Abs(steady.Max() - 0.5) < 0.05, $"{rate} Hz, volume {steady.Max()}");
    return $"{left.Count} samples, {rate:F0} Hz, volume {steady.Max():F2}";
  }

  /// <summary>Plays three seconds that are too quiet to hear.</summary>
  private static string Player() {
    using var player = new AudioPlayer();
    using var timer = new PreciseTimer();
    var quiet = new float[480];
    Array.Fill(quiet, 1e-5f);
    var start = Time.Now;
    for (var i = 0; i < 600; i++) {
      if (i == 200) player.Buffer.TakeReport();  // sound waits while the output opens
      timer.SleepUntil(start + i * 0.005);
      player.Buffer.Push(quiet);
    }
    var report = player.Buffer.TakeReport();
    Check(report is { Gaps: 0, Skips: 0, BufferedFrames: > 0 and < 3840 }, $"{report}");
    return $"{report}";
  }

  private static string CopyAndPaste() {
    // Each window station has a clipboard. The user's is WinSta0, and programs started over SSH get another.
    var station = stackalloc char[100];
    PInvoke.GetUserObjectInformation((HANDLE)(nint)PInvoke.GetProcessWindowStation().Value, Windows.Win32.System.StationsAndDesktops.USER_OBJECT_INFORMATION_INDEX.UOI_NAME, station, 200, null);
    if (new string(station) is "WinSta0" or "") return "skipped, run it over SSH to leave your clipboard alone";
    List<string> sent = [];
    using var clipboard = new Clipboard(text => { lock (sent) sent.Add(text); });
    string Sent() { lock (sent) return string.Join('|', sent); }
    Copy("before\r\nfocus");
    Thread.Sleep(200);
    Check(Sent() == "", $"sent without focus: {Sent()}");
    clipboard.SetActive(true);
    Thread.Sleep(200);
    Check(Sent() == "before\nfocus", $"sent {Sent()}");
    clipboard.Receive("from\nhost ✓");
    Thread.Sleep(200);
    Check(Paste() == "from\r\nhost ✓", $"clipboard has {Paste()}");
    Copy("secret", "ExcludeClipboardContentFromMonitorProcessing");
    Thread.Sleep(200);
    Copy("secret", "CanIncludeInClipboardHistory");
    Thread.Sleep(200);
    Copy("after ✓");
    Thread.Sleep(200);
    Check(Sent() == "before\nfocus|after ✓", $"sent {Sent()}");
    return "both ways, without echoes and passwords";
  }

  private static void Copy(string text, string? mark = null) {
    Check(PInvoke.OpenClipboard(HWND.Null), "clipboard is busy");
    PInvoke.EmptyClipboard();
    Put(13, text + '\0');
    if (mark != null) Put(PInvoke.RegisterClipboardFormat(mark), "\0\0");
    PInvoke.CloseClipboard();
  }

  private static void Put(uint format, string text) {
    var memory = PInvoke.GlobalAlloc(Windows.Win32.System.Memory.GLOBAL_ALLOC_FLAGS.GMEM_MOVEABLE, (nuint)text.Length * sizeof(char));
    text.CopyTo(new Span<char>(PInvoke.GlobalLock(memory), text.Length));
    PInvoke.GlobalUnlock(memory);
    PInvoke.SetClipboardData(format, (HANDLE)(nint)memory.Value);
  }

  private static string Paste() {
    Check(PInvoke.OpenClipboard(HWND.Null), "clipboard is busy");
    var memory = (HGLOBAL)(nint)PInvoke.GetClipboardData(13).Value;
    var text = memory.IsNull ? "" : new string((char*)PInvoke.GlobalLock(memory));
    PInvoke.GlobalUnlock(memory);
    PInvoke.CloseClipboard();
    return text;
  }
}
#endif
