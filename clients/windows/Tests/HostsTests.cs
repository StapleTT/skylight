using System.Text.Json;
using Skylight.Core;

namespace Skylight.Tests;

[TestClass]
public class HostsTests {
  private static readonly HostAddress Desk = new("192.168.0.2", 47990);

  [TestMethod]
  public void SurvivesSaving() {
    var list = new HostList();
    list.Save(SavedHost.New("desk", Desk) with { Fingerprint = "AB", Token = "secret" });
    list.Save(SavedHost.New("new", new("pc.local", 1234)));
    var json = list.ToJson();
    CollectionAssert.AreEqual(list.Hosts.ToList(), HostList.Parse(json).Hosts.ToList());
    Assert.DoesNotContain("Authority", json);
    foreach (var damaged in new[] { "", "{", "[null]", "[{}]", "[{\"Name\":\"x\"}]" }) Assert.Throws<JsonException>(() => HostList.Parse(damaged), damaged);
  }

  [TestMethod]
  public void PairingAgainUpdatesTheHost() {
    var list = new HostList();
    var first = list.Save(SavedHost.New("desk", Desk));
    list.Rename(first.Id, "  my desk ");
    list.Rename(first.Id, "   ");
    list.SetBitrate(first.Id, 5000);
    var again = list.Save(SavedHost.New("other name", Desk) with { Fingerprint = "CD" });
    Assert.AreEqual(first with { Name = "my desk", Fingerprint = "CD", BitrateKbps = 5000 }, again);
    Assert.HasCount(1, list.Hosts);
    list.Remove(first.Id);
    Assert.IsEmpty(list.Hosts);
  }

  [TestMethod]
  public void RecognizesSavedHostsOnTheNetwork() {
    var found = new FoundHost("desk", new("Desk.local", 47990), ["192.168.0.2", "fe80::1"]);
    Assert.IsFalse(new HostList().Has(found));
    foreach (var address in new[] { "192.168.0.2", "desk.local", "[fe80::1]:47990" }) {
      Assert.IsTrue(new HostList([SavedHost.New("x", HostAddress.Parse(address)!)]).Has(found), address);
    }
    Assert.IsFalse(new HostList([SavedHost.New("x", new("192.168.0.2", 48990))]).Has(found));  // another skylight on that PC
  }
}
