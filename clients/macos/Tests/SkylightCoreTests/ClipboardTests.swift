import AppKit
import XCTest

@testable import SkylightCore

final class ClipboardTests: XCTestCase {
  func testSplitsAndJoinsText() {
    let text = String(repeating: "aé😀", count: 5000)
    let pieces = ClipboardText.chunks(text)
    XCTAssertGreaterThan(pieces.count, 1)
    XCTAssertTrue(pieces.allSatisfy { $0.utf16.count <= 8192 })
    var joiner = ClipboardText.Joiner()
    for piece in pieces.dropLast() { XCTAssertNil(joiner.add(piece, more: true)) }
    XCTAssertEqual(joiner.add(pieces.last!, more: false), text)
    XCTAssertEqual(ClipboardText.chunks(""), [])
  }

  func testDropsTextOverTheLimit() {
    var joiner = ClipboardText.Joiner()
    let half = String(repeating: "x", count: ClipboardText.limit / 2 + 1)
    XCTAssertNil(joiner.add(half, more: true))
    XCTAssertNil(joiner.add(half, more: false))
    XCTAssertEqual(joiner.add("next", more: false), "next")
  }

  /// Uses a pasteboard of its own, never the user's.
  func testSyncsBothWaysWithoutEchoes() {
    let board = NSPasteboard(name: .init("skylight.test.\(UUID().uuidString)"))
    defer { board.releaseGlobally() }
    var sent: [String] = []
    let sync = ClipboardSync(pasteboard: board) { sent.append($0) }
    func copy(_ text: String, _ extra: NSPasteboard.PasteboardType? = nil) {
      board.clearContents()
      board.setString(text, forType: .string)
      if let extra { board.setString("", forType: extra) }
    }
    copy("from mac")
    sync.check()
    sync.check()
    XCTAssertEqual(sent, ["from mac"])
    sync.receive("from host")
    XCTAssertEqual(board.string(forType: .string), "from host")
    sync.check()
    copy("from host")
    sync.check()
    copy("secret", .init("org.nspasteboard.ConcealedType"))
    sync.check()
    XCTAssertEqual(sent, ["from mac"])
    copy("again")
    sync.check()
    XCTAssertEqual(sent, ["from mac", "again"])
  }
}
