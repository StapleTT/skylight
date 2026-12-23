import XCTest

@testable import SkylightCore

final class SwapClockTests: XCTestCase {
  func testLearnsHowEarlyToAsk() {
    var clock = SwapClock()
    clock.refreshed(at: 100, period: 1.0 / 60)
    var now = 100.001
    for _ in 0..<300 {
      let ask = clock.swap(notBefore: now)
      XCTAssertGreaterThanOrEqual(ask, now - 1e-9)
      XCTAssertLessThanOrEqual(ask, now + 1.0 / 60 + 1e-9)
      clock.swapped(at: ask + 0.004)  // this screen takes 4 ms
      now = ask + 0.005
    }
    XCTAssertEqual(clock.lead, 0.004, accuracy: 1e-5)
    XCTAssertEqual(clock.offset(of: clock.swap(notBefore: now) + 0.004), 0, accuracy: 1e-5)
  }

  func testStaysUsableOnOddInput() {
    var clock = SwapClock()
    clock.refreshed(at: 5, period: 0)
    for _ in 0..<1000 { clock.swapped(at: 5.008) }
    XCTAssertLessThanOrEqual(clock.lead, 1.0 / 120)
    XCTAssertGreaterThanOrEqual(clock.swap(notBefore: 7), 7 - 1e-9)
  }
}
