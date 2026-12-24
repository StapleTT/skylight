import AVFoundation
import SkylightCore

/// Plays the host's sound on the Mac's current output.
final class AudioPlayer {
  let queue = AudioBufferQueue()
  private let decoder = OpusDecoder()  // connection queue only
  private let engine = AVAudioEngine()
  private let source: AVAudioSourceNode
  private let format = AVAudioFormat(standardFormatWithSampleRate: OpusDecoder.sampleRate, channels: 2)!
  private var observer: NSObjectProtocol?

  init() {
    source = AVAudioSourceNode(format: format) { [queue] _, _, frames, list in
      let channels = UnsafeMutableAudioBufferListPointer(list)
      guard channels.count == 2, let left = channels[0].mData, let right = channels[1].mData else { return noErr }
      queue.pull(left: left.assumingMemoryBound(to: Float.self), right: right.assumingMemoryBound(to: Float.self), frames: Int(frames))
      return noErr
    }
    engine.attach(source)
  }

  /// Start playing, and follow the output when headphones come and go. Use it from the main thread.
  func start() {
    observer = NotificationCenter.default.addObserver(forName: .AVAudioEngineConfigurationChange, object: engine, queue: .main) { [weak self] _ in
      self?.run()
    }
    run()
  }

  func stop() {
    if let observer { NotificationCenter.default.removeObserver(observer) }
    observer = nil
    engine.stop()
  }

  /// Decode one packet. Use it from the connection queue.
  func play(_ packet: Data) {
    if let samples = decoder?.decode(packet), !samples.isEmpty { queue.push(samples) }
  }

  private func run() {
    engine.stop()
    engine.connect(source, to: engine.mainMixerNode, format: format)
    do { try engine.start() } catch { StreamController.log.error("no sound: \(error.localizedDescription, privacy: .public)") }
  }
}
