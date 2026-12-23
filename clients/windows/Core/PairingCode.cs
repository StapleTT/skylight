using System.Buffers.Binary;
using System.Security.Cryptography;
using System.Text;

namespace Skylight.Core;

/// <summary>The code shown while pairing, as described in the host's <c>src/browser/pairing.h</c>.</summary>
/// <remarks>
/// The host can work out the first four digits only if it holds the certificate this PC was shown. It learns the last four
/// only from the user, and has to send them back.
/// </remarks>
public sealed record PairingCode(string Check, string Proof) {
  /// <summary>Make a code. Fingerprint and random values are 64 uppercase hexadecimal digits.</summary>
  public static PairingCode Create(string fingerprint, string clientNonce, string hostNonce, string? proof = null) {
    var hash = SHA256.HashData(Encoding.UTF8.GetBytes($"skylight pairing {fingerprint} {clientNonce} {hostNonce}"));
    return new((BinaryPrimitives.ReadUInt32BigEndian(hash) % 10000).ToString("D4"), proof ?? RandomNumberGenerator.GetInt32(10000).ToString("D4"));
  }

  /// <summary>A random value to pair with.</summary>
  public static string RandomNonce() => Convert.ToHexString(RandomNumberGenerator.GetBytes(32));

  /// <summary>SHA-256 hash as uppercase hexadecimal digits.</summary>
  public static string Sha256(ReadOnlySpan<byte> data) => Convert.ToHexString(SHA256.HashData(data));

  public static bool IsHex256(string? text) => text is { Length: 64 } && text.All(c => c is >= '0' and <= '9' or >= 'A' and <= 'F');
}
