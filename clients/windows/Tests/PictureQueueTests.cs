using Skylight.Core;

namespace Skylight.Tests;

[TestClass]
public class PictureQueueTests {
  /// <summary>Runs a 60 Hz screen and counts refreshes that did not show the picture after the last one.</summary>
  private static (int Uneven, double Age) Run(PictureQueue<int> queue, int start, int seconds, Func<int, double> spare) {
    var (uneven, next, age) = (0, start, 0.0);
    int? last = null;
    for (var refresh = start; refresh < start + seconds * 60; refresh++) {
      var now = refresh / 60.0;
      for (; next / 60.0 - spare(next) <= now; next++) queue.Add(next, next / 60.0 - spare(next), next / 60.0, 1 / 60.0);
      var any = queue.TryTake(now, out var shown);
      if (last != null && (!any || shown != last + 1)) uneven++;
      if (!any) continue;
      last = shown;
      age = now - (shown / 60.0 - spare(shown));
    }
    return (uneven, age);
  }

  [TestMethod]
  public void ShowsTheNewestWhenPicturesComeInTime() {
    var (uneven, age) = Run(new(), 0, 5, _ => 0.008);
    Assert.AreEqual(0, uneven);
    Assert.AreEqual(0.008, age, 1e-6);
  }

  [TestMethod]
  public void KeepsOneInReserveWhileJitterMatters() {
    var queue = new PictureQueue<int>();
    Assert.IsLessThanOrEqualTo(2, Run(queue, 0, 10, i => i * 7 % 5 < 2 ? -0.001 : 0.001).Uneven);
    // Clear of the deadline again, the reserve goes and the delay with it.
    var (uneven, age) = Run(queue, 601, 5, _ => 0.006);
    Assert.IsLessThanOrEqualTo(2, uneven);
    Assert.AreEqual(0.006, age, 1e-6);
  }

  [TestMethod]
  public void PicturesTooCloseTogetherTakeNoTurnOfTheirOwn() {
    List<int> dropped = [];
    var queue = new PictureQueue<int>(dropped.Add);
    queue.Add(1, 0, 1, 1);
    queue.Add(2, 0, 1.5, 1);  // from a faster screen
    queue.Add(3, 0, 2.5, 1);
    queue.Add(4, 0, double.NaN, 1);  // sharper than 3
    Assert.IsTrue(queue.TryTake(0, out var shown) && shown == 2);
    Assert.IsTrue(queue.TryTake(0, out shown) && shown == 4);
    Assert.IsTrue(queue.IsEmpty);
    CollectionAssert.AreEqual(new[] { 1, 3 }, dropped);
  }

  [TestMethod]
  public void ReportsDroppedPictures() {
    List<int> dropped = [];
    var queue = new PictureQueue<int>(dropped.Add);
    for (var i = 0; i < 3; i++) queue.Add(i, 0, i, 1);
    queue.Clear();
    CollectionAssert.AreEqual(new[] { 0, 1, 2 }, dropped);
    Assert.IsTrue(queue.IsEmpty);
  }
}
