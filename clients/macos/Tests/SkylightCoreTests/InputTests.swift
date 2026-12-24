import XCTest

@testable import SkylightCore

final class InputTests: XCTestCase {
  func testMessagesHaveTheHostsFormat() {
    XCTAssertEqual(InputMessage.button(3, down: true), "button 273 1")
    XCTAssertNil(InputMessage.button(6, down: true))
    XCTAssertEqual(InputMessage.key(125, down: false), "press 125 0")
    XCTAssertEqual(InputMessage.scroll(right: -0.125, down: 1000), "scroll -0.125 100.0")
    XCTAssertEqual(InputMessage.scroll(right: -0.0001, down: 0.0004), "scroll 0.0 0.0")
  }

  func testEveryUsualKeyHasACodeOfItsOwn() {
    let codes = (0..<128).compactMap { KeyMap.code($0) }
    XCTAssertEqual(codes.count, Set(codes).count)
    // Main block, function keys, keypad, navigation and modifiers, see linux/input-event-codes.h.
    for code in Array(1...69) + Array(71...83) + Array(86...88) + Array(96...98) + Array(100...111) + [125, 126] where code != 101 {
      XCTAssertTrue(codes.contains(code), "code \(code)")
    }
    XCTAssertEqual(KeyMap.code(12), 16)  // Q
    XCTAssertEqual(KeyMap.code(48), 15)  // Tab
    XCTAssertNil(KeyMap.code(63))  // Fn stays on the Mac
    for code in KeyMap.modifierFlags.keys { XCTAssertNotNil(KeyMap.code(code)) }
  }

  func testStateDropsRepeatsAndReleasesEverything() {
    var state = InputState()
    XCTAssertEqual(state.key(55, down: true), "press 125 1")
    XCTAssertEqual(state.key(12, down: true), "press 16 1")
    XCTAssertNil(state.key(12, down: true))
    XCTAssertEqual(state.key(12, down: false), "press 16 0")
    XCTAssertNil(state.key(12, down: false))
    XCTAssertEqual(state.button(1, down: true), "button 272 1")
    XCTAssertNil(state.button(6, down: true))
    XCTAssertTrue(state.holding)
    XCTAssertEqual(state.releaseAll(), "release")
    XCTAssertFalse(state.holding)
    XCTAssertNil(state.releaseAll())
  }

  func testWheelsAndFingersScroll() {
    let state = InputState()
    XCTAssertNil(state.scroll(right: 0, down: 0, fingers: true, speed: 1))
    XCTAssertEqual(state.scroll(right: -10, down: 5, fingers: true, speed: 2), "scroll -0.2 0.1")
    XCTAssertEqual(state.scroll(right: 0, down: 1, fingers: false, speed: 2), "scroll 0.0 1.0")
  }

  func testMousePositionFollowsThePicture() {
    func at(_ x: Double, _ y: Double, _ width: Double, _ height: Double) -> String? {
      InputMessage.mouse(at: CGPoint(x: x, y: y), picture: CGSize(width: 2940, height: 1846), in: CGSize(width: width, height: height))
    }
    XCTAssertEqual(at(735, 461.5, 1470, 923), "move 32768 32768")
    XCTAssertEqual(at(100, 0, 1670, 923), "move 0 0")  // 100 points of border on each side
    XCTAssertEqual(at(5, 2000, 1670, 923), "move 0 65535")
    XCTAssertNil(at(0, 0, 0, 0))
    XCTAssertNil(InputMessage.mouse(at: .zero, picture: .zero, in: CGSize(width: 5, height: 5)))
    // Sharp instead of slightly larger
    XCTAssertEqual(fit(picture: CGSize(width: 2940, height: 1846), in: CGSize(width: 2950, height: 1877)), CGRect(x: 5, y: 15, width: 2940, height: 1846))
  }
}
