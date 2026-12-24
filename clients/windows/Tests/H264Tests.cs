using Skylight.Core;

namespace Skylight.Tests;

[TestClass]
public class H264Tests {
  [TestMethod]
  // From x264, and the last one from the host's encoder.
  [DataRow(1920, 1080, "0000016742C02AD900780227E5C044000003000400000301E03C60C9200000000168")]
  [DataRow(2880, 1800, "00000167640034ACD9402D00E3F97011000003000100000300780F1831960000000168")]
  [DataRow(1366, 768, "000001674D402AECA02B030F378088000003000800000303C078C18CB00000000168")]
  [DataRow(642, 360, "0000016764001FACD940A42FE225C044000003000400000301E03C60C6580000000168")]
  [DataRow(2940, 1846, "00000167640034AC2B40170074F73602D404040500000303E80001D4C08F1C2AA00000000168")]
  public void ReadsTheSize(int width, int height, string frame) {
    var bytes = Convert.FromHexString(frame);
    Assert.AreEqual((width, height), H264.Size(bytes));
    for (var length = 0; length < bytes.Length; length++) H264.Size(bytes.AsSpan(0, length));  // must not fail
    Assert.IsNull(H264.Size(bytes.AsSpan(4)));
  }
}
