using Skylight.Core;

namespace Skylight.Tests;

[TestClass]
public class PairingTests {
  [TestMethod]
  public void CheckDigitsMatchTheHost() {
    // The same values are in tests/unit/browser/test_pairing.cpp.
    var code = PairingCode.Create(new('A', 64), new('B', 64), new('C', 64), "0427");
    Assert.AreEqual(new PairingCode("2133", "0427"), code);
    Assert.AreEqual("BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD", PairingCode.Sha256("abc"u8));
  }

  [TestMethod]
  public void RandomParts() {
    Assert.IsTrue(PairingCode.IsHex256(PairingCode.RandomNonce()));
    Assert.AreNotEqual(PairingCode.RandomNonce(), PairingCode.RandomNonce());
    Assert.AreEqual(4, PairingCode.Create("", "", "").Proof.Length);
    Assert.IsFalse(PairingCode.IsHex256("abc"));
    Assert.IsFalse(PairingCode.IsHex256(null));
  }
}
