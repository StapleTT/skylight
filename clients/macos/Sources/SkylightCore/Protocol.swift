import Foundation

/// What to ask the host for.
public struct StreamRequest: Equatable {
  /// Random name of this stream, by which the host knows it when it comes back.
  public var visit: String
  /// Size for a virtual screen in pixels.
  public var width: Int
  public var height: Int
  /// Scaling of windows on it, 1 for 100 %.
  public var scale: Double
  /// Highest video bitrate.
  public var limitMbps: Int

  /// - Parameters:
  ///   - points: Size of the window's inside in points.
  ///   - backingScale: Pixels per point.
  ///   - scale: Scaling of windows, or nil for that of this Mac.
  public init(visit: String = UUID().uuidString, points: CGSize, backingScale: Double, scale: Double? = nil, limitMbps: Int) {
    self.visit = visit
    width = Int(points.width * backingScale)
    height = Int(points.height * backingScale)
    self.scale = scale ?? backingScale
    self.limitMbps = limitMbps
  }

  /// The line about the window.
  public var screen: String { "screen \(width) \(height) \(scale)" }

  /// The first lines of a connection, as src/server.rs describes them.
  public func hello(secret: String, again: Bool) -> String { "\(secret)\n\(again ? "return" : "open") \(visit)\nlimit \(limitMbps)\n\(screen)\n" }
}

/// A frame, sound or cursor from the host. Each comes on a stream of its own, with a header that src/server.rs describes.
public struct HostMessage: Equatable {
  private static let header = 28
  public var sequence: UInt32
  private var flags: UInt32
  /// When the host showed it, in seconds on its clock.
  public var presented = 0.0
  /// When it was encoded.
  public var encoded = 0.0
  public var bitrateKbps: UInt32 = 0
  public var payload: Data

  /// Whether the frame can be decoded without those before it.
  public var isKey: Bool { flags & 1 != 0 }
  /// Whether the frame only sharpens the picture before it.
  public var isRepeat: Bool { flags & 2 != 0 }
  public var isSound: Bool { flags & 4 != 0 }
  public var isCursor: Bool { flags & 8 != 0 }

  init(sequence: UInt32, flags: UInt32, payload: Data = Data()) {
    self.sequence = sequence
    self.flags = flags
    self.payload = payload
  }

  /// Read a message; nil when it is too short.
  public init?(_ message: Data) {
    guard message.count > Self.header else { return nil }
    func number(_ at: Int, _ size: Int) -> UInt64 {
      message.dropFirst(at).prefix(size).reversed().reduce(0) { $0 << 8 | UInt64($1) }
    }
    self.init(sequence: UInt32(number(0, 4)), flags: UInt32(number(4, 4)), payload: message.dropFirst(Self.header))
    presented = Double(number(8, 8)) / 1e6
    encoded = Double(number(16, 8)) / 1e6
    bitrateKbps = UInt32(number(24, 4))
  }

  /// The CSS name of a cursor, `none` for a hidden one, or `default` when it has no name.
  public var cursorName: String {
    let bytes = payload.prefix(8).map { Int($0) }
    guard bytes.count == 8 else { return "default" }
    let (width, height) = (bytes[0] | bytes[1] << 8, bytes[2] | bytes[3] << 8)
    if width == 0 { return height == 0 ? "none" : "default" }
    let name = payload.dropFirst(8 + 4 * width * height)
    return name.isEmpty ? "default" : String(decoding: name, as: UTF8.self)
  }
}

/// Puts frames back in order: they overtake each other, but each needs the ones before it.
public struct FrameOrder {
  private var waiting: [UInt32: HostMessage] = [:]
  private var next: UInt32?  // nil until a key frame

  public init() {}

  /// Add a frame. Returns those that can be decoded now.
  public mutating func add(_ frame: HostMessage) -> [HostMessage] {
    if let next, frame.sequence < next { return [] }
    waiting[frame.sequence] = frame
    // A key frame needs nothing before it, so whatever is still missing no longer matters.
    if frame.isKey {
      next = frame.sequence
      waiting = waiting.filter { $0.key >= frame.sequence }
    }
    var ready: [HostMessage] = []
    while let wanted = next, let found = waiting.removeValue(forKey: wanted) {
      ready.append(found)
      next = wanted &+ 1
    }
    return ready
  }

  /// Wait for a key frame, after the decoder failed.
  public mutating func reset() { self = FrameOrder() }
}

/// Puts sound back in order. Each message also has a copy of the packet before it, in case that one is lost.
public struct SoundOrder {
  /// Packets that may overtake one before it counts as lost.
  private static let late = 3
  private var waiting: [UInt32: Data] = [:]
  private var next: UInt32?

  public init() {}

  /// Add a message. Returns the packets that can be decoded now.
  public mutating func add(_ sound: HostMessage) -> [Data] {
    let size = sound.payload.prefix(2).map { Int($0) }
    guard size.count == 2 else { return [] }
    let start = 2 + (size[0] | size[1] << 8)
    guard start <= sound.payload.count else { return [] }
    var ready: [Data] = []
    if start > 2, sound.sequence > 0 { add(sound.sequence - 1, sound.payload.prefix(start).dropFirst(2), &ready) }
    add(sound.sequence, sound.payload.dropFirst(start), &ready)
    return ready
  }

  private mutating func add(_ sequence: UInt32, _ packet: Data, _ ready: inout [Data]) {
    if let next, sequence <= next &+ 100 {
      if sequence < next { return }
    } else {
      waiting = [:]
      next = sequence
    }
    waiting[sequence] = packet
    if waiting.count > Self.late { next = waiting.keys.min() }
    while let wanted = next, let found = waiting.removeValue(forKey: wanted) {
      ready.append(found)
      next = wanted &+ 1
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

/// Maps local time to the host's clock, so a frame's age can be measured.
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

  /// Host time at a local time, or nil before the first exchange.
  public func hostTime(at local: Double) -> Double? { best.map { local + $0.offset } }

  private var best: (roundTrip: Double, offset: Double)? { samples.min { $0.roundTrip < $1.roundTrip } }
}

/// Address of a host.
public struct HostAddress: Codable, Hashable {
  public static let defaultPort = 48100
  public let host: String
  public let port: Int

  public init(host: String, port: Int) {
    self.host = host
    self.port = port
  }

  /// Parse `host`, `host:port` or a pasted address of the dashboard; nil when it is not one.
  public init?(_ text: String) {
    let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
    guard let url = URLComponents(string: trimmed.contains("://") ? trimmed : "https://" + trimmed),
      let host = url.host, !host.isEmpty
    else { return nil }
    self.host = host
    port = url.port ?? Self.defaultPort
  }

  public var authority: String { "\(host):\(port)" }

  /// As the user would type it.
  public var display: String { port == Self.defaultPort ? host : authority }
}
