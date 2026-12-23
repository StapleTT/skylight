import AudioToolbox
import Foundation
import os

/// Decodes the host's audio: 48 kHz stereo Opus. Use it from one queue.
public final class OpusDecoder {
  public static let sampleRate = 48000.0
  /// Frames in one packet of 5 ms.
  public static let packetFrames = 240

  private var converter: AudioConverterRef?

  /// Input of the conversion in progress.
  private struct Source {
    var data: UnsafeMutableRawPointer?
    var size: UInt32
    var packet = AudioStreamPacketDescription()
    var done = false
  }

  public init?() {
    var opus = AudioStreamBasicDescription(
      mSampleRate: Self.sampleRate, mFormatID: kAudioFormatOpus, mFormatFlags: 0, mBytesPerPacket: 0, mFramesPerPacket: UInt32(Self.packetFrames),
      mBytesPerFrame: 0, mChannelsPerFrame: 2, mBitsPerChannel: 0, mReserved: 0)
    var pcm = AudioStreamBasicDescription(
      mSampleRate: Self.sampleRate, mFormatID: kAudioFormatLinearPCM, mFormatFlags: kAudioFormatFlagsNativeFloatPacked, mBytesPerPacket: 8,
      mFramesPerPacket: 1, mBytesPerFrame: 8, mChannelsPerFrame: 2, mBitsPerChannel: 32, mReserved: 0)
    guard AudioConverterNew(&opus, &pcm, &converter) == noErr else { return nil }
  }

  deinit { if let converter { AudioConverterDispose(converter) } }

  /// Decode one packet to interleaved samples; empty when it is damaged.
  public func decode(_ packet: Data) -> [Float] {
    guard let converter, !packet.isEmpty else { return [] }
    var samples = [Float](repeating: 0, count: Self.packetFrames * 2)
    var frames = UInt32(Self.packetFrames)
    var bytes = [UInt8](packet)
    let status = bytes.withUnsafeMutableBytes { input in
      samples.withUnsafeMutableBytes { output in
        var source = Source(data: input.baseAddress, size: UInt32(input.count))
        var list = AudioBufferList(
          mNumberBuffers: 1, mBuffers: AudioBuffer(mNumberChannels: 2, mDataByteSize: UInt32(output.count), mData: output.baseAddress))
        return AudioConverterFillComplexBuffer(converter, Self.supply, &source, &frames, &list, nil)
      }
    }
    // The converter stops with `outOfInput` after the only packet, which is the normal end.
    guard status == noErr || status == Self.outOfInput else {
      AudioConverterReset(converter)
      return []
    }
    return Array(samples.prefix(Int(frames) * 2))
  }

  private static let outOfInput: OSStatus = 1

  private static let supply: AudioConverterComplexInputDataProc = { _, count, list, descriptions, context in
    let source = context!.assumingMemoryBound(to: Source.self)
    guard !source.pointee.done else {
      count.pointee = 0
      return outOfInput
    }
    source.pointee.done = true
    source.pointee.packet = AudioStreamPacketDescription(mStartOffset: 0, mVariableFramesInPacket: 0, mDataByteSize: source.pointee.size)
    list.pointee.mNumberBuffers = 1
    list.pointee.mBuffers = AudioBuffer(mNumberChannels: 2, mDataByteSize: source.pointee.size, mData: source.pointee.data)
    descriptions?.pointee = UnsafeMutableRawPointer(source).advanced(by: MemoryLayout<Source>.offset(of: \Source.packet)!)
      .assumingMemoryBound(to: AudioStreamPacketDescription.self)
    count.pointee = 1
    return noErr
  }
}

/// Smooths out network delays between the decoder and the sound card. Safe to use from two threads.
public final class AudioBufferQueue {
  /// What happened since the last look, for the log.
  public struct Report: Equatable {
    public var bufferedFrames = 0
    public var targetFrames = 0
    public var gaps = 0
    public var skips = 0
  }

  private struct State {
    var samples: [Float]
    var start = 0  // index of the oldest sample
    var count = 0
    var target: Int  // samples to collect before playing
    var playing = false
    var ranDry = false
    var silence = 0  // samples of silence played since running dry
    var gaps = 0
    var skips = 0
  }

  private let state: OSAllocatedUnfairLock<State>
  private let step: Int
  private let limit: Int

  /// - Parameters:
  ///   - targetFrames: Delay to start with. It grows after each gap, because the network needs more.
  ///   - limitFrames: Largest delay.
  public init(targetFrames: Int = 1920, limitFrames: Int = 7200) {
    step = OpusDecoder.packetFrames * 2 * 2
    limit = limitFrames * 2
    state = OSAllocatedUnfairLock(initialState: State(samples: [Float](repeating: 0, count: limitFrames * 2 * 2), target: targetFrames * 2))
  }

  /// Add decoded interleaved stereo samples.
  public func push(_ samples: [Float]) {
    state.withLock { s in
      guard samples.count <= s.samples.count else { return }
      if s.ranDry {
        // A short silence was a late packet. After a long one the host simply had nothing to play.
        if s.silence < 19200 {
          s.target = min(limit, s.target + step)
          s.gaps += 1
        }
        s.ranDry = false
      }
      // Also catches up when the host's clock runs a little faster than the sound card's.
      // ponytail: skipping can click, every few minutes at worst; resample if anyone hears it.
      if s.count + samples.count > min(s.samples.count, s.target * 2 + step) {
        let drop = max(0, s.count + samples.count - s.target)
        let dropped = min(drop, s.count)
        s.start = (s.start + dropped) % s.samples.count
        s.count -= dropped
        s.skips += 1
      }
      for sample in samples {
        s.samples[(s.start + s.count) % s.samples.count] = sample
        s.count += 1
      }
      if s.count >= s.target { s.playing = true }
    }
  }

  /// Fill the sound card's two channels, with silence where there is nothing to play. Does not allocate.
  public func pull(left: UnsafeMutablePointer<Float>, right: UnsafeMutablePointer<Float>, frames: Int) {
    state.withLockUnchecked { s in
      for i in 0..<frames {
        if s.playing, s.count >= 2 {
          left[i] = s.samples[s.start]
          right[i] = s.samples[s.start + 1]
          s.start = (s.start + 2) % s.samples.count
          s.count -= 2
        } else {
          if s.playing {
            s.playing = false
            s.ranDry = true
            s.silence = 0
          }
          left[i] = 0
          right[i] = 0
          s.silence += 2
        }
      }
    }
  }

  public func report() -> Report {
    state.withLock { s in
      defer { (s.gaps, s.skips) = (0, 0) }
      return Report(bufferedFrames: s.count / 2, targetFrames: s.target / 2, gaps: s.gaps, skips: s.skips)
    }
  }
}
