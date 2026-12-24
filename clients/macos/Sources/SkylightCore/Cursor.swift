import AppKit

/// Shows nothing, like a video player on the host that hides its cursor.
private let hidden = NSCursor(image: NSImage(size: NSSize(width: 16, height: 16)), hotSpot: .zero)

/// The Mac's own cursor for a state the host reports. States are named as in CSS.
public func cursor(for state: String) -> NSCursor {
  switch state {
  case "none": return hidden
  case "pointer": return .pointingHand
  case "text": return .iBeam
  case "vertical-text": return .iBeamCursorForVerticalLayout
  case "crosshair", "cell": return .crosshair
  case "grab", "all-scroll": return .openHand
  case "grabbing", "move": return .closedHand
  case "not-allowed", "no-drop": return .operationNotAllowed
  case "copy": return .dragCopy
  case "alias": return .dragLink
  case "context-menu": return .contextualMenu
  case "zoom-in": return .zoomIn
  case "zoom-out": return .zoomOut
  case "col-resize": return .columnResize
  case "row-resize": return .rowResize
  case "ew-resize", "e-resize": return .frameResize(position: .right, directions: .all)
  case "w-resize": return .frameResize(position: .left, directions: .all)
  case "ns-resize", "n-resize": return .frameResize(position: .top, directions: .all)
  case "s-resize": return .frameResize(position: .bottom, directions: .all)
  case "nesw-resize", "ne-resize": return .frameResize(position: .topRight, directions: .all)
  case "sw-resize": return .frameResize(position: .bottomLeft, directions: .all)
  case "nwse-resize", "nw-resize": return .frameResize(position: .topLeft, directions: .all)
  case "se-resize": return .frameResize(position: .bottomRight, directions: .all)
  default: return .arrow  // also for wait, progress and help: macOS has no public cursor for them
  }
}
