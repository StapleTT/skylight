import XCTest

@testable import SkylightCore

final class PictureQueueTests: XCTestCase {
  /// Runs a 60 Hz screen and counts refreshes that did not show the picture after the last one.
  private func run(_ queue: inout PictureQueue<Int>, from start: Int, seconds: Int, arrivingBeforeDue spare: (Int) -> Double) -> (uneven: Int, age: Double) {
    var uneven = 0
    var last: Int?
    var next = start
    var age = 0.0
    for refresh in start..<(start + seconds * 60) {
      let now = Double(refresh) / 60
      while Double(next) / 60 - spare(next) <= now {
        queue.add(next, at: Double(next) / 60 - spare(next), presented: Double(next) / 60, period: 1.0 / 60)
        next += 1
      }
      let shown = queue.take(at: now)
      if let last, shown != last + 1 { uneven += 1 }
      if let shown {
        last = shown
        age = now - (Double(shown) / 60 - spare(shown))
      }
    }
    return (uneven, age)
  }

  func testShowsTheNewestWhenPicturesComeInTime() {
    var queue = PictureQueue<Int>()
    let result = run(&queue, from: 0, seconds: 5) { _ in 0.008 }
    XCTAssertEqual(result.uneven, 0)
    XCTAssertEqual(result.age, 0.008, accuracy: 1e-6)
  }

  func testKeepsOneInReserveWhileJitterMatters() {
    var queue = PictureQueue<Int>()
    let late = run(&queue, from: 0, seconds: 10) { $0 * 7 % 5 < 2 ? -0.001 : 0.001 }
    XCTAssertLessThanOrEqual(late.uneven, 2)
    // Clear of the deadline again, the reserve goes and the delay with it.
    let clear = run(&queue, from: 601, seconds: 5) { _ in 0.006 }
    XCTAssertLessThanOrEqual(clear.uneven, 2)
    XCTAssertEqual(clear.age, 0.006, accuracy: 1e-6)
  }

  func testPicturesTooCloseTogetherTakeNoTurnOfTheirOwn() {
    var queue = PictureQueue<Int>()
    queue.add(1, at: 0, presented: 1, period: 1)
    queue.add(2, at: 0, presented: 1.5, period: 1)  // from a faster screen
    queue.add(3, at: 0, presented: 2.5, period: 1)
    queue.add(4, at: 0, presented: .nan, period: 1)  // sharper than 3
    XCTAssertEqual(queue.take(at: 0), 2)
    XCTAssertEqual(queue.take(at: 0), 4)
    XCTAssertTrue(queue.isEmpty)
  }
}
