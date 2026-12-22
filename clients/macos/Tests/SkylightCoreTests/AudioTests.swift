import XCTest

@testable import SkylightCore

final class AudioTests: XCTestCase {
  /// 0.2 s of a 1 kHz tone at half volume in 5 ms packets of 40 bytes, made with libopus in the host's low-delay mode.
  private static let tone = Data(
    base64Encoded: """
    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
    """)!

  private func packets() -> [Data] { stride(from: 0, to: Self.tone.count, by: 40).map { Self.tone.subdata(in: $0..<$0 + 40) } }

  func testDecodesTheTone() throws {
    let decoder = try XCTUnwrap(OpusDecoder())
    let samples = packets().flatMap { decoder.decode($0) }
    XCTAssertGreaterThanOrEqual(samples.count, 38 * 480)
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
