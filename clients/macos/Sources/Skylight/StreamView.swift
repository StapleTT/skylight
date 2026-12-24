import AppKit
import Metal
import QuartzCore
import SkylightCore

/// Draws the newest decoded picture at the next refresh of the screen.
final class StreamView: NSView {
  /// A decoded picture with a callback for when it reached the screen.
  struct Picture {
    let pixels: CVPixelBuffer
    /// When the host showed it, or not a number for one that only sharpens the picture before it.
    let captured: Double
    let presented: (CFTimeInterval) -> Void
  }

  private static let shader = """
    #include <metal_stdlib>
    using namespace metal;
    struct Vertex { float4 position [[position]]; float2 uv; };
    vertex Vertex corner(uint id [[vertex_id]]) {
      float2 uv = float2(id & 1, id >> 1);
      return { float4(uv.x * 2 - 1, 1 - uv.y * 2, 0, 1), uv };
    }
    // Rec. 709 limited range, which the host encodes.
    fragment float4 picture(Vertex in [[stage_in]], texture2d<float> luma [[texture(0)]], texture2d<float> chroma [[texture(1)]]) {
      constexpr sampler smooth(filter::linear, address::clamp_to_edge);
      float y = (luma.sample(smooth, in.uv).r * 255 - 16) / 219;
      float2 c = (chroma.sample(smooth, in.uv).rg * 255 - 128) / 224;
      return float4(y + 1.5748 * c.y, y - 0.1873 * c.x - 0.4681 * c.y, y + 1.8556 * c.x, 1);
    }
    """

  var input: InputCapture?
  var onMouse: (String) -> Void = { _ in }
  /// Cursor over the picture, which follows the one on the host.
  var cursor = NSCursor.arrow {
    didSet { if cursor != oldValue { window?.invalidateCursorRects(for: self) } }
  }

  /// Size of the newest picture in pixels.
  var picture: CGSize { lock.withLock { pictureSize } }

  private let metalLayer = CAMetalLayer()
  private let renderQueue = DispatchQueue(label: "skylight.render", qos: .userInteractive)
  private let commands: MTLCommandQueue
  private let pipeline: MTLRenderPipelineState
  private var textures: CVMetalTextureCache?
  private let lock = NSLock()
  private var pictures = PictureQueue<Picture>()  // guarded by `lock`
  private var drawing = false  // guarded by `lock`
  private var drawableSize = CGSize.zero  // guarded by `lock`
  private var pictureSize = CGSize.zero  // of the newest picture; guarded by `lock`
  private var clock = SwapClock()  // guarded by `lock`
  private var refreshes: CADisplayLink?
  /// Time set aside for drawing a picture before its swap. An M2 Air takes up to 4 ms with its GPU clocked down.
  private static let drawTime = 0.0045

  init?(frame: NSRect, device: MTLDevice? = MTLCreateSystemDefaultDevice()) {
    guard let device, let commands = device.makeCommandQueue(),
      let library = try? device.makeLibrary(source: Self.shader, options: nil)
    else { return nil }
    let descriptor = MTLRenderPipelineDescriptor()
    descriptor.vertexFunction = library.makeFunction(name: "corner")
    descriptor.fragmentFunction = library.makeFunction(name: "picture")
    descriptor.colorAttachments[0].pixelFormat = .bgra8Unorm
    guard let pipeline = try? device.makeRenderPipelineState(descriptor: descriptor) else { return nil }
    self.commands = commands
    self.pipeline = pipeline
    super.init(frame: frame)
    CVMetalTextureCacheCreate(nil, nil, device, nil, &textures)
    metalLayer.device = device
    metalLayer.pixelFormat = .bgra8Unorm
    metalLayer.colorspace = CGColorSpace(name: CGColorSpace.sRGB)
    // One buffer is on screen and one waits for it. Without a third, a picture that arrives meanwhile blocks for a refresh.
    metalLayer.maximumDrawableCount = 3
    metalLayer.backgroundColor = .black
    // `SwapClock` times the swaps instead: synced, they took 28 to 57 ms to reach an M2 Air's screen.
    metalLayer.displaySyncEnabled = false
    layer = metalLayer
    wantsLayer = true
  }

  @available(*, unavailable)
  required init?(coder: NSCoder) { fatalError("not used") }

  override func layout() {
    super.layout()
    resize()
  }

  override func viewDidChangeBackingProperties() {
    super.viewDidChangeBackingProperties()
    resize()
  }

  private func resize() {
    metalLayer.contentsScale = window?.backingScaleFactor ?? 2
    lock.withLock { drawableSize = convertToBacking(bounds).size }
  }

  // MARK: Drawing

  override func viewDidMoveToWindow() {
    super.viewDidMoveToWindow()
    refreshes?.invalidate()  // it keeps the view alive
    refreshes = window == nil ? nil : displayLink(target: self, selector: #selector(refreshed))
    refreshes?.add(to: .main, forMode: .common)
  }

  @objc private func refreshed(_ link: CADisplayLink) {
    lock.withLock { clock.refreshed(at: link.timestamp, period: link.targetTimestamp - link.timestamp) }
  }

  /// Show a picture at the next refresh.
  func show(_ picture: Picture) {
    let idle = lock.withLock {
      pictures.add(picture, at: CACurrentMediaTime(), presented: picture.captured, period: clock.period)
      pictureSize = CGSize(width: CVPixelBufferGetWidth(picture.pixels), height: CVPixelBufferGetHeight(picture.pixels))
      defer { drawing = true }
      return !drawing
    }
    if idle { renderQueue.async { self.drawAll() } }
  }

  private func drawAll() {
    draw()
    let more = lock.withLock {
      drawing = !pictures.isEmpty
      return drawing
    }
    if more { renderQueue.async { self.drawAll() } }
  }

  private static func sleep(until time: Double) {
    // CACurrentMediaTime counts the same clock in seconds.
    let ticks = time * 1e9 * Double(timebase.denom) / Double(timebase.numer)
    if ticks > 0 { mach_wait_until(UInt64(ticks)) }
  }

  private static let timebase = {
    var info = mach_timebase_info_data_t()
    mach_timebase_info(&info)
    return info
  }()

  private func draw() {
    let (size, swap) = lock.withLock { (drawableSize, clock.swap(notBefore: CACurrentMediaTime() + Self.drawTime)) }
    guard size.width > 0, size.height > 0 else { return lock.withLock { pictures.removeAll() } }
    if metalLayer.drawableSize != size { metalLayer.drawableSize = size }
    // Choose the picture as late as possible, so new ones still make this refresh.
    Self.sleep(until: swap - Self.drawTime)
    let drawable = metalLayer.nextDrawable()
    let next = lock.withLock { pictures.take(at: CACurrentMediaTime()) }
    guard let drawable, let next, let textures, let buffer = commands.makeCommandBuffer(), let swapBuffer = commands.makeCommandBuffer(),
      let luma = texture(next.pixels, 0, .r8Unorm, textures), let chroma = texture(next.pixels, 1, .rg8Unorm, textures)
    else { return }

    let pass = MTLRenderPassDescriptor()
    pass.colorAttachments[0].texture = drawable.texture
    pass.colorAttachments[0].loadAction = .clear
    pass.colorAttachments[0].storeAction = .store
    guard let encoder = buffer.makeRenderCommandEncoder(descriptor: pass) else { return }
    encoder.setRenderPipelineState(pipeline)
    let area = fit(picture: CGSize(width: CVPixelBufferGetWidth(next.pixels), height: CVPixelBufferGetHeight(next.pixels)), in: size)
    encoder.setViewport(MTLViewport(originX: area.minX, originY: area.minY, width: area.width, height: area.height, znear: 0, zfar: 1))
    encoder.setFragmentTexture(CVMetalTextureGetTexture(luma), index: 0)
    encoder.setFragmentTexture(CVMetalTextureGetTexture(chroma), index: 1)
    encoder.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: 4)
    encoder.endEncoding()
    drawable.addPresentedHandler { [weak self] shown in
      if shown.presentedTime > 0, let self {
        self.lock.withLock { self.clock.swapped(at: shown.presentedTime) }
      }
      next.presented(shown.presentedTime)
    }
    buffer.commit()
    // The GPU reads the picture until here. With the drawing done, the swap itself takes a steady time.
    withExtendedLifetime((luma, chroma, next.pixels)) { buffer.waitUntilCompleted() }
    Self.sleep(until: swap)
    swapBuffer.present(drawable)
    swapBuffer.commit()
  }

  /// How far a time was from the nearest refresh.
  func refreshOffset(of time: Double) -> Double { lock.withLock { clock.offset(of: time) } }

  private func texture(_ pixels: CVPixelBuffer, _ plane: Int, _ format: MTLPixelFormat, _ cache: CVMetalTextureCache) -> CVMetalTexture? {
    var out: CVMetalTexture?
    CVMetalTextureCacheCreateTextureFromImage(
      nil, cache, pixels, nil, format, CVPixelBufferGetWidthOfPlane(pixels, plane), CVPixelBufferGetHeightOfPlane(pixels, plane), plane, &out)
    return out
  }

  // MARK: Texts

  private var hint: NSTextField?
  private var statistics: NSTextField?

  /// Show a line at the top of the picture, for some seconds or until the next one.
  func showHint(_ text: String, for seconds: Double?) {
    hint?.removeFromSuperview()
    let label = makeLabel(text, font: .systemFont(ofSize: 13, weight: .medium))
    NSLayoutConstraint.activate([label.centerXAnchor.constraint(equalTo: centerXAnchor), label.topAnchor.constraint(equalTo: topAnchor, constant: 48)])
    hint = label
    if let seconds { DispatchQueue.main.asyncAfter(deadline: .now() + seconds) { label.removeFromSuperview() } }
  }

  /// Show measurements in the corner, or nothing.
  func showStatistics(_ text: String?) {
    guard let text else {
      statistics?.removeFromSuperview()
      statistics = nil
      return
    }
    if let statistics { return statistics.stringValue = text }
    let label = makeLabel(text, font: .monospacedDigitSystemFont(ofSize: 11, weight: .regular))
    NSLayoutConstraint.activate([label.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 12), label.topAnchor.constraint(equalTo: topAnchor, constant: 12)])
    statistics = label
  }

  private func makeLabel(_ text: String, font: NSFont) -> NSTextField {
    let label = NSTextField(labelWithString: text)
    label.font = font
    label.textColor = .white
    label.wantsLayer = true
    label.layer?.backgroundColor = NSColor.black.withAlphaComponent(0.75).cgColor
    label.layer?.cornerRadius = 6
    label.translatesAutoresizingMaskIntoConstraints = false
    addSubview(label)
    return label
  }

  // MARK: Mouse

  override var acceptsFirstResponder: Bool { true }

  override func updateTrackingAreas() {
    super.updateTrackingAreas()
    trackingAreas.forEach(removeTrackingArea)
    addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseMoved, .activeInKeyWindow, .inVisibleRect], owner: self))
  }

  override func resetCursorRects() { addCursorRect(bounds, cursor: cursor) }

  private func move(_ event: NSEvent) {
    let point = convert(event.locationInWindow, from: nil)
    let scale = metalLayer.contentsScale
    let fromTop = CGPoint(x: point.x * scale, y: (bounds.height - point.y) * scale)
    let (picture, area) = lock.withLock { (pictureSize, drawableSize) }
    if let message = InputMessage.mouse(at: fromTop, picture: picture, in: area) { onMouse(message) }
  }

  private func press(_ button: Int, _ down: Bool, _ event: NSEvent) {
    move(event)  // the click must land where the pointer is
    input?.button(button, down: down)
  }

  /// Middle and side buttons.
  private func other(_ event: NSEvent) -> Int { [2: 2, 3: 4, 4: 5][event.buttonNumber] ?? 0 }

  override func mouseMoved(with event: NSEvent) { move(event) }
  override func mouseDragged(with event: NSEvent) { move(event) }
  override func rightMouseDragged(with event: NSEvent) { move(event) }
  override func otherMouseDragged(with event: NSEvent) { move(event) }
  override func mouseDown(with event: NSEvent) { press(1, true, event) }
  override func mouseUp(with event: NSEvent) { press(1, false, event) }
  override func rightMouseDown(with event: NSEvent) { press(3, true, event) }
  override func rightMouseUp(with event: NSEvent) { press(3, false, event) }
  override func otherMouseDown(with event: NSEvent) { press(other(event), true, event) }
  override func otherMouseUp(with event: NSEvent) { press(other(event), false, event) }
  override func scrollWheel(with event: NSEvent) { input?.scroll(event) }
}
