using Skylight.Core;

namespace Skylight;

/// <summary>Runs one stream in its own window.</summary>
internal sealed class StreamController {
  /// <summary>Numbers for one second of streaming. Guarded by itself.</summary>
  private sealed class Stats {
    public int Received, Shown;
    public long Bytes;
    public readonly List<double> Decode = [], Arrival = [], Display = [], Latency = [];
  }

  private readonly StreamConnection connection;
  private readonly StreamRequest request;
  private readonly string name;
  private readonly Lock gate = new();
  private Stats stats = new();  // guarded by `gate`
  private (int Width, int Height) picture;
  private uint bitrateKbps;
  private int seconds;
  private readonly Settings settings;
  private volatile bool showStatistics;
  private volatile string cursor = "default";
  private bool opened;
  private StreamWindow? window;
#if TESTING
  public nint Handle => window!.Handle;
#endif
  /// <summary>The stream is on screen. Comes from another thread, once.</summary>
  public event Action? Opened;
  private Renderer? renderer;
  private VideoDecoder? decoder;
  private AudioPlayer? audio;
  private Clipboard? clipboard;

  public StreamController(string name, HostAddress address, string fingerprint, string token, int limitMbps, Settings settings) {
    this.name = name;
    this.settings = settings;
    showStatistics = settings.Statistics;
    var size = StreamWindow.FirstSize(Fullscreen);
    request = new(Guid.NewGuid().ToString("N"), size.Width, size.Height, Scale(size.Scale), limitMbps);
    connection = new(address, fingerprint, token, request);
    connection.Started += OnStarted;
    connection.Dropped += () => window?.SetReconnecting(true);
    connection.Frame = OnFrame;
    connection.Sound += packet => audio?.Play(packet.Span);
    connection.Cursor += state => {
      cursor = state;
      window?.SetCursor(state);
#if TESTING
      Log.Write($"cursor {state}");
#endif
    };
  }

#if TESTING
  private bool Fullscreen => settings.Fullscreen && !Environment.GetCommandLineArgs().Contains("--window");
#else
  private bool Fullscreen => settings.Fullscreen;
#endif

  private double Scale(double own) => settings.Scale == 0 ? own : settings.Scale / 100.0;

  /// <summary>Stream until the end, and say why it ended.</summary>
  public async Task<(StreamEnd End, string Text)> RunAsync() {
    Log.Write($"asking for {request.Width}x{request.Height}, scale {request.Scale}");
#if TESTING
    using var wifi = Environment.GetCommandLineArgs().Contains("--plain-wifi") ? null : new WifiStreaming();
#else
    using var wifi = new WifiStreaming();
#endif
    using var timer = new Timer(_ => Report(), null, 1000, 1000);
    connection.Ready = Task.Run(Prepare);
    try {
      return await Task.Run(connection.RunAsync);
    } finally {
      await connection.Ready.ConfigureAwait(ConfigureAwaitOptions.SuppressThrowing | ConfigureAwaitOptions.ContinueOnCapturedContext);
      renderer?.Dispose();  // while its window still exists
      window?.Close();
      decoder?.Dispose();
      audio?.Dispose();
      clipboard?.Dispose();
    }
  }

  /// <summary>Disconnect and close the window.</summary>
  public void Close() => connection.Close();

  /// <summary>Make the window while the connection is made. It takes up to a second.</summary>
  private void Prepare() {
    window = new(name, settings);
    window.SetCursor(cursor);  // may have been reported before the window opened
    window.Closed += Close;
    window.Input += connection.Send;
    window.Settled += (width, height, scale) => connection.Resize(width, height, Scale(scale));
    if (settings.Sound) audio = new();
    if (App.Testing) {
      // Test runs never see or replace what the user copied.
      connection.Copied += text => Log.Write($"host copied {text.ReplaceLineEndings("|")}");
      _ = Task.Delay(4000).ContinueWith(_ => connection.SendClipboard("from laptop ✓\nline two"));
    } else if (settings.Clipboard) {
      clipboard = new(connection.SendClipboard);
      connection.Copied += clipboard.Receive;
      window.FocusChanged += clipboard.SetActive;
    }
#if TESTING
    window.Input += message => Log.Write($"input {message}");
    if (Environment.GetCommandLineArgs().Contains("--input")) _ = Task.Delay(3000).ContinueWith(_ => InputTest.RunAsync(window.Handle));
#endif
    renderer = new(window.Handle);
    renderer.PictureShown += OnShown;
    decoder = new(renderer.Device, request.Width, request.Height);  // it adapts if the pictures have another size
    window.Resized += renderer.Resize;
    window.MessageChanged += text => renderer.ShowText(TextPlace.Top, text, window.Unit);
    window.StatisticsToggled += () => {
      showStatistics = !showStatistics;
#if TESTING
      Log.Write($"statistics {(showStatistics ? "on" : "off")}");
#endif
      renderer.ShowText(TextPlace.Corner, showStatistics ? "Measuring…" : null, window.Unit);
    };
    window.FullscreenChanged += on => renderer.Fullscreen = on;
#if TESTING
    if (Environment.GetCommandLineArgs().Contains("--stress")) {
      var (drawing, unit) = (renderer!, window.Unit);
      _ = Task.Run(async () => {
        // Goes on for a moment after the stream ended.
        for (var end = Time.Now + 7; Time.Now < end; await Task.Delay(1)) {
          drawing.ShowText(TextPlace.Top, Random.Shared.Next(3) == 0 ? null : $"stress {Time.Now}", unit);
          drawing.Resize(1920, 1080);
        }
        Log.Write("test: stress done");
      }).ContinueWith(t => Log.Write($"test: stress failed: {t.Exception}"), TaskContinuationOptions.OnlyOnFaulted);
    }
#endif
  }

  private void OnStarted() {
    if (opened) {
      window!.SetReconnecting(false);
      return;
    }
    opened = true;
    window!.Show(Fullscreen);
    Opened?.Invoke();
  }

  private bool OnFrame(HostMessage frame) {
    if (renderer == null || decoder == null) return false;
    var begin = Time.Now;
    if (frame.IsKey && H264.Size(frame.Payload.Span) is { } size && size != picture) {
      Log.Write($"the picture is {size.Width}x{size.Height}");
      picture = size;
      window!.SetPicture(size.Width, size.Height);
    }
    var presented = frame.Presented / 1e6;
    bool decoded;
    lock (renderer.Graphics) decoded = decoder.Decode(frame.Payload.Span, (texture, slice) => renderer.Show(texture, slice, picture, frame.IsRepeat ? double.NaN : presented));
    if (!decoded) return false;
    var arrival = connection.Clock.HostTime(begin) - frame.Encoded / 1e6;
    lock (gate) {
      bitrateKbps = frame.BitrateKbps;
      stats.Received++;
      stats.Bytes += frame.Payload.Length;
      stats.Decode.Add(Time.Now - begin);
      if (arrival is { } age) stats.Arrival.Add(age);
    }
    return true;
  }

  private void OnShown(Shown shown) {
    var age = connection.Clock.HostTime(shown.OnScreen) - shown.Captured;
    lock (gate) {
      stats.Shown++;
      stats.Display.Add(shown.OnScreen - shown.Decoded);
      if (age is { } latency && !double.IsNaN(latency)) stats.Latency.Add(latency);
    }
  }

  private void Report() {
    Stats last;
    lock (gate) (last, stats) = (stats, new());
    static double? At(List<double> values, double part) {
      values.Sort();
      return values.Count == 0 ? null : values[Math.Min(values.Count - 1, (int)(values.Count * part))] * 1000;
    }
    static string Ms(List<double> values, double part) => At(values, part)?.ToString("F1") ?? "-";
    var sound = audio?.Buffer.TakeReport() ?? default;
    // Even pacing matters as much as the rate: a picture that comes a refresh later than the others is a visible hitch.
    var usual = At(last.Latency, 0.5) / 1000;
    var refresh = Refresh.Period;
    var late = last.Latency.Count(l => l > usual + refresh * 0.75);
    if (showStatistics && window != null) {
      var second = new StreamStatistics(
        picture.Width, picture.Height, last.Received, last.Shown, late, last.Bytes * 8 / 1e6, bitrateKbps / 1000.0, usual * 1000, At(last.Latency, 0.95), At(last.Decode, 0.5),
        connection.Clock.RoundTrip * 1000, audio == null ? null : sound.BufferedFrames / 48, sound.Gaps);
      renderer?.ShowText(TextPlace.Corner, second.ToText(), window.Unit);
    }
    var text =
      $"{last.Shown} fps, {last.Bytes * 8 / 1e6:F1} of {bitrateKbps / 1000.0:F1} Mbps, decode {Ms(last.Decode, 0.5)} ms, latency {Ms(last.Latency, 0.5)} ms (p95 {Ms(last.Latency, 0.95)}), " +
      $"received {last.Received}, {late} late, network {Ms(last.Arrival, 0.5)} ms (worst {Ms(last.Arrival, 1)}), display {Ms(last.Display, 0.5)} ms, " +
      $"round trip {connection.Clock.RoundTrip * 1000:F1} ms, sound delay {sound.BufferedFrames / 48} of {sound.TargetFrames / 48} ms, {sound.Gaps} gaps, {sound.Skips} skips";
    Log.Write(text);
    if (++seconds % 5 == 0 && last.Received > 0) connection.Send("stats " + text);  // for whoever looks at the host
  }
}
