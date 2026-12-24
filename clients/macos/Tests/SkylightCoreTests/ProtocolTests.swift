import XCTest

@testable import SkylightCore

final class ProtocolTests: XCTestCase {
  func testRequestFillsTheScreenInEvenPixels() throws {
    let air = SessionRequest(clientID: "a", points: CGSize(width: 1470, height: 919), backingScale: 2, fps: 60)
    XCTAssertEqual([air.width, air.height], [2940, 1838])
    let odd = SessionRequest(clientID: "a", points: CGSize(width: 1367, height: 769), backingScale: 1, fps: 60)
    XCTAssertEqual([odd.width, odd.height], [1366, 768])
    let json = try JSONSerialization.jsonObject(with: JSONEncoder().encode(air)) as? [String: Any]
    XCTAssertEqual(json?["client_id"] as? String, "a")
    XCTAssertEqual(json?["scale"] as? Double, 2)
    XCTAssertEqual(json?["bitrate_kbps"] as? Int, 0)
    XCTAssertEqual(SessionRequest(clientID: "a", points: .zero, backingScale: 1, fps: 60, bitrateKbps: 8000).bitrate_kbps, 8000)
  }

  func testParsesMedia() {
    let video = Data([1, 1, 0, 0, 0, 0, 0, 1, 0, 2, 9, 8])
    XCTAssertEqual(MediaMessage(video), .video(idr: true, ptsMicroseconds: 65538, frame: Data([9, 8])))
    // Slices do not start at index 0.
    XCTAssertEqual(MediaMessage((Data([7]) + video).dropFirst()), .video(idr: true, ptsMicroseconds: 65538, frame: Data([9, 8])))
    XCTAssertEqual(MediaMessage(Data([2, 5])), .audio(Data([5])))
    for bad in [[], [1, 0, 0], [2], [9, 1]] as [[UInt8]] { XCTAssertNil(MediaMessage(Data(bad))) }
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
    XCTAssertEqual(HostAddress(" pc.local ")?.authority, "pc.local:47990")
    XCTAssertEqual(HostAddress("192.168.0.2:48990")?.authority, "192.168.0.2:48990")
    XCTAssertEqual(HostAddress("https://pc:47990/stream")?.authority, "pc:47990")
    XCTAssertNil(HostAddress(""))
    XCTAssertNil(HostAddress("a b"))
  }
}
