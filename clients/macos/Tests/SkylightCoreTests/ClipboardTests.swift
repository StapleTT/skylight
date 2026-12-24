import AppKit
import XCTest

@testable import SkylightCore

final class ClipboardTests: XCTestCase {
  func testTextFitsInOneLine() {
    for text in ["", "aé😀", "one\ntwo\r\nthree", "C:\\new\\", "\\\n\\n"] {
      let line = ClipboardText.escape(text)
      XCTAssertFalse(line.unicodeScalars.contains { $0 == "\n" || $0 == "\r" })
      XCTAssertEqual(ClipboardText.unescape(line), text)
    }
    XCTAssertEqual(ClipboardText.escape("a\nb\\n"), "a\\nb\\\\n")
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
