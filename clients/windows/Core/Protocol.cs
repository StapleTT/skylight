using System.Buffers.Binary;
using System.Globalization;
using System.Text;
using System.Text.Json.Serialization;

namespace Skylight.Core;

/// <summary>What to ask the host for.</summary>
/// <param name="Visit">Random name of this stream, by which the host knows it when it comes back.</param>
/// <param name="Width">Width for a virtual screen in pixels.</param>
/// <param name="Height">Height for a virtual screen in pixels.</param>
/// <param name="Scale">Scaling of windows on it, 1 for 100 %.</param>
/// <param name="LimitMbps">Highest video bitrate.</param>
public sealed record StreamRequest(string Visit, int Width, int Height, double Scale, int LimitMbps) {
  /// <summary>The line about the window.</summary>
  public string Screen => string.Create(CultureInfo.InvariantCulture, $"screen {Width} {Height} {Scale}");

  /// <summary>The first lines of a connection, as src/server.rs describes them.</summary>
  public string Hello(string token, bool again) => $"{token}\n{(again ? "return" : "open")} {Visit}\nlimit {LimitMbps}\n{Screen}\n";
}

/// <summary>A frame, sound or cursor from the host. Each comes on a stream of its own, with a header that src/server.rs describes.</summary>
/// <param name="Presented">When the host showed it, in microseconds on its clock.</param>
/// <param name="Encoded">When it was encoded.</param>
public readonly record struct HostMessage(uint Sequence, uint Flags, ulong Presented, ulong Encoded, uint BitrateKbps, ReadOnlyMemory<byte> Payload) {
  private const int Header = 28;
  /// <summary>Whether the frame can be decoded without those before it.</summary>
  public bool IsKey => (Flags & 1) != 0;
  /// <summary>Whether the frame only sharpens the picture before it.</summary>
  public bool IsRepeat => (Flags & 2) != 0;
  public bool IsSound => (Flags & 4) != 0;
  public bool IsCursor => (Flags & 8) != 0;

  /// <summary>Read a message, or null when it is too short.</summary>
  public static HostMessage? Parse(ReadOnlyMemory<byte> message) {
    if (message.Length <= Header) return null;
    var bytes = message.Span;
    return new(
      BinaryPrimitives.ReadUInt32LittleEndian(bytes), BinaryPrimitives.ReadUInt32LittleEndian(bytes[4..]), BinaryPrimitives.ReadUInt64LittleEndian(bytes[8..]),
      BinaryPrimitives.ReadUInt64LittleEndian(bytes[16..]), BinaryPrimitives.ReadUInt32LittleEndian(bytes[24..]), message[Header..]);
  }

  /// <summary>The CSS name of a cursor, <c>none</c> for a hidden one, or <c>default</c> when it has no name.</summary>
  public string CursorName() {
    var bytes = Payload.Span;
    if (bytes.Length < 8) return "default";
    var (width, height) = (BinaryPrimitives.ReadUInt16LittleEndian(bytes), BinaryPrimitives.ReadUInt16LittleEndian(bytes[2..]));
    if (width == 0) return height == 0 ? "none" : "default";
    var image = 8 + 4L * width * height;
    return bytes.Length > image ? Encoding.ASCII.GetString(bytes[(int)image..]) : "default";
  }
}

/// <summary>Puts frames back in order: they overtake each other, but each needs the ones before it.</summary>
public sealed class FrameOrder {
  private readonly Dictionary<uint, HostMessage> waiting = [];
  private uint? next;  // null until a key frame

  /// <summary>Add a frame. Returns those that can be decoded now.</summary>
  public List<HostMessage> Add(HostMessage frame) {
    List<HostMessage> ready = [];
    if (frame.Sequence < next) return ready;
    waiting[frame.Sequence] = frame;
    // A key frame needs nothing before it, so whatever is still missing no longer matters.
    if (frame.IsKey) {
      next = frame.Sequence;
      foreach (var old in waiting.Keys.Where(s => s < next).ToList()) waiting.Remove(old);
    }
    while (next is { } wanted && waiting.Remove(wanted, out var found)) {
      ready.Add(found);
      next++;
    }
    return ready;
  }

  /// <summary>Wait for a key frame, on a new connection or after the decoder failed.</summary>
  public void Reset() {
    waiting.Clear();
    next = null;
  }
}

/// <summary>Puts sound back in order. Each message also has a copy of the packet before it, in case that one is lost.</summary>
public sealed class SoundOrder {
  /// <summary>Packets that may overtake one before it counts as lost.</summary>
  private const int Late = 3;
  private readonly SortedDictionary<uint, ReadOnlyMemory<byte>> waiting = [];
  private uint? next;

  /// <summary>Add a message. Returns the packets that can be decoded now.</summary>
  public List<ReadOnlyMemory<byte>> Add(HostMessage sound) {
    List<ReadOnlyMemory<byte>> ready = [];
    var payload = sound.Payload;
    if (payload.Length < 2) return ready;
    var start = 2 + BinaryPrimitives.ReadUInt16LittleEndian(payload.Span);
    if (start > payload.Length) return ready;
    if (start > 2 && sound.Sequence > 0) Add(sound.Sequence - 1, payload[2..start], ready);
    Add(sound.Sequence, payload[start..], ready);
    return ready;
  }

  private void Add(uint sequence, ReadOnlyMemory<byte> packet, List<ReadOnlyMemory<byte>> ready) {
    if (next is not { } wanted || sequence > wanted + 100) {
      waiting.Clear();
      next = sequence;
    } else if (sequence < wanted) {
      return;
    }
    waiting[sequence] = packet;
    if (waiting.Count > Late) next = waiting.Keys.First();
    while (waiting.Remove(next!.Value, out var found)) {
      ready.Add(found);
      next++;
    }
  }
}

/// <summary>Maps local time to the host's clock, so a frame's age can be measured. Times are in seconds. Safe to use from several threads.</summary>
public sealed class ClockSync {
  private readonly Queue<(double RoundTrip, double Offset)> samples = new();

  /// <summary>Add one exchange.</summary>
  public void Add(double sent, double received, double host) {
    lock (samples) {
      samples.Enqueue((received - sent, host - (sent + received) / 2));
      if (samples.Count > 20) samples.Dequeue();
    }
  }

  /// <summary>Shortest recent round trip, whose offset is the most accurate one.</summary>
  public double? RoundTrip => Best()?.RoundTrip;

  /// <summary>The host's time at a local time, or null before the first exchange.</summary>
  public double? HostTime(double local) => local + Best()?.Offset;

  private (double RoundTrip, double Offset)? Best() {
    lock (samples) return samples.Count == 0 ? null : samples.MinBy(s => s.RoundTrip);
  }
}

/// <summary>Address of a host.</summary>
public sealed record HostAddress(string Host, int Port) {
  public const int DefaultPort = 48100;

  /// <summary>Parse <c>host</c>, <c>host:port</c> or a pasted address of the dashboard; null when it is not one.</summary>
  public static HostAddress? Parse(string text) {
    text = text.Trim();
    if (text.Length == 0 || text.Any(char.IsWhiteSpace)) return null;
    // An unknown scheme keeps "no port given" apart from the default port of https.
    var rest = text.Contains("://") ? text[(text.IndexOf("://", StringComparison.Ordinal) + 3)..] : text;
    if (!Uri.TryCreate("skylight://" + rest, UriKind.Absolute, out var uri) || uri.Host.Length == 0) return null;
    return new(uri.Host, uri.Port > 0 ? uri.Port : DefaultPort);
  }

  [JsonIgnore]
  public string Authority => $"{Host}:{Port}";

  /// <summary>As the user would type it.</summary>
  [JsonIgnore]
  public string Display => Port == DefaultPort ? Host : Authority;
}
