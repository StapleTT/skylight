import XCTest

@testable import SkylightCore

final class RetryPlanTests: XCTestCase {
  func testRetriesUntilTheLimitAndStartsOver() {
    var plan = RetryPlan()
    XCTAssertEqual(plan.next(at: 10), 0.25)
    XCTAssertEqual(plan.next(at: 11), 1)
    XCTAssertEqual(plan.next(at: 9 + RetryPlan.limit), 1)
    XCTAssertNil(plan.next(at: 10 + RetryPlan.limit))
    plan.succeeded()
    XCTAssertEqual(plan.next(at: 500), 0.25)
  }
}
