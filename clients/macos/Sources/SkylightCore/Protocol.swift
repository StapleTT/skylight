import Foundation

/// First message of a stream, as `browser::parse_request()` on the host reads it.
public struct SessionRequest: Encodable, Equatable {
  public var client_id: String
  public var resume_only = false
  public var width: Int
  public var height: Int
  public var fps: Int
  public var bitrate_kbps: Int
  public var scale: Double

  /// Ask for a stream that fills a screen area exactly.
  ///
  /// - Parameters:
  ///   - points: Usable screen size in points, without the strip beside the notch.
  ///   - backingScale: Pixels per point.
  ///   - bitrateKbps: Video bitrate, or 0 to let the host choose.
  public init(clientID: String, points: CGSize, backingScale: Double, fps: Int, bitrateKbps: Int = 0) {
    client_id = clientID
    // Encoders want even sizes.
    width = Int(points.width * backingScale) & ~1
    height = Int(points.height * backingScale) & ~1
    self.fps = fps
    bitrate_kbps = bitrateKbps
    scale = backingScale
  }
}

/// Binary message from the host. The format is documented in src/browser/websocket.h.
public enum MediaMessage: Equatable {
  case video(idr: Bool, ptsMicroseconds: UInt64, frame: Data)
  case audio(Data)

  /// Parse a message; nil when it is malformed or of an unknown type.
  public init?(_ message: Data) {
    switch message.first {
    case 1 where message.count > 10:
      let pts = message.dropFirst(2).prefix(8).reduce(UInt64(0)) { $0 << 8 | UInt64($1) }
      self = .video(idr: message[message.startIndex + 1] & 1 == 1, ptsMicroseconds: pts, frame: message.dropFirst(10))
    case 2 where message.count > 1:
      self = .audio(message.dropFirst())
    default:
      return nil
    }
  }
}

/// H.264 Annex B parsing.
public enum AnnexB {
  /// Byte ranges of the NAL units in a frame, without their start codes.
  public static func nalUnits(_ bytes: UnsafeRawBufferPointer) -> [Range<Int>] {
    var units: [Range<Int>] = []
    var start: Int?
    var i = 0
    while i + 2 < bytes.count {
      if bytes[i + 2] > 1 {
        i += 3  // no start code can begin at any of these three bytes
      } else if bytes[i] == 0, bytes[i + 1] == 0, bytes[i + 2] == 1 {
        if let start { units.append(start..<trimmed(bytes, start, i)) }
        start = i + 3
        i += 3
      } else {
        i += 1
      }
    }
    if let start { units.append(start..<trimmed(bytes, start, bytes.count)) }
    return units.filter { !$0.isEmpty }
  }

  /// Drop the zeros that pad a unit or open the next four-byte start code.
  private static func trimmed(_ bytes: UnsafeRawBufferPointer, _ start: Int, _ end: Int) -> Int {
    var end = end
    while end > start, bytes[end - 1] == 0 { end -= 1 }
    return end
  }
}

/// Maps local time to the host's stream clock, so a frame's age can be measured.
public struct ClockSync {
  private var samples: [(roundTrip: Double, offset: Double)] = []

  public init() {}

  /// Add one exchange. Times are in seconds.
  public mutating func add(sent: Double, received: Double, host: Double) {
    samples.append((received - sent, host - (sent + received) / 2))
    if samples.count > 16 { samples.removeFirst() }
  }

  /// Shortest recent round trip, whose offset is the most accurate one.
  public var roundTrip: Double? { best?.roundTrip }

  /// Host stream time at a local time, or nil before the first exchange.
  public func hostTime(at local: Double) -> Double? { best.map { local + $0.offset } }

  private var best: (roundTrip: Double, offset: Double)? { samples.min { $0.roundTrip < $1.roundTrip } }
}

/// Address of a host's web UI.
public struct HostAddress: Codable, Hashable {
  public let host: String
  public let port: Int

  public init(host: String, port: Int) {
    self.host = host
    self.port = port
  }

  /// Parse `host`, `host:port` or a pasted web UI address; nil when it is not one.
  public init?(_ text: String) {
    let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
    guard let url = URLComponents(string: trimmed.contains("://") ? trimmed : "https://" + trimmed),
      let host = url.host, !host.isEmpty
    else { return nil }
    self.host = host
    port = url.port ?? 47990
  }

  public var authority: String { "\(host):\(port)" }

  /// As the user would type it.
  public var display: String { port == 47990 ? host : authority }
}
