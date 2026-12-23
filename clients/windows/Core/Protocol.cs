using System.Buffers.Binary;
using System.Text.Json.Serialization;

namespace Skylight.Core;

/// <summary>First message of a stream, as <c>browser::parse_request()</c> on the host reads it.</summary>
public sealed record SessionRequest(string client_id, bool resume_only, int width, int height, int fps, int bitrate_kbps, double scale) {
  /// <summary>Ask for a stream that fills a screen exactly.</summary>
  /// <param name="clientId">Identifies this stream when it reconnects.</param>
  /// <param name="width">Screen width in pixels.</param>
  /// <param name="height">Screen height in pixels.</param>
  /// <param name="scale">Display scaling, 1 for 100 %.</param>
  /// <param name="fps">Frame rate.</param>
  /// <param name="bitrateKbps">Video bitrate, or 0 to let the host choose.</param>
  public static SessionRequest Fill(string clientId, int width, int height, double scale, int fps, int bitrateKbps = 0) =>
    new(clientId, false, width & ~1, height & ~1, fps, bitrateKbps, scale);  // encoders want even sizes
}

/// <summary>Kinds of binary messages from the host. The format is documented in src/browser/websocket.h.</summary>
public enum MediaKind { None, Video, Audio }

/// <summary>Binary message from the host. Its payload is only valid until the next message.</summary>
public readonly record struct MediaMessage(MediaKind Kind, bool Idr, ulong PtsMicroseconds, ReadOnlyMemory<byte> Payload) {
  /// <summary>Parse a message. The kind is None when it is malformed or unknown.</summary>
  public static MediaMessage Parse(ReadOnlyMemory<byte> message) {
    var bytes = message.Span;
    if (bytes.Length > 10 && bytes[0] == 1) return new(MediaKind.Video, (bytes[1] & 1) == 1, BinaryPrimitives.ReadUInt64BigEndian(bytes[2..]), message[10..]);
    if (bytes.Length > 1 && bytes[0] == 2) return new(MediaKind.Audio, false, 0, message[1..]);
    return default;
  }
}

/// <summary>Maps local time to the host's stream clock, so a frame's age can be measured. Times are in seconds. Safe to use from several threads.</summary>
public sealed class ClockSync {
  private readonly Queue<(double RoundTrip, double Offset)> samples = new();

  /// <summary>Add one exchange.</summary>
  public void Add(double sent, double received, double host) {
    lock (samples) {
      samples.Enqueue((received - sent, host - (sent + received) / 2));
      if (samples.Count > 16) samples.Dequeue();
    }
  }

  /// <summary>Shortest recent round trip, whose offset is the most accurate one.</summary>
  public double? RoundTrip => Best()?.RoundTrip;

  /// <summary>Host stream time at a local time, or null before the first exchange.</summary>
  public double? HostTime(double local) => local + Best()?.Offset;

  private (double RoundTrip, double Offset)? Best() {
    lock (samples) return samples.Count == 0 ? null : samples.MinBy(s => s.RoundTrip);
  }
}

/// <summary>Address of a host's web UI.</summary>
public sealed record HostAddress(string Host, int Port) {
  public const int DefaultPort = 47990;

  /// <summary>Parse <c>host</c>, <c>host:port</c> or a pasted web UI address; null when it is not one.</summary>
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
