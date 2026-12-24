using System.Globalization;
using System.IO.Pipelines;
using System.Net;
using System.Net.Http.Json;
using System.Net.Quic;
using System.Net.Security;
using System.Net.Sockets;
using System.Security.Authentication;
using System.Security.Cryptography;
using System.Text;
using System.Threading.Channels;
using Skylight.Core;

namespace Skylight;

/// <summary>Why a stream ended or never started.</summary>
internal enum StreamEnd {
  /// <summary>On purpose.</summary>
  Closed,
  /// <summary>The host showed another certificate than when it was paired.</summary>
  Changed,
  /// <summary>The host does not know this PC any more.</summary>
  Unpaired,
  /// <summary>Anything else, with a text for the user.</summary>
  Failed,
}

/// <summary>A stream from a skylight host over WebTransport, which connects again when it drops.</summary>
/// <remarks>Events come from background threads, one at a time.</remarks>
internal sealed class StreamConnection(HostAddress address, string fingerprint, string token, StreamRequest request) {
  /// <summary>Seconds without an answer after which the host is gone. The first may take longer, as the host may have to change its screens.</summary>
  private const double Silence = 5, FirstSilence = 20;

  /// <summary>The stream is asked for once this is done. Frames that had to wait would look like a slow network to the host.</summary>
  public Task Ready = Task.CompletedTask;
  /// <summary>The stream runs, for the first time or again.</summary>
  public event Action? Started;
  /// <summary>The connection dropped and is being restored.</summary>
  public event Action? Dropped;
  /// <summary>A frame to decode, in the right order. Returns false when the decoder needs a key frame to go on.</summary>
  public Func<HostMessage, bool>? Frame;
  /// <summary>An Opus packet, in the right order.</summary>
  public event Action<ReadOnlyMemory<byte>>? Sound;
  /// <summary>The host's cursor changed to a state named as in CSS.</summary>
  public event Action<string>? Cursor;
  /// <summary>The host copied text.</summary>
  public event Action<string>? Copied;

  /// <summary>Clock of the host.</summary>
  public ClockSync Clock { get; } = new();

  private readonly HostTrust trust = new(fingerprint);
  private readonly CancellationTokenSource stop = new();
  private volatile StreamRequest request = request;
  private volatile Session? session;
  private Way? way;
  private bool started;

  /// <summary>How to reach the stream, as the host tells it: SHA-256 of the certificate there, and its address.</summary>
  private sealed record Way(int[] fingerprint, string? address);

  /// <summary>What belongs to one connection.</summary>
  private sealed class Session {
    public readonly Channel<string> Outgoing = Channel.CreateUnbounded<string>(new() { SingleReader = true });
    public readonly FrameOrder Frames = new();
    public readonly SoundOrder Sounds = new();
    public long LastCursor = -1;
    /// <summary>When the oldest ping without an answer went out, or 0.</summary>
    public double Asked;
    public bool Answered;
  }

  private sealed class EndedException(StreamEnd end, string text = "") : Exception(text) {
    public StreamEnd End => end;
  }

  /// <summary>Stream until the end, and say why it ended.</summary>
  public async Task<(StreamEnd End, string Text)> RunAsync() {
    var retry = new RetryPlan();
    while (true) {
      try {
        await ConnectAsync(retry);
        throw new IOException("The connection was lost.");
      } catch (EndedException e) {
        return (e.End, e.Message);
      } catch (Exception e) when (e is QuicException or AuthenticationException or OperationCanceledException or IOException or SocketException or HttpRequestException or ProblemException) {
        if (stop.IsCancellationRequested) return (StreamEnd.Closed, "");
        if (trust.SawAnother) return (StreamEnd.Changed, "");
        if (!started || retry.Next(Time.Awake) is not { } wait) return (StreamEnd.Failed, PairingClient.Explain(e));
        Log.Write($"connection lost, retrying: {e.Message}");
        if (Interlocked.Exchange(ref session, null) != null) Dropped?.Invoke();
        try { await Task.Delay(TimeSpan.FromSeconds(wait), stop.Token); } catch (OperationCanceledException) { return (StreamEnd.Closed, ""); }
      }
    }
  }

  /// <summary>End the stream on purpose.</summary>
  public void Close() => stop.Cancel();

  /// <summary>Send a line, see <see cref="InputMessage"/>. Without a connection it is dropped.</summary>
  public void Send(string line) => session?.Outgoing.Writer.TryWrite(line);

  /// <summary>Put text on the host's clipboard.</summary>
  public void SendClipboard(string text) => Send("clipboard " + ClipboardText.Escape(text));

  /// <summary>The window has another size in pixels, or another scaling. A virtual screen follows it.</summary>
  public void Resize(int width, int height, double scale) {
    var wanted = request with { Width = width, Height = height, Scale = scale };
    if (wanted == request) return;
    request = wanted;
    Send(wanted.Screen);
  }

  /// <summary>Ask over HTTPS, where the host has the certificate it was paired with.</summary>
  private async Task<Way> FindWayAsync(CancellationToken cancel) {
    using var client = PairingClient.Client(trust);
    try {
      return await client.GetFromJsonAsync<Way>($"https://{address.Authority}/way", cancel) ?? throw new ProblemException(PairingClient.Nonsense);
    } catch (Exception e) when (e is System.Text.Json.JsonException or NotSupportedException) {
      throw new ProblemException(PairingClient.Nonsense);
    } catch (Exception e) when (way != null && !trust.SawAnother && !cancel.IsCancellationRequested) {
      Log.Write($"using the earlier way: {e.Message}");
      return way;  // it rarely changes
    }
  }

  private async Task<QuicConnection> OpenAsync(CancellationToken cancel) {
    way = await FindWayAsync(cancel);
    var expected = way.fingerprint.Select(b => (byte)b).ToArray();
    // The host only listens on IPv4, and a name can stand for more than that.
    if (!IPAddress.TryParse(address.Host.Trim('[', ']'), out var ip) && !IPAddress.TryParse(way.address, out ip)) throw new SocketException((int)SocketError.HostNotFound);
    return await QuicConnection.ConnectAsync(new() {
      RemoteEndPoint = new IPEndPoint(ip, address.Port),
      ClientAuthenticationOptions = new() {
        ApplicationProtocols = [new(WebTransport.Protocol)],
        TargetHost = "skylight",
        // The secret is only sent after this, so an impostor never sees it.
        RemoteCertificateValidationCallback = (_, certificate, _, _) => certificate != null && SHA256.HashData(certificate.GetRawCertData()).AsSpan().SequenceEqual(expected),
      },
      DefaultCloseErrorCode = 0x100,  // H3_NO_ERROR
      DefaultStreamErrorCode = 0x10C,  // H3_REQUEST_CANCELLED
      MaxInboundUnidirectionalStreams = 1000,  // each frame and sound has its own
      InitialReceiveWindowSizes = new() { Connection = 1 << 24, UnidirectionalStream = 1 << 22 },
      HandshakeTimeout = TimeSpan.FromSeconds(Silence),
      IdleTimeout = TimeSpan.FromSeconds(10),
    }, cancel);
  }

  private async Task ConnectAsync(RetryPlan retry) {
    using var over = CancellationTokenSource.CreateLinkedTokenSource(stop.Token);
    await using var connection = await OpenAsync(over.Token);
    await using var settings = await connection.OpenOutboundStreamAsync(QuicStreamType.Unidirectional, over.Token);
    await settings.WriteAsync(WebTransport.Settings, over.Token);
    await using var asking = await connection.OpenOutboundStreamAsync(QuicStreamType.Bidirectional, over.Token);
    await asking.WriteAsync(WebTransport.Request, over.Token);
    await using var lines = await connection.OpenOutboundStreamAsync(QuicStreamType.Bidirectional, over.Token);
    await Ready;
    var hello = request;
    await lines.WriteAsync((byte[])[.. WebTransport.StreamStart, .. Encoding.UTF8.GetBytes(hello.Hello(token, started))], over.Token);

    var current = new Session();
    var gate = new Lock();  // events come one at a time
    var isOver = false;
    void Begin() {
      if (session == current) return;
      started = true;
      retry.Succeeded();
      session = current;
      Started?.Invoke();
      if (request != hello) Send(request.Screen);  // it changed meanwhile
    }
    void OnLine(string line, double received) {
      var (kind, rest) = line.IndexOf(' ') is var space and >= 0 ? (line[..space], line[(space + 1)..]) : (line, null);
      switch (kind) {
        case "pong" when rest?.Split(' ') is [var sent, var host]:
          Clock.Add(double.Parse(sent, CultureInfo.InvariantCulture), received, double.Parse(host, CultureInfo.InvariantCulture) / 1e6);
          Volatile.Write(ref current.Asked, 0);
          current.Answered = true;
          Begin();
          break;
        case "clipboard" when rest != null:
          Copied?.Invoke(ClipboardText.Unescape(rest));
          break;
        case "bye":
          var reason = rest ?? "no reason given";
          throw new EndedException(reason.StartsWith("this device is not paired") ? StreamEnd.Unpaired : StreamEnd.Failed, char.ToUpperInvariant(reason[0]) + reason[1..] + ".");
      }
    }
    void OnMessage(HostMessage message) {
      Begin();
      if (message.IsCursor) {
        if (message.Sequence <= current.LastCursor) return;
        current.LastCursor = message.Sequence;
        Cursor?.Invoke(message.CursorName());
      } else if (message.IsSound) {
        foreach (var packet in current.Sounds.Add(message)) Sound?.Invoke(packet);
      } else {
        foreach (var frame in current.Frames.Add(message)) {
          if (Frame?.Invoke(frame) ?? false) {
            Send($"decoded {frame.Sequence}");
            continue;
          }
          current.Frames.Reset();
          Send("key");
          break;
        }
      }
    }

    async Task Ask() {
      for (var count = 0;; count++) {
        var now = Time.Now;
        var asked = Volatile.Read(ref current.Asked);
        if (asked > 0 && now - asked > (current.Answered ? Silence : FirstSilence)) throw new SocketException((int)SocketError.TimedOut);
        if (asked == 0) Volatile.Write(ref current.Asked, now);
        current.Outgoing.Writer.TryWrite(string.Create(CultureInfo.InvariantCulture, $"ping {now:R}"));
        await Task.Delay(count < 4 ? 50 : 1000, over.Token);  // the first few match the clocks sooner
      }
    }
    async Task Speak() {
      var text = new StringBuilder();
      while (await current.Outgoing.Reader.WaitToReadAsync(over.Token)) {
        text.Clear();
        while (current.Outgoing.Reader.TryRead(out var line)) text.Append(line).Append('\n');
        await lines.WriteAsync(Encoding.UTF8.GetBytes(text.ToString()), over.Token);
      }
    }
    async Task Listen() {
      using var reader = new StreamReader(lines, Encoding.UTF8, leaveOpen: true);
      while (await reader.ReadLineAsync(over.Token) is { } line) {
        var received = Time.Now;
        lock (gate) if (!isOver) OnLine(line, received);
      }
    }
    async Task Read(QuicStream stream) {
      byte[] content;
      await using (stream) {
        try {
          var reader = PipeReader.Create(stream, new(bufferSize: 1 << 16, minimumReadSize: 1 << 12));
          while (true) {
            var part = await reader.ReadAsync(over.Token);
            if (part.IsCompleted) {
              content = System.Buffers.BuffersExtensions.ToArray(part.Buffer);
              break;
            }
            reader.AdvanceTo(part.Buffer.Start, part.Buffer.End);
          }
          await reader.CompleteAsync();
        } catch (Exception e) when (e is QuicException or OperationCanceledException) {
          return;  // the host gave this frame up, or the connection is over
        }
      }
      if (WebTransport.Content(content) is { } payload && HostMessage.Parse(payload) is { } message) lock (gate) if (!isOver) OnMessage(message);
    }
    var failed = new TaskCompletionSource();
    async Task Receive() {
      while (true) {
        var stream = await connection.AcceptInboundStreamAsync(over.Token);
        _ = Task.Run(() => Read(stream)).ContinueWith(t => failed.TrySetException(t.Exception!.InnerException!), TaskContinuationOptions.OnlyOnFaulted);
      }
    }
    try {
      await await Task.WhenAny(Listen(), Speak(), Ask(), Receive(), failed.Task);
    } finally {
      over.Cancel();
      lock (gate) isOver = true;
      try { await connection.CloseAsync(0x100); } catch (QuicException) { }  // it is gone already
    }
  }
}
