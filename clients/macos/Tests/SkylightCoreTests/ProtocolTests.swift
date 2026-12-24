import XCTest

@testable import SkylightCore

final class ProtocolTests: XCTestCase {
  private func frame(_ sequence: UInt32, key: Bool = false) -> HostMessage { HostMessage(sequence: sequence, flags: key ? 1 : 0) }

  private func sound(_ sequence: UInt32, _ before: UInt8, _ packet: UInt8) -> HostMessage {
    HostMessage(sequence: sequence, flags: 4, payload: Data([1, 0, before, packet]))
  }

  func testAsksForASession() {
    XCTAssertEqual(WebTransport.settings, Data([0, 4, 5, 0xAB, 0x60, 0x37, 0x42, 1]))
    let request = [UInt8](WebTransport.request)
    XCTAssertEqual(request[0], 1)
    XCTAssertEqual(Int(request[1]), request.count - 2)
    // :protocol is a literal name of 9 bytes: 7 in the first byte and 2 in the next.
    let headers: [[UInt8]] = [
      [0, 0, 0xCF, 0xD7, 0x27, 2], Array(":protocol".utf8), [12], Array("webtransport".utf8), [0x50, 8], Array("skylight".utf8), [0x51, 7], Array("/stream".utf8),
    ]
    XCTAssertEqual(Array(request[2...]), Array(headers.joined()))
    XCTAssertEqual(WebTransport.start(session: 0), Data([0x40, 0x41, 0]))
    XCTAssertEqual(WebTransport.start(session: 4), Data([0x40, 0x41, 4]))
    XCTAssertEqual(WebTransport.start(session: 400), Data([0x40, 0x41, 0x41, 0x90]))
  }

  func testTakesContentOutOfStreams() {
    XCTAssertEqual(WebTransport.content(Data([0x40, 0x54, 0, 5])), Data([5]))
    XCTAssertEqual(WebTransport.content(Data([9, 0x40, 0x54, 0x41, 0x90, 5]).dropFirst()), Data([5]))
    for other in [[], [0x40], [0x40, 0x54], [0x40, 0x54, 0x41], [0, 4, 0, 0]] as [[UInt8]] { XCTAssertNil(WebTransport.content(Data(other))) }
  }

  func testSaysHello() {
    let request = StreamRequest(visit: "abc", points: CGSize(width: 1470, height: 919), backingScale: 2, limitMbps: 20)
    XCTAssertEqual(request.hello(secret: "secret", again: false), "secret\nopen abc\nlimit 20\nscreen 2940 1838 2.0\n")
    XCTAssertTrue(request.hello(secret: "secret", again: true).hasPrefix("secret\nreturn abc\n"))
    XCTAssertEqual(StreamRequest(visit: "", points: CGSize(width: 10, height: 5), backingScale: 1, scale: 1.75, limitMbps: 5).screen, "screen 10 5 1.75")
  }

  func testReadsMessages() throws {
    var bytes = Data(count: 29)
    bytes[0] = 7
    bytes[4] = 3
    bytes[9] = 1  // 256 microseconds
    bytes[16] = 9
    bytes[24] = 0x50
    bytes[25] = 0xC3
    bytes[28] = 42
    // Slices do not start at index 0.
    for message in [bytes, (Data([1]) + bytes).dropFirst()] {
      let read = try XCTUnwrap(HostMessage(message))
      XCTAssertEqual(read.sequence, 7)
      XCTAssertEqual([read.isKey, read.isRepeat, read.isSound, read.isCursor], [true, true, false, false])
      XCTAssertEqual(read.presented, 0.000256)
      XCTAssertEqual(read.encoded, 0.000009)
      XCTAssertEqual(read.bitrateKbps, 50000)
      XCTAssertEqual(read.payload, Data([42]))
    }
    XCTAssertNil(HostMessage(bytes.prefix(28)))
  }

  func testKnowsTheCursor() {
    func name(_ payload: [UInt8]) -> String { HostMessage(sequence: 0, flags: 8, payload: Data(payload)).cursorName }
    XCTAssertEqual(name([0, 0, 0, 0, 0, 0, 0, 0]), "none")
    XCTAssertEqual(name([0, 0, 1, 0, 0, 0, 0, 0]), "default")
    let image: [UInt8] = [1, 0, 2, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8]
    XCTAssertEqual(name(image), "default")
    XCTAssertEqual(name(image + "text".utf8), "text")
    XCTAssertEqual(name([1, 0]), "default")
    XCTAssertEqual(name([255, 255, 255, 255, 0, 0, 0, 0]), "default")
  }

  func testFramesWaitForThoseBeforeThem() {
    var order = FrameOrder()
    func decoded(_ frames: HostMessage...) -> [UInt32] { frames.flatMap { order.add($0) }.map(\.sequence) }
    XCTAssertEqual(decoded(frame(0), frame(2)), [])
    XCTAssertEqual(decoded(frame(1, key: true)), [1, 2])
    XCTAssertEqual(decoded(frame(4), frame(5), frame(3)), [3, 4, 5])
    XCTAssertEqual(decoded(frame(3), frame(8)), [])
    XCTAssertEqual(decoded(frame(7, key: true)), [7, 8])  // 6 is not needed any more
    order.reset()
    XCTAssertEqual(decoded(frame(9), frame(10, key: true)), [10])
  }

  func testSoundSurvivesLosses() {
    var order = SoundOrder()
    func played(_ sounds: HostMessage...) -> [UInt8] { sounds.flatMap { order.add($0) }.compactMap(\.first) }
    XCTAssertEqual(played(sound(10, 9, 10), sound(11, 10, 11)), [9, 10, 11])
    XCTAssertEqual(played(sound(13, 12, 13)), [12, 13])  // 12 comes along
    XCTAssertEqual(played(sound(15, 14, 15), sound(14, 13, 14), sound(16, 15, 16)), [14, 15, 16])
    XCTAssertEqual(played(sound(20, 19, 20), sound(22, 21, 22)), [19, 20, 21, 22])  // 17 and 18 are lost
    XCTAssertEqual(played(HostMessage(sequence: 23, flags: 4, payload: Data([9, 0, 1])), HostMessage(sequence: 23, flags: 4, payload: Data([1]))), [])
  }

  func testSplitsNalUnits() {
    func units(_ bytes: [UInt8]) -> [[UInt8]] {
      bytes.withUnsafeBytes { raw in AnnexB.nalUnits(raw).map { Array(raw[$0]) } }
    }
    XCTAssertEqual(units([0, 0, 0, 1, 0x67, 1, 0, 0, 1, 0x68, 2, 0, 0, 0, 1, 0x65, 0, 3]), [[0x67, 1], [0x68, 2], [0x65, 0, 3]])
    XCTAssertEqual(units([0, 0, 1, 0x65, 0, 0, 3, 1, 0, 0]), [[0x65, 0, 0, 3, 1]])
    XCTAssertEqual(units([1, 2, 3]), [])
    XCTAssertEqual(units([]), [])
  }

  func testClockUsesTheShortestRoundTrip() {
    var clock = ClockSync()
    XCTAssertNil(clock.hostTime(at: 1))
    clock.add(sent: 10, received: 10.2, host: 5.19)
    clock.add(sent: 11, received: 11.01, host: 6.005)
    XCTAssertEqual(clock.roundTrip!, 0.01, accuracy: 1e-9)
    XCTAssertEqual(clock.hostTime(at: 12)!, 7, accuracy: 1e-9)
    for i in 0..<16 { clock.add(sent: Double(20 + i), received: Double(20 + i) + 0.1, host: 0) }
    XCTAssertEqual(clock.roundTrip!, 0.1, accuracy: 1e-9)
  }

  func testParsesHostAddresses() {
    XCTAssertEqual(HostAddress(" pc.local ")?.authority, "pc.local:48100")
    XCTAssertEqual(HostAddress(" pc.local ")?.display, "pc.local")
    XCTAssertEqual(HostAddress("192.168.0.2:48990")?.authority, "192.168.0.2:48990")
    XCTAssertEqual(HostAddress("https://pc:1234/")?.authority, "pc:1234")
    XCTAssertNil(HostAddress(""))
    XCTAssertNil(HostAddress("a b"))
  }
}
