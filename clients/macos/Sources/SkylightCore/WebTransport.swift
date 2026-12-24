import Foundation

/// The few bytes that make a QUIC connection a WebTransport session, so that the host needs nothing of its own for this app.
///
/// See RFC 9114, RFC 9204 and draft-ietf-webtrans-http3. A session is named after the stream that asked for it.
public enum WebTransport {
  /// Name of the protocol in the TLS handshake.
  public static let alpn = "h3"

  /// Start of the first one-way stream: it is the control stream, and WebTransport is wanted.
  public static let settings = Data([0x00, 0x04, 0x05, 0xAB, 0x60, 0x37, 0x42, 0x01])

  /// Content of the stream that asks for a session.
  public static let request: Data = {
    func text(_ text: String) -> [UInt8] { [UInt8(text.utf8.count)] + text.utf8 }
    var headers: [UInt8] = [
      0, 0,  // no dynamic table
      0xCF,  // :method CONNECT
      0xD7,  // :scheme https
    ]
    headers += [0x27, 9 - 7]  // a name of 9 bytes
    headers += ":protocol".utf8
    headers += text("webtransport")
    headers.append(0x50)  // :authority, which the host does not look at
    headers += text("skylight")
    headers.append(0x51)  // :path
    headers += text("/stream")
    return Data([0x01, UInt8(headers.count)] + headers)
  }()

  /// Start of a two-way stream in a session.
  public static func start(session: UInt64) -> Data { Data([0x40, 0x41] + number(session)) }

  /// Content of a one-way stream from the host, or nil for one that only HTTP/3 itself needs.
  public static func content(_ stream: Data) -> Data? {
    guard stream.count > 2, stream.starts(with: [0x40, 0x54]) else { return nil }
    let length: Int = 1 << Int(stream[stream.startIndex + 2] >> 6)  // of the session's name
    return stream.count >= 2 + length ? stream.dropFirst(2 + length) : nil
  }

  /// A number as QUIC writes it: the first two bits tell the length.
  static func number(_ value: UInt64) -> [UInt8] {
    let (length, mark): (Int, UInt8) =
      switch value {
      case ..<(1 << 6): (1, 0)
      case ..<(1 << 14): (2, 0x40)
      case ..<(1 << 30): (4, 0x80)
      default: (8, 0xC0)
      }
    var bytes = (0..<length).reversed().map { UInt8(truncatingIfNeeded: value >> ($0 * 8)) }
    bytes[0] |= mark
    return bytes
  }
}
