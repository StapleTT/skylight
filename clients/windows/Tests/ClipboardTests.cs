using Skylight.Core;

namespace Skylight.Tests;

[TestClass]
public class ClipboardTests {
  [TestMethod]
  public void TextFitsInOneLine() {
    foreach (var text in new[] { "", "aé😀", "one\ntwo\r\nthree", @"C:\new\", "\\\n\\n" }) {
      var line = ClipboardText.Escape(text);
      Assert.IsFalse(line.Contains('\n') || line.Contains('\r'));
      Assert.AreEqual(text, ClipboardText.Unescape(line));
    }
    Assert.AreEqual(@"a\nb\\n", ClipboardText.Escape("a\nb\\n"));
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
