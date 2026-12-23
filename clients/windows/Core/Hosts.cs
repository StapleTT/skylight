using System.Text.Json;

namespace Skylight.Core;

/// <summary>A host on the home page.</summary>
/// <param name="Id">Stays the same when the host is renamed or paired again.</param>
/// <param name="Name">Name the user sees.</param>
/// <param name="Address">Address of its web UI.</param>
/// <param name="Fingerprint">Certificate the host had when it was paired, or null when it is not paired.</param>
/// <param name="Token">Access token, encrypted for this Windows user.</param>
/// <param name="BitrateKbps">Video bitrate for this host, 0 to let it choose, or null to use the one in the settings.</param>
public sealed record SavedHost(Guid Id, string Name, HostAddress Address, string? Fingerprint = null, string? Token = null, int? BitrateKbps = null) {
  public static SavedHost New(string name, HostAddress address) => new(Guid.NewGuid(), name, address);
}

/// <summary>A host that announces itself on the local network.</summary>
/// <param name="Name">Name it announces.</param>
/// <param name="Address">Address of its web UI.</param>
/// <param name="Numeric">Its numeric addresses, to recognize a host saved by one of them.</param>
public sealed record FoundHost(string Name, HostAddress Address, IReadOnlyList<string> Numeric) {
  public bool Matches(HostAddress other) =>
    other.Port == Address.Port && Numeric.Append(Address.Host).Contains(other.Host.Trim('[', ']'), StringComparer.OrdinalIgnoreCase);
}

/// <summary>The saved hosts.</summary>
public sealed class HostList {
  private readonly List<SavedHost> hosts;

  public HostList(IEnumerable<SavedHost>? hosts = null) => this.hosts = [.. hosts ?? []];

  public IReadOnlyList<SavedHost> Hosts => hosts;

  /// <summary>Read a saved list.</summary>
  /// <exception cref="JsonException">The text is damaged.</exception>
  public static HostList Parse(string json) {
    var saved = JsonSerializer.Deserialize<List<SavedHost?>>(json) ?? [];
    if (saved.Any(h => h is not { Name: not null, Address.Host: not null })) throw new JsonException("A host is incomplete.");
    return new(saved!);
  }

  public string ToJson() => JsonSerializer.Serialize(hosts);

  /// <summary>Add a host after pairing, or update the one it was paired as.</summary>
  /// <returns>The host as it is in the list.</returns>
  public SavedHost Save(SavedHost host) {
    // The user may add an address that is already here.
    var index = hosts.FindIndex(h => h.Id == host.Id);
    if (index < 0) index = hosts.FindIndex(h => h.Address == host.Address);
    if (index < 0) {
      hosts.Add(host);
      return host;
    }
    if (hosts[index].Id != host.Id) host = host with { Id = hosts[index].Id, Name = hosts[index].Name, BitrateKbps = hosts[index].BitrateKbps };
    return hosts[index] = host;
  }

  public void Rename(Guid id, string name) {
    name = name.Trim();
    var index = hosts.FindIndex(h => h.Id == id);
    if (index >= 0 && name.Length > 0) hosts[index] = hosts[index] with { Name = name };
  }

  /// <summary>Choose the video bitrate for a host, see <see cref="SavedHost.BitrateKbps"/>.</summary>
  public void SetBitrate(Guid id, int? kbps) {
    var index = hosts.FindIndex(h => h.Id == id);
    if (index >= 0) hosts[index] = hosts[index] with { BitrateKbps = kbps };
  }

  public void Remove(Guid id) => hosts.RemoveAll(h => h.Id == id);

  /// <summary>Whether a found host is in the list.</summary>
  public bool Has(FoundHost found) => hosts.Any(h => found.Matches(h.Address));
}
