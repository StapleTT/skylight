using System.Runtime.InteropServices;

namespace Skylight;

/// <summary>Keeps Wi-Fi from pausing to look for other networks or to save power, which would hold up pictures.</summary>
internal sealed partial class WifiStreaming : IDisposable {
  private const int MediaStreamingMode = 3;  // wlan_intf_opcode_media_streaming_mode
  private nint client;  // Windows undoes the setting when this closes

  public WifiStreaming() {
    if (WlanOpenHandle(2, 0, out _, out client) != 0) return;  // no Wi-Fi service
    if (WlanEnumInterfaces(client, 0, out var list) != 0) return;
    // A count and an index, then interfaces that start with their GUID.
    for (var i = 0; i < Marshal.ReadInt32(list); i++) {
      var id = Marshal.PtrToStructure<Guid>(list + 8 + i * 532);
      var result = WlanSetInterface(client, id, MediaStreamingMode, sizeof(int), 1, 0);
      if (result != 0) Log.Write($"Wi-Fi streaming mode: error {result}");
    }
    WlanFreeMemory(list);
  }

  public void Dispose() {
    if (client != 0) WlanCloseHandle(client, 0);
    client = 0;
  }

  [LibraryImport("wlanapi.dll")]
  private static partial int WlanOpenHandle(uint version, nint reserved, out uint negotiated, out nint client);

  [LibraryImport("wlanapi.dll")]
  private static partial int WlanCloseHandle(nint client, nint reserved);

  [LibraryImport("wlanapi.dll")]
  private static partial int WlanEnumInterfaces(nint client, nint reserved, out nint list);

  [LibraryImport("wlanapi.dll")]
  private static partial int WlanSetInterface(nint client, in Guid adapter, int option, int size, in int value, nint reserved);

  [LibraryImport("wlanapi.dll")]
  private static partial void WlanFreeMemory(nint memory);
}
