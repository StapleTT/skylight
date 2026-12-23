using Skylight.Core;

namespace Skylight.Tests;

[TestClass]
public class InputTests {
  private const int Control = 0x1D, Alt = 0x38, Shift = 0x2A, Windows = 0x15B, Q = 0x10, F = 0x21, R = 0x13;
  private readonly List<string> sent = [];
  private readonly List<Shortcut> ran = [];
  private readonly InputCapture input;

  public InputTests() => input = new(m => sent.Add(Convert.ToHexString(m)), ran.Add, () => { });

  private void Sent(params string[] expected) {
    CollectionAssert.AreEqual(expected, sent, string.Join(' ', sent));
    sent.Clear();
  }

  [TestMethod]
  public void MessagesHaveTheHostsFormat() {
    Assert.AreEqual("01020103007C0B3607", Convert.ToHexString(InputMessage.Mouse(0x0102, 3, 2940, 1846)));
    Assert.AreEqual("030301", Convert.ToHexString(InputMessage.Button(3, true)));
    Assert.AreEqual("045B000108", Convert.ToHexString(InputMessage.Key(0x5B, true, 8)));
    Assert.AreEqual("0588FF0100", Convert.ToHexString(InputMessage.Scroll(-120, 1)));
    Assert.AreEqual("0A0A00FFFF", Convert.ToHexString(InputMessage.FingerScroll(10, -1)));
  }

  [TestMethod]
  public void EveryUsualKeyHasACode() {
    var codes = Enumerable.Range(0, 0x200).Select(KeyMap.Code).Where(c => c != null).Select(c => c!.Value).ToHashSet();
    int[] usual = [
      .. Enumerable.Range('0', 10), .. Enumerable.Range('A', 26), .. Enumerable.Range(0x60, 12), .. Enumerable.Range(0x6D, 23), .. Enumerable.Range(0xA0, 6),
      .. Enumerable.Range(0x21, 8), .. Enumerable.Range(0xBA, 7), .. Enumerable.Range(0xDB, 4),
      0x08, 0x09, 0x0D, 0x13, 0x14, 0x1B, 0x20, 0x2C, 0x2D, 0x2E, 0x5B, 0x5C, 0x5D, 0x90, 0x91, 0xE2,
    ];
    foreach (var code in usual) Assert.Contains(code, codes, $"code {code:X}");
    Assert.AreEqual('Q', KeyMap.Code(Q));
    Assert.AreEqual(0x26, KeyMap.Code(0x148));  // Up, not keypad 8
    Assert.IsNull(KeyMap.Code(0x130));  // volume stays here
  }

  [TestMethod]
  public void KeysGoToTheHostWithoutRepeats() {
    Assert.IsFalse(input.Key(Q, true));
    input.Start([]);
    Assert.IsFalse(input.Key(Q, false));  // pressed before, so this PC needs the release
    Sent();
    Assert.IsTrue(input.Key(Windows, true));
    Assert.IsTrue(input.Key(Q, true));
    Assert.IsTrue(input.Key(Q, true));
    Assert.IsTrue(input.Key(Q, false));
    Assert.IsFalse(input.Key(0x130, true));
    Sent("045B000108", "0451000108", "0451000008");
    input.Button(1, true);
    input.Release();
    Sent("030101", "045B000000", "030100");
    Assert.IsFalse(input.Capturing);
    input.Release();
    Sent();
  }

  [TestMethod]
  public void ShortcutsStayHere() {
    input.Start([]);
    foreach (var key in new[] { Control, Alt, Shift }) input.Key(key, true);
    sent.Clear();
    Assert.IsTrue(input.Key(F, true));
    Assert.IsTrue(input.Key(F, true));  // repeated
    Assert.IsTrue(input.Key(F, false));
    CollectionAssert.AreEqual(new[] { Shortcut.Fullscreen }, ran);
    Sent("04A0000000", "04A2000000", "04A4000000");
    Assert.IsTrue(input.Key(R, true));
    Assert.IsFalse(input.Capturing);
    Assert.IsTrue(input.Key(R, false));
    Assert.IsFalse(input.Key(0x31, true));  // N, while this PC has the keyboard
    Assert.IsTrue(input.Key(R, true));
    Assert.IsTrue(input.Capturing);
    Assert.IsTrue(input.Key(0x3B, true));  // F1 would switch the host's display
    Assert.IsTrue(input.Key(0x3B, false));
    Sent();
    input.Key(Shift, false);
    input.Key(Q, true);
    Sent("0451000106");
  }

  [TestMethod]
  public void AltGrIsNotControl() {
    input.Start([]);
    Assert.IsTrue(input.Key(KeyMap.AltGrControl, true));
    Assert.IsTrue(input.Key(0x138, true));
    input.Key(Shift, true);
    input.Key(Q, true);
    Assert.IsEmpty(ran);
    Sent("04A5000104", "04A0000105", "0451000105");
  }

  [TestMethod]
  public void InterruptedKeysAreForgotten() {
    input.Start([]);
    foreach (var key in new[] { Control, Alt }) input.Key(key, true);  // then Delete, which Windows keeps
    input.Interrupted();
    sent.Clear();
    Assert.IsTrue(input.Capturing);
    input.Key(Q, true);
    Sent("0451000100");
  }

  [TestMethod]
  public void ScrollingKeepsFractions() {
    input.Scroll(-120, 0, 0);
    Sent("0588FF0000");
    for (var i = 0; i < 8; i++) input.Scroll(1, 0, 1);  // 1 pixel in steps of 1.25 tenths
    Assert.AreEqual(10, sent.Sum(m => Convert.ToInt32(m[2..4], 16)));
    sent.Clear();
    input.Scroll(1000001, 0, 1);
    Sent("0AFF7F0000");
    input.Scroll(0, 240, 1.4);  // still the same movement of the fingers
    Assert.StartsWith("0A", sent.Single());
    sent.Clear();
    input.Scroll(0, 120, 3);
    Sent("0500007800");
  }

  [TestMethod]
  public void MousePositionFollowsThePicture() {
    (int, int)? At(int x, int y, int width, int height) => Fit.Of(2940, 1846, width, height).OnPicture(x, y, 2940, 1846);
    Assert.AreEqual((1470, 922), At(735, 461, 1470, 923));
    Assert.AreEqual((0, 0), At(100, 0, 1670, 923));  // 100 pixels of border on each side
    Assert.AreEqual((0, 1845), At(5, 2000, 1670, 923));
    Assert.IsNull(At(0, 0, 0, 0));
  }
}
