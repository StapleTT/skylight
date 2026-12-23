import AppKit
import XCTest

@testable import SkylightCore

final class CursorTests: XCTestCase {
  func testStatesGetTheirOwnCursors() {
    _ = NSApplication.shared  // AppKit loads cursors through the app's window server connection
    XCTAssertEqual(cursor(for: "text"), .iBeam)
    XCTAssertEqual(cursor(for: "pointer"), .pointingHand)
    XCTAssertEqual(cursor(for: "default"), .arrow)
    XCTAssertEqual(cursor(for: "something new"), .arrow)
    for state in ["ew-resize", "ns-resize", "nesw-resize", "nwse-resize", "col-resize", "row-resize", "move", "grab", "not-allowed"] {
      XCTAssertNotEqual(cursor(for: state), .arrow, state)
    }
    XCTAssertNotEqual(cursor(for: "nesw-resize").image.tiffRepresentation, cursor(for: "nwse-resize").image.tiffRepresentation)
  }
}
