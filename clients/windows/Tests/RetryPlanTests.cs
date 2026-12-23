using Skylight.Core;

namespace Skylight.Tests;

[TestClass]
public class RetryPlanTests {
  [TestMethod]
  public void RetriesUntilTheLimitAndStartsOver() {
    var plan = new RetryPlan();
    Assert.AreEqual(0.25, plan.Next(10));
    Assert.AreEqual(1.0, plan.Next(11));
    Assert.AreEqual(1.0, plan.Next(9 + RetryPlan.Limit));
    Assert.IsNull(plan.Next(10 + RetryPlan.Limit));
    plan.Succeeded();
    Assert.AreEqual(0.25, plan.Next(500));
  }
}
