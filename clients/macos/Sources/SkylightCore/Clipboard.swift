import AppKit

/// Text split over several control messages, as src/browser/session.h describes.
public enum ClipboardText {
  /// Largest text in UTF-8 bytes, the same cap as the host's.
  public static let limit = 1 << 20

  /// Split text into pieces whose messages stay under the host's 64 KiB cap, never inside a character.
  public static func chunks(_ text: String, size: Int = 8192) -> [String] {
    var out: [String] = []
    var piece = String.UnicodeScalarView()
    var units = 0
    for scalar in text.unicodeScalars {
      let width = scalar.utf16.count
      if units + width > size {
        out.append(String(piece))
        piece = String.UnicodeScalarView()
        units = 0
      }
      piece.append(scalar)
      units += width
    }
    if units > 0 { out.append(String(piece)) }
    return out
  }

  /// Joins pieces from the host.
  public struct Joiner {
    private var text = ""

    public init() {}

    /// Add a piece; returns the whole text after the last one, or nil when it was over the limit.
    public mutating func add(_ piece: String, more: Bool) -> String? {
      if text.utf8.count <= ClipboardText.limit { text += piece }
      guard !more else { return nil }
      defer { text = "" }
      return text.isEmpty || text.utf8.count > ClipboardText.limit ? nil : text
    }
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
