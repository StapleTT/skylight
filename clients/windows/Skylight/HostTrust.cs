using System.Net.Security;
using System.Security.Cryptography;
using System.Security.Cryptography.X509Certificates;

namespace Skylight;

/// <summary>Accepts exactly one certificate: the host's own, which no authority signed.</summary>
/// <param name="fingerprint">Certificate to accept, or null for the first one seen.</param>
internal sealed class HostTrust(string? fingerprint) {
  /// <summary>Certificate in use, once connected.</summary>
  public string? Fingerprint { get; private set; } = fingerprint;

  /// <summary>Whether the host showed another certificate.</summary>
  public bool SawAnother { get; private set; }

  /// <summary>Decide on a connection. Nothing is sent to the host before this.</summary>
  public bool Check(object sender, X509Certificate? certificate, X509Chain? chain, SslPolicyErrors errors) {
    if (certificate == null) return false;
    var shown = Convert.ToHexString(SHA256.HashData(certificate.GetRawCertData()));
    lock (this) {
      Fingerprint ??= shown;
      if (shown == Fingerprint) return true;
      SawAnother = true;
      return false;
    }
  }
}
