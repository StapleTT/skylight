import XCTest

@testable import SkylightCore

final class InputTests: XCTestCase {
  func testMessageBytes() {
    XCTAssertEqual(InputMessage.mouse(x: 0x0102, y: 3, width: 2940, height: 1846).data, Data([1, 2, 1, 3, 0, 0x7C, 0x0B, 0x36, 0x07]))
    XCTAssertEqual(InputMessage.button(3, down: true).data, Data([3, 3, 1]))
    XCTAssertEqual(InputMessage.key(0x5B, down: true, .command).data, Data([4, 0x5B, 0, 1, 8]))
    XCTAssertEqual(InputMessage.scroll(vertical: -120, horizontal: 1).data, Data([5, 0x88, 0xFF, 1, 0]))
    XCTAssertEqual(InputMessage.fingerScroll(vertical: 10, horizontal: -1).data, Data([10, 10, 0, 0xFF, 0xFF]))
  }

  func testKeyMapHasEveryLetterDigitAndModifierOnce() {
    let codes = (0..<128).compactMap { KeyMap.windowsCode($0) }
    for code in Array(0x30...0x39) + Array(0x41...0x5A) + Array(0x70...0x83) + Array(0x60...0x69) + Array(0xA0...0xA5) + [0x5B, 0x5C] {
      XCTAssertEqual(codes.filter { $0 == UInt16(code) }.count, 1, "code \(code)")
    }
    XCTAssertEqual(KeyMap.windowsCode(12), 0x51)  // Q
    XCTAssertEqual(KeyMap.windowsCode(48), 0x09)  // Tab
    XCTAssertNil(KeyMap.windowsCode(63))  // Fn stays on the Mac
    for code in KeyMap.modifierFlags.keys { XCTAssertNotNil(KeyMap.windowsCode(code)) }
  }

  func testStateDropsRepeatsAndReleasesEverything() {
    var state = InputState()
    XCTAssertEqual(state.key(55, down: true, .command), .key(0x5B, down: true, .command))
    XCTAssertEqual(state.key(12, down: true, .command), .key(0x51, down: true, .command))
    XCTAssertNil(state.key(12, down: true, .command))
    XCTAssertEqual(state.key(12, down: false, .command), .key(0x51, down: false, .command))
    XCTAssertNil(state.key(12, down: false, .command))
    XCTAssertEqual(state.button(1, down: true), .button(1, down: true))
    XCTAssertNil(state.button(6, down: true))
    XCTAssertEqual(state.releaseAll(), [.key(0x5B, down: false, []), .button(1, down: false)])
    XCTAssertEqual(state.releaseAll(), [])
  }

  func testScrollKeepsFractions() {
    var state = InputState()
    XCTAssertNil(state.scroll(vertical: 0.06, horizontal: 0, fingers: true))
    XCTAssertEqual(state.scroll(vertical: 0.06, horizontal: -2, fingers: true), .fingerScroll(vertical: 1, horizontal: -20))
    XCTAssertEqual(state.scroll(vertical: 1e9, horizontal: 0, fingers: true), .fingerScroll(vertical: 32767, horizontal: 0))
    var wheel = InputState()
    XCTAssertEqual(wheel.scroll(vertical: -1, horizontal: 0, fingers: false), .scroll(vertical: -120, horizontal: 0))
  }

  func testMousePositionFollowsThePicture() {
    let picture = CGSize(width: 2940, height: 1846)
    XCTAssertEqual(mouseMessage(at: CGPoint(x: 735, y: 461.5), picture: picture, in: CGSize(width: 1470, height: 923)), .mouse(x: 1470, y: 923, width: 2940, height: 1846))
    // 100 points of border on each side
    let wide = CGSize(width: 1670, height: 923)
    XCTAssertEqual(mouseMessage(at: CGPoint(x: 100, y: 0), picture: picture, in: wide), .mouse(x: 0, y: 0, width: 2940, height: 1846))
    XCTAssertEqual(mouseMessage(at: CGPoint(x: 5, y: 2000), picture: picture, in: wide), .mouse(x: 0, y: 1845, width: 2940, height: 1846))
    XCTAssertNil(mouseMessage(at: .zero, picture: .zero, in: wide))
    XCTAssertNil(mouseMessage(at: .zero, picture: picture, in: .zero))
  }
}
