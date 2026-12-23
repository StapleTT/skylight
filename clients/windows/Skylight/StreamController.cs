using Skylight.Core;

namespace Skylight;

/// <summary>Runs one stream in its own window.</summary>
internal sealed class StreamController {
  /// <summary>Numbers for one second of streaming. Guarded by itself.</summary>
  private sealed class Stats {
    public int Received;
    public long Bytes;
    public readonly List<double> Decode = [], Arrival = [], Display = [], Latency = [], ShownAt = [];
  }

  private readonly StreamConnection connection;
  private readonly SessionRequest request;
  private readonly string name;
  private readonly Lock gate = new();
  private Stats stats = new();  // guarded by `gate`
  private double lastShown;
  private readonly Settings settings;
  private volatile bool showStatistics;
  private volatile string cursor = "default";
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
  private bool waitingForKeyframe = true;
  private double lastKeyframeRequest;

  public StreamController(string name, HostAddress address, string fingerprint, string token, int bitrateKbps, Settings settings) {
    this.name = name;
    this.settings = settings;
    showStatistics = settings.Statistics;
    var screen = StreamWindow.Screen();
    request = SessionRequest.Fill(Guid.NewGuid().ToString(), screen.Width, screen.Height, screen.Scale, Math.Min(screen.Rate, 120), bitrateKbps);
    connection = new(address, fingerprint, token, request);
    connection.Started += OnStarted;
    connection.Dropped += () => {
      waitingForKeyframe = true;
      window?.SetReconnecting(true);
    };
    connection.Media += OnMedia;
    connection.Cursor += state => {
      cursor = state;
      window?.SetCursor(state);
#if TESTING
      Log.Write($"cursor {state}");
#endif
    };
  }

  /// <summary>Stream until the end, and say why it ended.</summary>
  public async Task<(StreamEnd End, string Text)> RunAsync() {
    Log.Write($"asking for {request.width}x{request.height}@{request.fps}, scale {request.scale}");
#if TESTING
    using var wifi = Environment.GetCommandLineArgs().Contains("--plain-wifi") ? null : new WifiStreaming();
#else
    using var wifi = new WifiStreaming();
#endif
    using var timer = new Timer(_ => Report(), null, 1000, 1000);
    try {
      return await Task.Run(connection.RunAsync);
    } finally {
      renderer?.Dispose();  // while its window still exists
      window?.Close();
      decoder?.Dispose();
      audio?.Dispose();
      clipboard?.Dispose();
    }
  }

  /// <summary>Disconnect and close the window.</summary>
  public void Close() => connection.Close();

  private void OnStarted() {
    if (window == null) {
      window = new(name, request.width, request.height, settings);
      window.SetCursor(cursor);  // may have been reported before the window opened
      window.Closed += Close;
      window.Input += message => connection.SendInput(message);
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
      window.Input += message => Log.Write($"input {Convert.ToHexString(message)}");
      if (Environment.GetCommandLineArgs().Contains("--input")) _ = Task.Delay(3000).ContinueWith(_ => InputTest.RunAsync(window.Handle));
#endif
      renderer = new(window.Handle, request.width, request.height);
      renderer.PictureShown += OnShown;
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
      decoder = new(renderer.Device, request.width, request.height);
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
      window.Show(settings.Fullscreen && !Environment.GetCommandLineArgs().Contains("--window"));
#else
      window.Show(settings.Fullscreen);
#endif
      Opened?.Invoke();
    } else {
      window.SetReconnecting(false);
    }
    connection.RequestKeyframe();
  }

  private void OnMedia(MediaMessage message) {
    if (message.Kind == MediaKind.Audio) audio?.Play(message.Payload.Span);
    if (message.Kind != MediaKind.Video || decoder == null || renderer == null || waitingForKeyframe && !message.Idr) return;
    var begin = Time.Now;
    var captured = message.PtsMicroseconds / 1e6;
    bool decoded;
    lock (renderer.Graphics) decoded = decoder.Decode(message.Payload.Span, (texture, slice) => renderer.Show(texture, slice, captured));
    if (!decoded) {
      waitingForKeyframe = true;
      if (begin - lastKeyframeRequest > 0.5) {
        lastKeyframeRequest = begin;
        connection.RequestKeyframe();
      }
      return;
    }
    waitingForKeyframe = false;
    var arrival = connection.Clock.HostTime(begin) - captured;
    lock (gate) {
      stats.Received++;
      stats.Bytes += message.Payload.Length;
      stats.Decode.Add(Time.Now - begin);
      if (arrival is { } age) stats.Arrival.Add(age);
    }
  }

  private void OnShown(Shown shown) {
    var age = connection.Clock.HostTime(shown.OnScreen) - shown.Captured;
    lock (gate) {
      stats.ShownAt.Add(shown.OnScreen);
      stats.Display.Add(shown.OnScreen - shown.Decoded);
      if (age is { } latency) stats.Latency.Add(latency);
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
    // Even pacing matters as much as the rate: a picture that stays for two refreshes is a visible hitch.
    List<double> steps = [];
    foreach (var time in last.ShownAt) {
      if (lastShown > 0) steps.Add(time - lastShown);
      lastShown = time;
    }
    var sound = audio?.Buffer.TakeReport() ?? default;
    var late = steps.Count(s => s > 1.5 / request.fps);
    if (showStatistics && window != null) {
      var second = new StreamStatistics(
        request.width, request.height, request.fps, last.Received, last.ShownAt.Count, late, last.Bytes * 8 / 1e6, At(last.Latency, 0.5), At(last.Latency, 0.95), At(last.Decode, 0.5),
        connection.Clock.RoundTrip * 1000, audio == null ? null : sound.BufferedFrames / 48, sound.Gaps);
      renderer?.ShowText(TextPlace.Corner, second.ToText(), window.Unit);
    }
    Log.Write(
      $"{last.ShownAt.Count} fps, {last.Bytes * 8 / 1e6:F1} Mbps, decode {Ms(last.Decode, 0.5)} ms, latency {Ms(last.Latency, 0.5)} ms (p95 {Ms(last.Latency, 0.95)}), " +
      $"received {last.Received}, {late} hitches, longest {Ms(steps, 1)} ms, arrival {Ms(last.Arrival, 0.5)} ms (worst {Ms(last.Arrival, 1)}), display {Ms(last.Display, 0.5)} ms, " +
      $"round trip {connection.Clock.RoundTrip * 1000:F1} ms, sound delay {sound.BufferedFrames / 48} of {sound.TargetFrames / 48} ms, {sound.Gaps} gaps, {sound.Skips} skips");
  }
}
