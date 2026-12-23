using Skylight.Core;

namespace Skylight.Tests;

[TestClass]
public class ClipboardTests {
  [TestMethod]
  public void SplitsAndJoinsText() {
    var text = string.Concat(Enumerable.Repeat("aé😀", 5000));
    var pieces = ClipboardText.Chunks(text);
    Assert.IsGreaterThan(1, pieces.Count);
    foreach (var piece in pieces) {
      Assert.IsLessThanOrEqualTo(8192, piece.Length);
      Assert.IsFalse(char.IsHighSurrogate(piece[^1]));
    }
    var joiner = new ClipboardText.Joiner();
    foreach (var piece in pieces.SkipLast(1)) Assert.IsNull(joiner.Add(piece, true));
    Assert.AreEqual(text, joiner.Add(pieces[^1], false));
    Assert.IsEmpty(ClipboardText.Chunks(""));
  }

  [TestMethod]
  public void DropsTextOverTheLimit() {
    var joiner = new ClipboardText.Joiner();
    var half = new string('x', ClipboardText.Limit / 2 + 1);
    Assert.IsNull(joiner.Add(half, true));
    Assert.IsNull(joiner.Add(half, false));
    Assert.AreEqual("next", joiner.Add("next", false));
  }

  [TestMethod]
  public void SyncsBothWaysWithoutEchoes() {
    List<string> sent = [], written = [];
    var sync = new ClipboardSync(sent.Add, written.Add);
    sync.FromHere("one\r\ntwo");
    sync.FromHere("one\r\ntwo");
    sync.FromHost("one\ntwo");
    CollectionAssert.AreEqual(new[] { "one\ntwo" }, sent);
    Assert.IsEmpty(written);
    sync.FromHost("three\nfour");
    sync.FromHere("three\r\nfour");
    sync.FromHere("");
    sync.FromHere(new('x', ClipboardText.Limit + 1));
    CollectionAssert.AreEqual(new[] { "three\r\nfour" }, written);
    sync.FromHere("one\r\ntwo");
    CollectionAssert.AreEqual(new[] { "one\ntwo", "one\ntwo" }, sent);
  }
}
