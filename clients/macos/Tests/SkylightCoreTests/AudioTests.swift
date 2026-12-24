import XCTest

@testable import SkylightCore

final class AudioTests: XCTestCase {
  /// 0.4 s of a 1 kHz tone at half volume in 10 ms packets of 80 bytes, made with libopus in the host's low-delay mode.
  private static let tone = Data(
    base64Encoded: """
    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\
    E20DyAyzSE2VchGLKyNfAPcSbbbAkkbb8Q==
    """)!

  private func packets() -> [Data] { stride(from: 0, to: Self.tone.count, by: 80).map { Self.tone.subdata(in: $0..<$0 + 80) } }

  func testDecodesTheTone() throws {
    let decoder = try XCTUnwrap(OpusDecoder())
    let samples = packets().flatMap { decoder.decode($0) }
    XCTAssertGreaterThanOrEqual(samples.count, 39 * 960)
    let left = stride(from: 4800, to: samples.count - 960, by: 2).map { samples[$0] }
    let crossings = zip(left, left.dropFirst()).filter { $0 < 0 && $1 >= 0 }.count
    XCTAssertEqual(Double(crossings) / (Double(left.count) / 48000), 1000, accuracy: 20)
    XCTAssertEqual(left.max() ?? 0, 0.5, accuracy: 0.05)
  }

  func testSurvivesDamagedPackets() throws {
    let decoder = try XCTUnwrap(OpusDecoder())
    XCTAssertEqual(decoder.decode(Data()), [])
    _ = decoder.decode(Data([0xFF, 0xFF, 0xFF]))
    let after = packets().flatMap { decoder.decode($0) }
    XCTAssertEqual(after.suffix(4800).max() ?? 0, 0.5, accuracy: 0.05)
  }

  private func pull(_ queue: AudioBufferQueue, _ frames: Int) -> [Float] {
    var left = [Float](repeating: 9, count: frames)
    var right = left
    queue.pull(left: &left, right: &right, frames: frames)
    XCTAssertEqual(left, right)
    return left
  }

  private func ramp(_ range: Range<Int>) -> [Float] { range.flatMap { [Float($0), Float($0)] } }

  func testWaitsForTheTargetThenPlaysInOrder() {
    let queue = AudioBufferQueue(targetFrames: 480, limitFrames: 4800)
    queue.push(ramp(1..<241))
    XCTAssertEqual(pull(queue, 10), [Float](repeating: 0, count: 10))
    queue.push(ramp(241..<481))
    XCTAssertEqual(pull(queue, 480), (1..<481).map { Float($0) })
  }

  func testAGapRaisesTheDelayButSilenceFromTheHostDoesNot() {
    let queue = AudioBufferQueue(targetFrames: 240, limitFrames: 4800)
    queue.push(ramp(0..<240))
    _ = pull(queue, 300)
    queue.push(ramp(0..<240))
    XCTAssertEqual(queue.report(), .init(bufferedFrames: 240, targetFrames: 720, gaps: 1, skips: 0))
    for _ in 0..<2 { queue.push(ramp(0..<240)) }
    _ = pull(queue, 48000)
    queue.push(ramp(0..<240))
    XCTAssertEqual(queue.report().targetFrames, 720)
    XCTAssertEqual(queue.report().gaps, 0)
  }

  func testDropsOldSoundInsteadOfFallingBehind() {
    let queue = AudioBufferQueue(targetFrames: 480, limitFrames: 4800)
    for i in 0..<8 { queue.push(ramp(i * 240..<(i + 1) * 240)) }
    let report = queue.report()
    XCTAssertGreaterThan(report.skips, 0)
    XCTAssertLessThanOrEqual(report.bufferedFrames, 1440)
    XCTAssertEqual(pull(queue, report.bufferedFrames).last, 1919)
  }
}
