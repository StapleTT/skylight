namespace Skylight.Core;

/// <summary>The few bytes that make a QUIC connection a WebTransport session, so that the host needs nothing of its own for this app.</summary>
/// <remarks>See RFC 9114, RFC 9204 and draft-ietf-webtrans-http3. The session is named after the stream that asks for it, which is the first one: 0.</remarks>
public static class WebTransport {
  /// <summary>Name of the protocol in the TLS handshake.</summary>
  public const string Protocol = "h3";

  /// <summary>Start of the first unidirectional stream: it is the control stream, and WebTransport is wanted.</summary>
  public static byte[] Settings { get; } = [0x00, 0x04, 0x05, 0xAB, 0x60, 0x37, 0x42, 0x01];

  /// <summary>Content of the first bidirectional stream: the request for a session.</summary>
  public static byte[] Request { get; } = MakeRequest();

  /// <summary>Start of a bidirectional stream in the session.</summary>
  public static byte[] StreamStart { get; } = [0x40, 0x41, 0x00];

  private static byte[] MakeRequest() {
    static byte[] Text(string text) => [(byte)text.Length, .. System.Text.Encoding.ASCII.GetBytes(text)];
    byte[] headers = [
      0, 0,  // no dynamic table
      0xCF,  // :method CONNECT
      0xD7,  // :scheme https
      0x27, 9 - 7, .. Text(":protocol")[1..], .. Text("webtransport"),
      0x50, .. Text("skylight"),  // :authority, which the host does not look at
      0x51, .. Text("/stream"),  // :path
    ];
    return [0x01, (byte)headers.Length, .. headers];
  }

  /// <summary>Content of a unidirectional stream from the host, or null for one that only HTTP/3 itself needs.</summary>
  public static ReadOnlyMemory<byte>? Content(ReadOnlyMemory<byte> stream) =>
    stream.Span.StartsWith((ReadOnlySpan<byte>)[0x40, 0x54, 0x00]) ? stream[3..] : (ReadOnlyMemory<byte>?)null;
}
