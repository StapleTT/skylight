using System.Net;
using System.Net.Sockets;
using Skylight.Core;
using Windows.Devices.Enumeration;

namespace Skylight;

/// <summary>Finds the hosts that announce themselves as Moonlight servers, which skylight does too.</summary>
internal sealed class HostBrowser {
  private const string Name = "System.Devices.Dnssd.InstanceName", Host = "System.Devices.Dnssd.HostName", Port = "System.Devices.Dnssd.PortNumber", Addresses = "System.Devices.IpAddress";
  // The GUID stands for DNS-SD.
  private const string Query = "System.Devices.AepService.ProtocolId:={4526e8c1-8aac-4153-9b16-55e86ada0e54} AND System.Devices.Dnssd.Domain:=\"local\" AND System.Devices.Dnssd.ServiceName:=\"_nvstream._tcp\"";

  /// <summary>The found hosts changed. Comes from another thread.</summary>
  public event Action<List<FoundHost>>? Changed;

  private readonly Dictionary<string, DeviceInformation> services = [];  // guarded by itself
  private readonly DeviceWatcher watcher = DeviceInformation.CreateWatcher(Query, [Name, Host, Port, Addresses], DeviceInformationKind.AssociationEndpointService);

  public void Start() {
    watcher.Added += (_, service) => Change(() => services[service.Id] = service);
    watcher.Updated += (_, update) => Change(() => { if (services.TryGetValue(update.Id, out var service)) service.Update(update); });
    watcher.Removed += (_, update) => Change(() => services.Remove(update.Id));
    watcher.Stopped += (_, _) => Log.Write($"looking for hosts ended: {watcher.Status}");
    watcher.Start();
  }

  private void Change(Action change) {
    List<FoundHost> found;
    lock (services) {
      change();
      // A host has one entry for each network it is on.
      found = [.. services.Values.Select(Parse).OfType<FoundHost>().GroupBy(h => h.Address)
        .Select(g => g.First() with { Numeric = [.. g.SelectMany(h => h.Numeric).Distinct()] }).OrderBy(h => h.Name)];
    }
    Changed?.Invoke(found);
  }

  private static FoundHost? Parse(DeviceInformation service) {
    if (service.Properties.GetValueOrDefault(Host) is not string { Length: > 0 } host || service.Properties.GetValueOrDefault(Port) is not ushort port) return null;
    // The announced port is the Moonlight one; the web UI is next to it.
    return new(service.Properties.GetValueOrDefault(Name) as string ?? host, new(host.TrimEnd('.'), port + 1), service.Properties.GetValueOrDefault(Addresses) as string[] ?? []);
  }

  /// <summary>Whether a host answers on the network.</summary>
  public static async Task<bool> AnswersAsync(HostAddress address) {
    using var client = new TcpClient();
    using var limit = new CancellationTokenSource(3000);
    try {
      await client.ConnectAsync(address.Host.Trim('[', ']'), address.Port, limit.Token);
      return true;
    } catch (Exception e) when (e is SocketException or OperationCanceledException) {
      return false;
    }
  }
}
