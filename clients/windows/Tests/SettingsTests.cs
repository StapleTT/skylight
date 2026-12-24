using System.Text.Json;
using Skylight.Core;

namespace Skylight.Tests;

[TestClass]
public class SettingsTests {
  [TestMethod]
  public void SurviveSaving() {
    var changed = new Settings { LimitMbps = 20, Scale = 150, Fullscreen = false, Statistics = true, KeepAwake = false, ScrollSpeed = 150, Sound = false, Clipboard = false };
    Assert.AreEqual(changed, Settings.Parse(changed.ToJson()));
    Assert.AreEqual(new Settings(), Settings.Parse("{}"));
  }

  [TestMethod]
  public void BadValuesBecomeGoodOnes() {
    var settings = Settings.Parse("""{"LimitMbps":-7,"Scale":3,"ScrollSpeed":99999,"Unknown":1}""");
    Assert.AreEqual((50, 0, Settings.MaxScrollSpeed), (settings.LimitMbps, settings.Scale, settings.ScrollSpeed));
    foreach (var damaged in new[] { "", "{", "[]", """{"Sound":"loud"}""" }) Assert.Throws<JsonException>(() => Settings.Parse(damaged), damaged);
  }

  [TestMethod]
  public void StatisticsReadWell() {
    var second = new StreamStatistics(1920, 1080, 60, 58, 1, 24.96, 50, 31.24, 33, 0.9, 2.6, 40, 0);
    var text = second.ToText();
    foreach (var line in new[] { "Picture\t1920 × 1080", "Frame rate\t58 fps", "Unused frames\t2", "Bitrate\t25.0 of 50 Mbps", "Latency\t31.2 ms (95% under 33.0 ms)", "Sound\t40 ms buffered, 0 gaps" }) {
      CollectionAssert.Contains(text.Split('\n'), line);
    }
    text = (second with { Latency = -16.6, RoundTrip = null, SoundDelay = null }).ToText();
    foreach (var line in new[] { "Latency\t–", "Network round trip\t–", "Sound\toff" }) CollectionAssert.Contains(text.Split('\n'), line);
  }
}
