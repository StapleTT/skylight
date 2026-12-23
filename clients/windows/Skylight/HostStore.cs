using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using Skylight.Core;
using Windows.Win32;
using Windows.Win32.Security.Cryptography;

namespace Skylight;

/// <summary>Keeps the saved hosts and the settings in files.</summary>
internal sealed class HostStore {
  private readonly string hosts, settings;
  public HostList List { get; }
  public Settings Settings { get; set; }

  public HostStore(string folder) {
    (hosts, settings) = (Path.Combine(folder, "hosts.json"), Path.Combine(folder, "settings.json"));
    List = Read(hosts, HostList.Parse) ?? new();
    Settings = Read(settings, Settings.Parse) ?? new();
  }

  private static T? Read<T>(string file, Func<string, T> parse) where T : class {
    try {
      return File.Exists(file) ? parse(File.ReadAllText(file)) : null;
    } catch (JsonException e) {
      Log.Write($"{file} is damaged: {e.Message}");
      File.Move(file, file + ".damaged", true);  // the next change would overwrite it
      return null;
    }
  }

  /// <summary>Folder for this Windows user.</summary>
  public static string UserFolder => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "skylight");

  public void Write() {
    Directory.CreateDirectory(Path.GetDirectoryName(hosts)!);
    foreach (var (file, text) in new[] { (hosts, List.ToJson()), (settings, Settings.ToJson()) }) {
      // A crash or power cut leaves either the old or the new version.
      File.WriteAllText(file + ".new", text);
      File.Move(file + ".new", file, true);
    }
  }

  /// <summary>Encrypt a token, so only this Windows user can read it.</summary>
  public static string Protect(string token) => System.Convert.ToBase64String(Convert(Encoding.UTF8.GetBytes(token), true));

  /// <summary>Decrypt a token. Returns null when it cannot be read, for example because the file came from another PC.</summary>
  public static string? Unprotect(string? token) {
    try {
      return token == null ? null : Encoding.UTF8.GetString(Convert(System.Convert.FromBase64String(token), false));
    } catch (Exception e) when (e is CryptographicException or FormatException) {
      Log.Write($"cannot read a token: {e.Message}");
      return null;
    }
  }

  private static unsafe byte[] Convert(byte[] data, bool protect) {
    fixed (byte* start = data) {
      var input = new CRYPT_INTEGER_BLOB { cbData = (uint)data.Length, pbData = start };
      CRYPT_INTEGER_BLOB output;
      var done = protect
        ? PInvoke.CryptProtectData(&input, null, null, null, null, PInvoke.CRYPTPROTECT_UI_FORBIDDEN, &output)
        : PInvoke.CryptUnprotectData(&input, null, null, null, null, PInvoke.CRYPTPROTECT_UI_FORBIDDEN, &output);
      if (!done) throw new CryptographicException(System.Runtime.InteropServices.Marshal.GetLastPInvokeError());
      try {
        return new ReadOnlySpan<byte>(output.pbData, (int)output.cbData).ToArray();
      } finally {
        PInvoke.LocalFree(new(output.pbData));
      }
    }
  }
}
