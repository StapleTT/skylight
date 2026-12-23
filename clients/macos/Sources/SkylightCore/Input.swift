import CoreGraphics
import Foundation

/// Modifier bits of a key message.
public struct KeyModifiers: OptionSet, Equatable {
  public let rawValue: UInt8
  public init(rawValue: UInt8) { self.rawValue = rawValue }
  public static let shift = KeyModifiers(rawValue: 1)
  public static let control = KeyModifiers(rawValue: 2)
  public static let option = KeyModifiers(rawValue: 4)
  public static let command = KeyModifiers(rawValue: 8)  // Super on the host
}

/// Input for the host. The format is documented in src/browser/input.h.
public enum InputMessage: Equatable {
  case mouse(x: UInt16, y: UInt16, width: UInt16, height: UInt16)
  case button(UInt8, down: Bool)
  case key(UInt16, down: Bool, KeyModifiers)
  case scroll(vertical: Int16, horizontal: Int16)  // 1/120 notches of a wheel
  case fingerScroll(vertical: Int16, horizontal: Int16)  // tenths of a point

  public var data: Data {
    func bytes(_ values: UInt16...) -> [UInt8] { values.flatMap { [UInt8($0 & 0xFF), UInt8($0 >> 8)] } }
    switch self {
    case .mouse(let x, let y, let width, let height): return Data([1] + bytes(x, y, width, height))
    case .button(let button, let down): return Data([3, button, down ? 1 : 0])
    case .key(let code, let down, let modifiers): return Data([4] + bytes(code) + [down ? 1 : 0, modifiers.rawValue])
    case .scroll(let vertical, let horizontal):
      return Data([5] + bytes(UInt16(bitPattern: vertical), UInt16(bitPattern: horizontal)))
    case .fingerScroll(let vertical, let horizontal):
      return Data([10] + bytes(UInt16(bitPattern: vertical), UInt16(bitPattern: horizontal)))
    }
  }
}

/// macOS virtual key codes to the Windows ones the host expects. Both name physical keys, so the host's layout applies.
public enum KeyMap {
  public static func windowsCode(_ macCode: UInt16) -> UInt16? { table[macCode] }

  /// Modifier keys with the device flag that tells whether that side is down.
  public static let modifierFlags: [UInt16: UInt64] = [
    59: 0x1, 56: 0x2, 60: 0x4, 55: 0x8, 54: 0x10, 58: 0x20, 61: 0x40, 62: 0x2000,
  ]

  public static let capsLock: UInt16 = 57

  private static let table: [UInt16: UInt16] = [
    // A S D F H G Z X C V, B Q W E R Y T, O U I P L J K N M
    0: 0x41, 1: 0x53, 2: 0x44, 3: 0x46, 4: 0x48, 5: 0x47, 6: 0x5A, 7: 0x58, 8: 0x43, 9: 0x56,
    11: 0x42, 12: 0x51, 13: 0x57, 14: 0x45, 15: 0x52, 16: 0x59, 17: 0x54,
    31: 0x4F, 32: 0x55, 34: 0x49, 35: 0x50, 37: 0x4C, 38: 0x4A, 40: 0x4B, 45: 0x4E, 46: 0x4D,
    // 1 2 3 4 6 5 9 7 8 0
    18: 0x31, 19: 0x32, 20: 0x33, 21: 0x34, 22: 0x36, 23: 0x35, 25: 0x39, 26: 0x37, 28: 0x38, 29: 0x30,
    // = - ] [ ' ; \ , / . ` and the extra ISO key
    24: 0xBB, 27: 0xBD, 30: 0xDD, 33: 0xDB, 39: 0xDE, 41: 0xBA, 42: 0xDC, 43: 0xBC, 44: 0xBF, 47: 0xBE, 50: 0xC0, 10: 0xE2,
    // Return Tab Space Delete Escape
    36: 0x0D, 48: 0x09, 49: 0x20, 51: 0x08, 53: 0x1B,
    // Command, Shift, Caps Lock, Option, Control: left then right
    55: 0x5B, 54: 0x5C, 56: 0xA0, 60: 0xA1, 57: 0x14, 58: 0xA4, 61: 0xA5, 59: 0xA2, 62: 0xA3,
    // Help (Insert), Forward Delete, Home, End, Page Up, Page Down, arrows
    114: 0x2D, 117: 0x2E, 115: 0x24, 119: 0x23, 116: 0x21, 121: 0x22, 123: 0x25, 126: 0x26, 124: 0x27, 125: 0x28,
    // F1-F20
    122: 0x70, 120: 0x71, 99: 0x72, 118: 0x73, 96: 0x74, 97: 0x75, 98: 0x76, 100: 0x77, 101: 0x78, 109: 0x79,
    103: 0x7A, 111: 0x7B, 105: 0x7C, 107: 0x7D, 113: 0x7E, 106: 0x7F, 64: 0x80, 79: 0x81, 80: 0x82, 90: 0x83,
    // Keypad 0-9 . * + / - Enter
    82: 0x60, 83: 0x61, 84: 0x62, 85: 0x63, 86: 0x64, 87: 0x65, 88: 0x66, 89: 0x67, 91: 0x68, 92: 0x69,
    65: 0x6E, 67: 0x6A, 69: 0x6B, 75: 0x6F, 78: 0x6D, 76: 0x0D,
  ]
}

/// Remembers what is held on the host, so nothing stays pressed when capture ends.
public struct InputState {
  private var keys: Set<UInt16> = []
  private var buttons: Set<UInt8> = []
  private var scrollRest = CGSize.zero

  public init() {}

  /// Message for a key change; nil when it is a repeat, unmapped, or a release of a key the host never got.
  public mutating func key(_ macCode: UInt16, down: Bool, _ modifiers: KeyModifiers) -> InputMessage? {
    guard let code = KeyMap.windowsCode(macCode) else { return nil }
    let changed = down ? keys.insert(code).inserted : keys.remove(code) != nil
    return changed ? .key(code, down: down, modifiers) : nil  // the host repeats held keys itself
  }

  /// Message for a mouse button: 1 left, 2 middle, 3 right, 4 and 5 side.
  public mutating func button(_ button: UInt8, down: Bool) -> InputMessage? {
    guard (1...5).contains(button) else { return nil }
    let changed = down ? buttons.insert(button).inserted : buttons.remove(button) != nil
    return changed ? .button(button, down: down) : nil
  }

  /// Message for a scroll in points of a trackpad or notches of a wheel, keeping fractions so slow scrolling is not lost.
  public mutating func scroll(vertical: Double, horizontal: Double, fingers: Bool) -> InputMessage? {
    let unit = fingers ? 10.0 : 120.0
    let (vertical, horizontal) = (vertical * unit, horizontal * unit)
    func whole(_ value: Double) -> Int16 { Int16(max(-32767, min(32767, value.rounded(.towardZero)))) }
    let v = whole(vertical + scrollRest.height)
    let h = whole(horizontal + scrollRest.width)
    scrollRest.height = (vertical + scrollRest.height).truncatingRemainder(dividingBy: 1)
    scrollRest.width = (horizontal + scrollRest.width).truncatingRemainder(dividingBy: 1)
    if v == 0 && h == 0 { return nil }
    return fingers ? .fingerScroll(vertical: v, horizontal: h) : .scroll(vertical: v, horizontal: h)
  }

  /// Messages that release everything still held.
  public mutating func releaseAll() -> [InputMessage] {
    defer { self = InputState() }
    return keys.sorted().map { .key($0, down: false, []) } + buttons.sorted().map { .button($0, down: false) }
  }
}

/// Largest centred area with the picture's shape.
public func fit(picture: CGSize, in area: CGSize) -> CGRect {
  guard picture.width > 0, picture.height > 0 else { return .zero }
  let scale = min(area.width / picture.width, area.height / picture.height)
  let size = CGSize(width: (picture.width * scale).rounded(), height: (picture.height * scale).rounded())
  return CGRect(x: ((area.width - size.width) / 2).rounded(), y: ((area.height - size.height) / 2).rounded(), width: size.width, height: size.height)
}

/// Host position for a point in the view, with the origin at the top left. Points beside the picture move to its edge.
public func mouseMessage(at point: CGPoint, picture: CGSize, in area: CGSize) -> InputMessage? {
  let shown = fit(picture: picture, in: area)
  guard shown.width > 0, shown.height > 0, picture.width <= 65535, picture.height <= 65535 else { return nil }
  let x = max(0, min(picture.width - 1, (point.x - shown.minX) / shown.width * picture.width))
  let y = max(0, min(picture.height - 1, (point.y - shown.minY) / shown.height * picture.height))
  return .mouse(x: UInt16(x), y: UInt16(y), width: UInt16(picture.width), height: UInt16(picture.height))
}
