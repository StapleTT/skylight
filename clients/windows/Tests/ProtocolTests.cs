using System.Text.Json;
using Skylight.Core;

namespace Skylight.Tests;

[TestClass]
public class ProtocolTests {
  [TestMethod]
  public void RequestFillsTheScreenInEvenPixels() {
    var request = SessionRequest.Fill("a", 1367, 769, 1.25, 60, 8000);
    var json = JsonSerializer.SerializeToElement(request);
    Assert.AreEqual(1366, json.GetProperty("width").GetInt32());
    Assert.AreEqual(768, json.GetProperty("height").GetInt32());
    Assert.AreEqual("a", json.GetProperty("client_id").GetString());
    Assert.AreEqual(1.25, json.GetProperty("scale").GetDouble());
    Assert.AreEqual(8000, json.GetProperty("bitrate_kbps").GetInt32());
    Assert.IsFalse(json.GetProperty("resume_only").GetBoolean());
  }

  [TestMethod]
  public void ParsesMedia() {
    var video = MediaMessage.Parse(new byte[] { 1, 1, 0, 0, 0, 0, 0, 1, 0, 2, 9, 8 });
    Assert.AreEqual((MediaKind.Video, true, 65538UL), (video.Kind, video.Idr, video.PtsMicroseconds));
    CollectionAssert.AreEqual(new byte[] { 9, 8 }, video.Payload.ToArray());
    var audio = MediaMessage.Parse(new byte[] { 2, 5 });
    Assert.AreEqual(MediaKind.Audio, audio.Kind);
    CollectionAssert.AreEqual(new byte[] { 5 }, audio.Payload.ToArray());
    foreach (var bad in new byte[][] { [], [1, 0, 0], [2], [9, 1] }) Assert.AreEqual(MediaKind.None, MediaMessage.Parse(bad).Kind);
  }

  [TestMethod]
  public void ClockUsesTheShortestRoundTrip() {
    var clock = new ClockSync();
    Assert.IsNull(clock.HostTime(1));
    clock.Add(10, 10.2, 5.19);
    clock.Add(11, 11.01, 6.005);
    Assert.AreEqual(0.01, clock.RoundTrip!.Value, 1e-9);
    Assert.AreEqual(7, clock.HostTime(12)!.Value, 1e-9);
    for (var i = 0; i < 16; i++) clock.Add(20 + i, 20 + i + 0.1, 0);
    Assert.AreEqual(0.1, clock.RoundTrip!.Value, 1e-9);
  }

  [TestMethod]
  [DataRow(" pc.local ", "pc.local:47990", "pc.local")]
  [DataRow("192.168.0.2:48990", "192.168.0.2:48990", "192.168.0.2:48990")]
  [DataRow("https://pc:47990/stream", "pc:47990", "pc")]
  [DataRow("https://pc/", "pc:47990", "pc")]
  [DataRow("[fd00::1]:5000", "[fd00::1]:5000", "[fd00::1]:5000")]
  public void ParsesHostAddresses(string text, string authority, string display) {
    Assert.AreEqual(authority, HostAddress.Parse(text)?.Authority);
    Assert.AreEqual(display, HostAddress.Parse(text)?.Display);
  }

  [TestMethod]
  [DataRow("")]
  [DataRow("a b")]
  [DataRow("https://")]
  public void RefusesOtherText(string text) => Assert.IsNull(HostAddress.Parse(text));
}
