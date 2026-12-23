using Skylight.Core;

namespace Skylight.Tests;

[TestClass]
public class AudioBufferTests {
  private static float[] Ramp(int from, int to) => [.. Enumerable.Range(from, to - from).SelectMany(i => new float[] { i, i })];

  private static float[] Pull(AudioBuffer buffer, int frames) {
    var samples = new float[frames * 2];
    Array.Fill(samples, 9);
    buffer.Pull(samples);
    return samples;
  }

  [TestMethod]
  public void WaitsForTheTargetThenPlaysInOrder() {
    var buffer = new AudioBuffer(480, 4800);
    buffer.Push(Ramp(1, 241));
    CollectionAssert.AreEqual(new float[20], Pull(buffer, 10));
    buffer.Push(Ramp(241, 481));
    CollectionAssert.AreEqual(Ramp(1, 481), Pull(buffer, 480));
  }

  [TestMethod]
  public void AGapRaisesTheDelayButSilenceFromTheHostDoesNot() {
    var buffer = new AudioBuffer(240, 4800);
    buffer.Push(Ramp(0, 240));
    Pull(buffer, 300);
    buffer.Push(Ramp(0, 240));
    Assert.AreEqual(new AudioBuffer.Report(240, 720, 1, 0), buffer.TakeReport());
    for (var i = 0; i < 2; i++) buffer.Push(Ramp(0, 240));
    Pull(buffer, 48000);
    buffer.Push(Ramp(0, 240));
    Assert.AreEqual(new AudioBuffer.Report(240, 720, 0, 0), buffer.TakeReport());
  }

  [TestMethod]
  public void DropsOldSoundInsteadOfFallingBehind() {
    var buffer = new AudioBuffer(480, 4800);
    for (var i = 0; i < 8; i++) buffer.Push(Ramp(i * 240, (i + 1) * 240));
    var report = buffer.TakeReport();
    Assert.IsGreaterThan(0, report.Skips);
    Assert.IsLessThanOrEqualTo(1440, report.BufferedFrames);
    Assert.AreEqual(1919, Pull(buffer, report.BufferedFrames)[^1]);
  }
}
