import CoreMedia
import SkylightCore
import VideoToolbox

/// Hardware H.264 decoder. Use it from one queue.
final class VideoDecoder {
  private var format: CMVideoFormatDescription?
  private var session: VTDecompressionSession?
  private var parameterSets: [Data] = []

  deinit { invalidate() }

  /// Decode one Annex B frame and wait for the picture.
  ///
  /// - Returns: The picture, or nil when a keyframe is needed.
  func decode(_ frame: Data) -> CVPixelBuffer? {
    frame.withUnsafeBytes { bytes in
      var sets: [Data] = []
      var slices: [Range<Int>] = []
      for unit in AnnexB.nalUnits(bytes) {
        switch bytes[unit.lowerBound] & 0x1F {
        case 7, 8: sets.append(Data(bytes[unit]))
        case 1...5: slices.append(unit)
        default: break
        }
      }
      if !sets.isEmpty, sets != parameterSets || session == nil { configure(sets) }
      guard let session, let format, !slices.isEmpty, let sample = sampleBuffer(bytes, slices, format) else { return nil }

      var picture: CVPixelBuffer?
      // Without the asynchronous flag the handler runs before this returns.
      let status = VTDecompressionSessionDecodeFrame(session, sampleBuffer: sample, flags: [], infoFlagsOut: nil) { status, _, image, _, _ in
        if status == noErr { picture = image }
      }
      if status != noErr || picture == nil { invalidate() }
      return picture
    }
  }

  private func invalidate() {
    if let session { VTDecompressionSessionInvalidate(session) }
    session = nil
  }

  private func configure(_ sets: [Data]) {
    invalidate()
    parameterSets = sets
    let arrays = sets.map { [UInt8]($0) }
    var pointers: [UnsafePointer<UInt8>] = []
    let buffers = arrays.map { array in
      let copy = UnsafeMutablePointer<UInt8>.allocate(capacity: array.count)
      copy.initialize(from: array, count: array.count)
      pointers.append(UnsafePointer(copy))
      return copy
    }
    defer { buffers.forEach { $0.deallocate() } }
    guard
      CMVideoFormatDescriptionCreateFromH264ParameterSets(
        allocator: nil, parameterSetCount: arrays.count, parameterSetPointers: pointers,
        parameterSetSizes: arrays.map(\.count), nalUnitHeaderLength: 4, formatDescriptionOut: &format) == noErr, let format
    else { return }

    let pixels: [CFString: Any] = [
      kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
      kCVPixelBufferMetalCompatibilityKey: true,
    ]
    let hardware = [kVTVideoDecoderSpecification_RequireHardwareAcceleratedVideoDecoder: true] as CFDictionary
    guard
      VTDecompressionSessionCreate(
        allocator: nil, formatDescription: format, decoderSpecification: hardware,
        imageBufferAttributes: pixels as CFDictionary, outputCallback: nil, decompressionSessionOut: &session) == noErr, let session
    else { return }
    VTSessionSetProperty(session, key: kVTDecompressionPropertyKey_RealTime, value: kCFBooleanTrue)
  }

  /// Copy the slices with the length prefixes VideoToolbox wants in place of start codes.
  private func sampleBuffer(_ bytes: UnsafeRawBufferPointer, _ slices: [Range<Int>], _ format: CMVideoFormatDescription) -> CMSampleBuffer? {
    let size = slices.reduce(0) { $0 + 4 + $1.count }
    var block: CMBlockBuffer?
    guard
      CMBlockBufferCreateWithMemoryBlock(
        allocator: nil, memoryBlock: nil, blockLength: size, blockAllocator: nil, customBlockSource: nil,
        offsetToData: 0, dataLength: size, flags: kCMBlockBufferAssureMemoryNowFlag, blockBufferOut: &block) == noErr, let block
    else { return nil }
    var offset = 0
    for slice in slices {
      var length = UInt32(slice.count).bigEndian
      CMBlockBufferReplaceDataBytes(with: &length, blockBuffer: block, offsetIntoDestination: offset, dataLength: 4)
      CMBlockBufferReplaceDataBytes(with: bytes.baseAddress! + slice.lowerBound, blockBuffer: block, offsetIntoDestination: offset + 4, dataLength: slice.count)
      offset += 4 + slice.count
    }
    var sample: CMSampleBuffer?
    var sampleSize = size
    CMSampleBufferCreateReady(
      allocator: nil, dataBuffer: block, formatDescription: format, sampleCount: 1, sampleTimingEntryCount: 0,
      sampleTimingArray: nil, sampleSizeEntryCount: 1, sampleSizeArray: &sampleSize, sampleBufferOut: &sample)
    return sample
  }
}
