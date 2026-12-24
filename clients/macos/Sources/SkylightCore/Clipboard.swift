import AppKit

/// Text as one line, as src/clipboard.rs has it.
public enum ClipboardText {
  /// Largest text in UTF-8 bytes, the same as the host's.
  public static let limit = 1 << 20

  public static func escape(_ text: String) -> String {
    var line = String.UnicodeScalarView()
    for scalar in text.unicodeScalars {
      switch scalar {
      case "\\": line.append(contentsOf: "\\\\".unicodeScalars)
      case "\n": line.append(contentsOf: "\\n".unicodeScalars)
      case "\r": line.append(contentsOf: "\\r".unicodeScalars)
      default: line.append(scalar)
      }
    }
    return String(line)
  }

  public static func unescape(_ line: String) -> String {
    var text = String.UnicodeScalarView()
    var escaped = false
    for scalar in line.unicodeScalars {
      if !escaped, scalar == "\\" {
        escaped = true
        continue
      }
      text.append(escaped && scalar == "n" ? "\n" : escaped && scalar == "r" ? "\r" : scalar)
      escaped = false
    }
    return String(text)
  }
}

/// Keeps a Mac pasteboard and the host's clipboard the same. Use it from the main thread.
public final class ClipboardSync {
  private let pasteboard: NSPasteboard
  private let send: (String) -> Void
  private var seen: Int?
  private var shared: String?  // text both sides already have

  public init(pasteboard: NSPasteboard = .general, send: @escaping (String) -> Void) {
    self.pasteboard = pasteboard
    self.send = send
  }

  /// Put text the host copied on the Mac's pasteboard.
  public func receive(_ text: String) {
    guard text != shared else { return }
    shared = text
    pasteboard.clearContents()
    pasteboard.setString(text, forType: .string)
    seen = pasteboard.changeCount
  }

  /// Send the Mac's text if it changed. Call it only while the user works in the stream: macOS may ask before it lets
  /// an app read what another one copied.
  public func check() {
    guard pasteboard.changeCount != seen else { return }
    seen = pasteboard.changeCount
    // Password managers mark their entries so that clipboard histories, which the host may run, do not keep them.
    let types = pasteboard.types ?? []
    guard !types.contains(NSPasteboard.PasteboardType("org.nspasteboard.ConcealedType")),
      types.contains(.string), let text = pasteboard.string(forType: .string), !text.isEmpty, text != shared,
      text.utf8.count <= ClipboardText.limit
    else { return }
    shared = text
    send(text)
  }
}
