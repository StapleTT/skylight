import CoreGraphics
import Foundation

/// Input for the host, as src/server.rs describes it. Each is a line of text.
public enum InputMessage {
  /// Largest position, at the right and bottom edge of the screen.
  public static let extent = 65535.0
  /// Something is still held. Without a word for a second, the host lets go of everything.
  public static let hold = "hold"
  /// Let go of everything.
  public static let release = "release"
  private static let buttons: [Int: Int] = [1: 0x110, 2: 0x112, 3: 0x111, 4: 0x113, 5: 0x114]

  /// Mouse button: 1 left, 2 middle, 3 right, 4 and 5 side. Nil for others.
  public static func button(_ button: Int, down: Bool) -> String? { buttons[button].map { "button \($0) \(down ? 1 : 0)" } }

  public static func key(_ code: Int, down: Bool) -> String { "press \(code) \(down ? 1 : 0)" }

  /// Scrolling in notches of a wheel.
  public static func scroll(right: Double, down: Double) -> String {
    func short(_ value: Double) -> Double { (max(-100, min(100, value)) * 1000).rounded() / 1000 + 0 }  // no "-0.0"
    return "scroll \(short(right)) \(short(down))"
  }

  /// Host position for a point in the view, with the origin at the top left. Points beside the picture move to its edge.
  public static func mouse(at point: CGPoint, picture: CGSize, in area: CGSize) -> String? {
    let shown = fit(picture: picture, in: area)
    guard shown.width > 0, shown.height > 0 else { return nil }
    func along(_ part: Double) -> Int { Int((max(0, min(1, part)) * extent).rounded()) }
    return "move \(along((point.x - shown.minX) / shown.width)) \(along((point.y - shown.minY) / shown.height))"
  }
}

/// macOS virtual key codes to the numbers that Linux has for keys. Both name physical keys, so the host's layout applies.
public enum KeyMap {
  public static func code(_ macCode: UInt16) -> Int? { table[macCode] }

  /// Modifier keys with the device flag that tells whether that side is down.
  public static let modifierFlags: [UInt16: UInt64] = [
    59: 0x1, 56: 0x2, 60: 0x4, 55: 0x8, 54: 0x10, 58: 0x20, 61: 0x40, 62: 0x2000,
  ]

  public static let capsLock: UInt16 = 57

  private static let table: [UInt16: Int] = [
    // A S D F H G Z X C V, B Q W E R Y T, O U I P L J K N M
    0: 30, 1: 31, 2: 32, 3: 33, 4: 35, 5: 34, 6: 44, 7: 45, 8: 46, 9: 47,
    11: 48, 12: 16, 13: 17, 14: 18, 15: 19, 16: 21, 17: 20,
    31: 24, 32: 22, 34: 23, 35: 25, 37: 38, 38: 36, 40: 37, 45: 49, 46: 50,
    // 1 2 3 4 6 5 9 7 8 0
    18: 2, 19: 3, 20: 4, 21: 5, 22: 7, 23: 6, 25: 10, 26: 8, 28: 9, 29: 11,
    // = - ] [ ' ; \ , / . ` and the extra ISO key
    24: 13, 27: 12, 30: 27, 33: 26, 39: 40, 41: 39, 42: 43, 43: 51, 44: 53, 47: 52, 50: 41, 10: 86,
    // Return Tab Space Delete Escape
    36: 28, 48: 15, 49: 57, 51: 14, 53: 1,
    // Command as Super, Shift, Caps Lock, Option as Alt, Control: left then right
    55: 125, 54: 126, 56: 42, 60: 54, 57: 58, 58: 56, 61: 100, 59: 29, 62: 97,
    // Help (Insert), Forward Delete, Home, End, Page Up, Page Down, arrows
    114: 110, 117: 111, 115: 102, 119: 107, 116: 104, 121: 109, 123: 105, 126: 103, 124: 106, 125: 108,
    // F1-F20
    122: 59, 120: 60, 99: 61, 118: 62, 96: 63, 97: 64, 98: 65, 100: 66, 101: 67, 109: 68,
    103: 87, 111: 88, 105: 183, 107: 184, 113: 185, 106: 186, 64: 187, 79: 188, 80: 189, 90: 190,
    // Keypad 0-9 . * + / - Enter Clear (Num Lock) =
    82: 82, 83: 79, 84: 80, 85: 81, 86: 75, 87: 76, 88: 77, 89: 71, 91: 72, 92: 73,
    65: 83, 67: 55, 69: 78, 75: 98, 78: 74, 76: 96, 71: 69, 81: 117,
  ]
}

/// Remembers what is held on the host, so nothing stays pressed when capture ends.
public struct InputState {
  private var keys: Set<UInt16> = []
  private var buttons: Set<Int> = []
  /// Points of a trackpad that count as one notch of a wheel, as in browsers.
  private static let notch = 100.0

  public init() {}

  /// Whether something is held on the host.
  public var holding: Bool { !keys.isEmpty || !buttons.isEmpty }

  /// Message for a key change; nil when it is a repeat, unmapped, or a release of a key the host never got.
  public mutating func key(_ macCode: UInt16, down: Bool) -> String? {
    guard let code = KeyMap.code(macCode) else { return nil }
    let changed = down ? keys.insert(macCode).inserted : keys.remove(macCode) != nil
    return changed ? InputMessage.key(code, down: down) : nil  // the host repeats held keys itself
  }

  /// Message for a mouse button: 1 left, 2 middle, 3 right, 4 and 5 side.
  public mutating func button(_ button: Int, down: Bool) -> String? {
    guard let message = InputMessage.button(button, down: down) else { return nil }
    let changed = down ? buttons.insert(button).inserted : buttons.remove(button) != nil
    return changed ? message : nil
  }

  /// Message for a scroll in points of a trackpad or notches of a wheel.
  public func scroll(right: Double, down: Double, fingers: Bool, speed: Double) -> String? {
    guard right != 0 || down != 0 else { return nil }
    let factor = fingers ? speed / Self.notch : 1
    return InputMessage.scroll(right: right * factor, down: down * factor)
  }

  /// Message that releases everything still held.
  public mutating func releaseAll() -> String? {
    defer { self = InputState() }
    return holding ? InputMessage.release : nil
  }
}

/// Largest centred area with the picture's shape. A picture that nearly fills the area keeps its size, as stretching it a
/// little would blur it.
public func fit(picture: CGSize, in area: CGSize) -> CGRect {
  guard picture.width > 0, picture.height > 0 else { return .zero }
  let spare = CGSize(width: area.width - picture.width, height: area.height - picture.height)
  if (0..<32).contains(spare.width), (0..<32).contains(spare.height) {
    return CGRect(x: (spare.width / 2).rounded(.down), y: (spare.height / 2).rounded(.down), width: picture.width, height: picture.height)
  }
  let scale = min(area.width / picture.width, area.height / picture.height)
  let size = CGSize(width: (picture.width * scale).rounded(), height: (picture.height * scale).rounded())
  return CGRect(x: ((area.width - size.width) / 2).rounded(), y: ((area.height - size.height) / 2).rounded(), width: size.width, height: size.height)
}
