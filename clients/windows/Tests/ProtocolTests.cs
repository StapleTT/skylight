using System.Buffers.Binary;
using System.Text;
using Skylight.Core;

namespace Skylight.Tests;

[TestClass]
public class ProtocolTests {
  private static HostMessage Frame(uint sequence, bool key = false) => new(sequence, key ? 1u : 0, 0, 0, 0, default);

  private static HostMessage Sound(uint sequence, byte before, byte packet) => new(sequence, 4, 0, 0, 0, new byte[] { 1, 0, before, packet });

  private static string Decoded(FrameOrder order, params HostMessage[] frames) => string.Join(' ', frames.SelectMany(order.Add).Select(f => f.Sequence));

  private static string Played(SoundOrder order, params HostMessage[] sounds) => string.Join(' ', sounds.SelectMany(order.Add).Select(p => p.Span[0]));

  [TestMethod]
  public void AsksForASession() {
    CollectionAssert.AreEqual(Convert.FromHexString("00" + "0405" + "AB60374201"), WebTransport.Settings);
    var request = WebTransport.Request;
    Assert.AreEqual(1, request[0]);
    Assert.AreEqual(request.Length - 2, request[1]);
    // :protocol is a literal name of 9 bytes: 7 in the first byte and 2 in the next.
    Assert.AreEqual("0000CFD72702" + Convert.ToHexString(Encoding.ASCII.GetBytes(":protocol")) + "0C" + Convert.ToHexString(Encoding.ASCII.GetBytes("webtransport")) +
      "5008" + Convert.ToHexString(Encoding.ASCII.GetBytes("skylight")) + "5107" + Convert.ToHexString(Encoding.ASCII.GetBytes("/stream")), Convert.ToHexString(request[2..]));
    CollectionAssert.AreEqual(new byte[] { 5 }, WebTransport.Content(new byte[] { 0x40, 0x54, 0, 5 })!.Value.ToArray());
    Assert.IsNull(WebTransport.Content(new byte[] { 0, 4, 0 }));
    Assert.IsNull(WebTransport.Content(new byte[] { 0x40 }));
  }

  [TestMethod]
  public void SaysHello() {
    var request = new StreamRequest("abc", 2880, 1800, 1.75, 20);
    Assert.AreEqual("secret\nopen abc\nlimit 20\nscreen 2880 1800 1.75\n", request.Hello("secret", false));
    Assert.StartsWith("secret\nreturn abc\n", request.Hello("secret", true));
  }

  [TestMethod]
  public void ReadsMessages() {
    var bytes = new byte[29];
    BinaryPrimitives.WriteUInt32LittleEndian(bytes, 7);
    bytes[4] = 3;
    BinaryPrimitives.WriteUInt64LittleEndian(bytes.AsSpan(8), 5_000_000_000);
    BinaryPrimitives.WriteUInt64LittleEndian(bytes.AsSpan(16), 5_000_000_009);
    BinaryPrimitives.WriteUInt32LittleEndian(bytes.AsSpan(24), 50000);
    bytes[28] = 42;
    var message = HostMessage.Parse(bytes)!.Value;
    Assert.AreEqual((7u, true, true, false, false), (message.Sequence, message.IsKey, message.IsRepeat, message.IsSound, message.IsCursor));
    Assert.AreEqual((5_000_000_000ul, 5_000_000_009ul, 50000u), (message.Presented, message.Encoded, message.BitrateKbps));
    CollectionAssert.AreEqual(new byte[] { 42 }, message.Payload.ToArray());
    Assert.IsNull(HostMessage.Parse(bytes.AsMemory(0, 28)));
  }

  [TestMethod]
  public void KnowsTheCursor() {
    static string Name(params byte[] payload) => new HostMessage(0, 8, 0, 0, 0, payload).CursorName();
    Assert.AreEqual("none", Name(0, 0, 0, 0, 0, 0, 0, 0));
    Assert.AreEqual("default", Name(0, 0, 1, 0, 0, 0, 0, 0));
    byte[] image = [1, 0, 2, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8];
    Assert.AreEqual("default", Name(image));
    Assert.AreEqual("text", Name([.. image, .. "text"u8]));
    Assert.AreEqual("default", Name(1, 0));
    Assert.AreEqual("default", Name(255, 255, 255, 255, 0, 0, 0, 0));
  }

  [TestMethod]
  public void FramesWaitForThoseBeforeThem() {
    var order = new FrameOrder();
    Assert.AreEqual("", Decoded(order, Frame(0), Frame(2)));
    Assert.AreEqual("1 2", Decoded(order, Frame(1, true)));
    Assert.AreEqual("3 4 5", Decoded(order, Frame(4), Frame(5), Frame(3)));
    Assert.AreEqual("", Decoded(order, Frame(3), Frame(8)));
    Assert.AreEqual("7 8", Decoded(order, Frame(7, true)));  // 6 is not needed any more
    order.Reset();
    Assert.AreEqual("10", Decoded(order, Frame(9), Frame(10, true)));
  }

  [TestMethod]
  public void SoundSurvivesLosses() {
    var order = new SoundOrder();
    Assert.AreEqual("9 10 11", Played(order, Sound(10, 9, 10), Sound(11, 10, 11)));
    Assert.AreEqual("12 13", Played(order, Sound(13, 12, 13)));  // 12 comes along
    Assert.AreEqual("14 15 16", Played(order, Sound(15, 14, 15), Sound(14, 13, 14), Sound(16, 15, 16)));
    Assert.AreEqual("19 20 21 22", Played(order, Sound(20, 19, 20), Sound(22, 21, 22)));  // 17 and 18 are lost
    Assert.AreEqual("", Played(order, new HostMessage(23, 4, 0, 0, 0, new byte[] { 9, 0, 1 }), new HostMessage(23, 4, 0, 0, 0, new byte[] { 1 })));
  }

  [TestMethod]
  public void TheFastestAnswerSetsTheClock() {
    var clock = new ClockSync();
    Assert.IsNull(clock.HostTime(5));
    clock.Add(10, 10.4, 110);
    clock.Add(11, 11.002, 111.001);
    clock.Add(12, 12.3, 112.3);
    Assert.AreEqual(105, clock.HostTime(5)!.Value, 1e-6);
    Assert.AreEqual(0.002, clock.RoundTrip!.Value, 1e-6);
  }

  [TestMethod]
  public void ReadsAddresses() {
    Assert.AreEqual(new("pc.local", 48100), HostAddress.Parse(" pc.local "));
    Assert.AreEqual(new("192.168.0.2", 1234), HostAddress.Parse("https://192.168.0.2:1234/"));
    foreach (var bad in new[] { "", "a b", "pc:port", "https://" }) Assert.IsNull(HostAddress.Parse(bad), bad);
    Assert.AreEqual("pc", new HostAddress("pc", 48100).Display);
    Assert.AreEqual("pc:5", new HostAddress("pc", 5).Display);
  }
}
