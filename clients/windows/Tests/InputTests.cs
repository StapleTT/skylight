using Skylight.Core;

namespace Skylight.Tests;

[TestClass]
public class InputTests {
  private const int Control = 0x1D, Alt = 0x38, Shift = 0x2A, Windows = 0x15B, Q = 0x10, F = 0x21, R = 0x13;
  private readonly List<string> sent = [];
  private readonly List<Shortcut> ran = [];
  private readonly InputCapture input;

  public InputTests() => input = new(sent.Add, ran.Add, () => { }) { ScrollSpeed = 2 };

  private void Sent(params string[] expected) {
    CollectionAssert.AreEqual(expected, sent, string.Join(' ', sent));
    sent.Clear();
  }

  [TestMethod]
  public void MessagesHaveTheHostsFormat() {
    Assert.AreEqual("move 258 3", InputMessage.Mouse(258, 3));
    Assert.AreEqual("button 273 1", InputMessage.Button(3, true));
    Assert.AreEqual("press 125 0", InputMessage.Key(125, false));
    Assert.AreEqual("scroll -0.125 100", InputMessage.Scroll(-0.125, 1000));
  }

  [TestMethod]
  public void EveryUsualKeyHasACode() {
    var codes = Enumerable.Range(0, 0x200).Select(KeyMap.Code).Where(c => c != null).Select(c => c!.Value).ToHashSet();
    // Main block, function keys, keypad, navigation and modifiers, see linux/input-event-codes.h.
    foreach (var code in Enumerable.Range(1, 83).Concat(Enumerable.Range(86, 3)).Concat(Enumerable.Range(96, 16)).Append(119).Append(125).Append(126).Append(127).Except([84, 85, 101])) Assert.Contains(code, codes, $"code {code}");
    Assert.AreEqual(Q, KeyMap.Code(Q));
    Assert.AreEqual(103, KeyMap.Code(0x148));  // Up, not keypad 8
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
    Sent("press 125 1", "press 16 1", "press 16 0");
    input.Button(1, true);
    input.Release();
    Sent("button 272 1", "release");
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
    Sent("release");
    Assert.IsTrue(input.Key(R, true));
    Assert.IsFalse(input.Capturing);
    Assert.IsTrue(input.Key(R, false));
    Assert.IsFalse(input.Key(0x31, true));  // N, while this PC has the keyboard
    Assert.IsTrue(input.Key(R, true));
    Assert.IsTrue(input.Capturing);
    Sent();
    input.Key(Shift, false);
    input.Key(Q, true);
    Sent("press 16 1");
  }

  [TestMethod]
  public void AltGrIsNotControl() {
    input.Start([]);
    Assert.IsTrue(input.Key(KeyMap.AltGrControl, true));
    Assert.IsTrue(input.Key(0x138, true));
    input.Key(Shift, true);
    input.Key(Q, true);
    Assert.IsEmpty(ran);
    Sent("press 100 1", "press 42 1", "press 16 1");
  }

  [TestMethod]
  public void InterruptedKeysAreForgotten() {
    input.Start([]);
    foreach (var key in new[] { Control, Alt }) input.Key(key, true);  // then Delete, which Windows keeps
    input.Interrupted();
    sent.Clear();
    Assert.IsTrue(input.Capturing);
    input.Key(Q, true);
    Sent("press 16 1");
  }

  [TestMethod]
  public void WheelsAndFingersScroll() {
    input.Scroll(-120, 0, 0);
    Sent("scroll 0 1");
    input.Scroll(3, 0, 1);
    Sent("scroll 0 -0.05");
    input.Scroll(0, 240, 1.4);  // still the same movement of the fingers
    Sent("scroll 4 0");
    input.Scroll(0, 120, 3);
    Sent("scroll 1 0");
  }

  [TestMethod]
  public void MousePositionFollowsThePicture() {
    (int, int)? At(int x, int y, int width, int height) => Fit.Of(2940, 1846, width, height).OnPicture(x, y);
    Assert.AreEqual((32768, 32732), At(735, 461, 1470, 923));
    Assert.AreEqual((0, 0), At(100, 0, 1670, 923));  // 100 pixels of border on each side
    Assert.AreEqual((0, 65535), At(5, 2000, 1670, 923));
    Assert.IsNull(At(0, 0, 0, 0));
    Assert.AreEqual(new Fit(5, 15, 2940, 1846), Fit.Of(2940, 1846, 2950, 1877));  // sharp instead of slightly larger
  }
}
