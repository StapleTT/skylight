using System.Net;
using System.Net.WebSockets;
using System.Text.Json;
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

/// <summary>A stream from a skylight host over a WebSocket, which connects again when it drops.</summary>
/// <remarks>Events come from background threads, one at a time.</remarks>
internal sealed class StreamConnection(HostAddress address, string fingerprint, string token, SessionRequest request) {
  /// <summary>The stream runs, for the first time or again.</summary>
  public event Action? Started;
  /// <summary>The connection dropped and is being restored.</summary>
  public event Action? Dropped;
  public event Action<MediaMessage>? Media;
  /// <summary>The host's cursor changed to a state named as in CSS.</summary>
  public event Action<string>? Cursor;
  /// <summary>The host copied text.</summary>
  public event Action<string>? Copied;

  /// <summary>Clock of the current connection. The host counts from the start of each.</summary>
  public volatile ClockSync Clock = new();

  private readonly HostTrust trust = new(fingerprint);
  private readonly CancellationTokenSource stop = new();
  private volatile Channel<(ReadOnlyMemory<byte> Data, WebSocketMessageType Type)>? outgoing;
  private volatile bool closing;
  private bool started;
  private ClipboardText.Joiner copied = new();
  private (int Id, double Sent) asked;

  private sealed class EndedException(StreamEnd end, string text = "") : Exception(text) {
    public StreamEnd End => end;
  }

  /// <summary>Stream until the end, and say why it ended.</summary>
  public async Task<(StreamEnd End, string Text)> RunAsync() {
    var retry = new RetryPlan();
    while (true) {
      try {
        await ConnectAsync(retry);
        throw new WebSocketException(WebSocketError.ConnectionClosedPrematurely);
      } catch (EndedException e) {
        return (e.End, e.Message);
      } catch (Exception e) when (e is WebSocketException or OperationCanceledException or IOException or HttpRequestException) {
        if (closing) return (StreamEnd.Closed, "");
        if (trust.SawAnother) return (StreamEnd.Changed, "");
        if (!started || retry.Next(Time.Awake) is not { } wait) return (StreamEnd.Failed, PairingClient.Explain(e));
        Log.Write($"connection lost, retrying: {e.Message}");
        if (Interlocked.Exchange(ref outgoing, null) != null) Dropped?.Invoke();
        try { await Task.Delay(TimeSpan.FromSeconds(wait), stop.Token); } catch (OperationCanceledException) { return (StreamEnd.Closed, ""); }
      }
    }
  }

  /// <summary>End the stream on purpose, so the host restores its monitors at once instead of waiting for a reconnect.</summary>
  public void Close() {
    closing = true;
    Send("""{"type":"disconnect"}""");
    stop.CancelAfter(outgoing == null ? 0 : 500);  // the network may be gone
  }

  /// <summary>Ask for a frame that decodes on its own.</summary>
  public void RequestKeyframe() => Send("""{"type":"keyframe"}""");

  /// <summary>Put text on the host's clipboard.</summary>
  public void SendClipboard(string text) {
    var pieces = ClipboardText.Chunks(text);
    for (var i = 0; i < pieces.Count; i++) Send(JsonSerializer.Serialize(new { type = "clipboard", text = pieces[i], more = i < pieces.Count - 1 }));
  }

  public void SendInput(ReadOnlyMemory<byte> message) => outgoing?.Writer.TryWrite((message, WebSocketMessageType.Binary));

  private void Send(string message) => outgoing?.Writer.TryWrite((System.Text.Encoding.UTF8.GetBytes(message), WebSocketMessageType.Text));

  private async Task ConnectAsync(RetryPlan retry) {
    using var socket = new ClientWebSocket();
    socket.Options.RemoteCertificateValidationCallback = trust.Check;  // the token is only sent after this, so an impostor never sees it
    socket.Options.SetRequestHeader("Authorization", "Bearer " + token);
    socket.Options.SetRequestHeader("Origin", "https://" + address.Authority);
    socket.Options.CollectHttpResponseDetails = true;
    socket.Options.Proxy = null;
    // A network that went away does not close the connection, it only goes quiet.
    using var quiet = CancellationTokenSource.CreateLinkedTokenSource(stop.Token);
    quiet.CancelAfter(TimeSpan.FromSeconds(10));
    try {
      await socket.ConnectAsync(new($"wss://{address.Authority}/api/browser/stream"), quiet.Token);
    } catch (WebSocketException) when (socket.HttpStatusCode == HttpStatusCode.Unauthorized) {
      throw new EndedException(StreamEnd.Unpaired);
    }
    Clock = new();
    copied = new();
    // Coming back must not push aside a device that took over meanwhile.
    await socket.SendAsync(JsonSerializer.SerializeToUtf8Bytes(request with { resume_only = started }), WebSocketMessageType.Text, true, quiet.Token);

    var queue = Channel.CreateUnbounded<(ReadOnlyMemory<byte> Data, WebSocketMessageType Type)>(new() { SingleReader = true });
    var sending = Task.CompletedTask;
    using var ask = new Timer(_ => AskClock());
    try {
      var buffer = new byte[1 << 20];
      while (true) {
        var size = 0;
        while (true) {
          var part = await socket.ReceiveAsync(buffer.AsMemory(size), quiet.Token);
          if (part.MessageType == WebSocketMessageType.Close) return;
          size += part.Count;
          if (part.EndOfMessage) break;
          if (size == buffer.Length) Array.Resize(ref buffer, size * 2);
        }
        var received = Time.Now;
        quiet.CancelAfter(TimeSpan.FromSeconds(outgoing == null ? 10 : 5));
        var message = buffer.AsMemory(0, size);
        if (size > 0 && buffer[0] != '{') {
          if (MediaMessage.Parse(message) is { Kind: not MediaKind.None } media) Media?.Invoke(media);
          continue;
        }
        using var json = JsonDocument.Parse(message);
        if (json.RootElement.TryGetProperty("type", out var type) && type.GetString() == "started") {
          started = true;
          retry.Succeeded();
          outgoing = queue;
          sending = SendAllAsync(socket, queue.Reader, quiet.Token);
          ask.Change(0, 1000);
          Started?.Invoke();
        } else {
          Control(type.GetString(), json.RootElement, received);
        }
      }
    } finally {
      queue.Writer.TryComplete();
      quiet.Cancel();
      await sending;
    }
  }

  private static async Task SendAllAsync(ClientWebSocket socket, ChannelReader<(ReadOnlyMemory<byte> Data, WebSocketMessageType Type)> queue, CancellationToken cancel) {
    try {
      await foreach (var (data, type) in queue.ReadAllAsync(cancel)) await socket.SendAsync(data, type, true, cancel);
    } catch (Exception e) when (e is WebSocketException or OperationCanceledException or IOException or ObjectDisposedException) {
      // The receiving side notices as well and reports it.
    }
  }

  private void Control(string? type, JsonElement message, double received) {
    string? Text(string name) => message.TryGetProperty(name, out var value) ? value.GetString() : null;
    switch (type) {
      case "clock":
        if (message.TryGetProperty("id", out var id) && id.GetInt32() == asked.Id && message.TryGetProperty("us", out var us)) Clock.Add(asked.Sent, received, us.GetDouble() / 1e6);
        break;
      case "cursor":
        if (Text("state") is { } state) Cursor?.Invoke(state);
        break;
      case "clipboard":
        if (copied.Add(Text("text") ?? "", message.TryGetProperty("more", out var more) && more.ValueKind == JsonValueKind.True) is { } text) Copied?.Invoke(text);
        break;
      case "error":
        if (message.TryGetProperty("status", out var status) && status.GetInt32() == 409) {
          throw new EndedException(StreamEnd.Failed, "The connection was lost. Meanwhile the stream ended or another device took over.");
        }
        throw new EndedException(StreamEnd.Failed, Text("text") ?? "The host refused the stream.");
      case "kicked":
        throw new EndedException(StreamEnd.Failed, "Another device took over the stream.");
      case "ended":
        throw new EndedException(closing ? StreamEnd.Closed : StreamEnd.Failed, $"The stream ended: {Text("reason") ?? "no reason given"}.");
    }
  }

  private void AskClock() {
    asked = (asked.Id + 1, Time.Now);  // a late reply is a useless sample
    Send($$"""{"type":"clock","id":{{asked.Id}}}""");
  }
}
