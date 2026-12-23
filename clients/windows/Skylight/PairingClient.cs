using System.Net;
using System.Net.Http.Json;
using System.Net.Sockets;
using System.Net.WebSockets;
using System.Text;
using Skylight.Core;

namespace Skylight;

/// <summary>A failure with a text for the user.</summary>
internal sealed class ProblemException(string message) : Exception(message);

/// <summary>Pairs this PC with a host: shows a code, then waits until the user enters it in the host's web UI.</summary>
internal static class PairingClient {
  public sealed record Result(string Name, string Fingerprint, string Token);

  private sealed record Answer(string? pairing_id, string? nonce, string? name, string? state, string? proof, string? token);

  public static async Task<Result> PairAsync(HostAddress address, Action<PairingCode> onCode, CancellationToken cancel) {
    var trust = new HostTrust(null);
    using var client = new HttpClient(new SocketsHttpHandler { UseProxy = false, SslOptions = { RemoteCertificateValidationCallback = trust.Check } }) { Timeout = TimeSpan.FromSeconds(8) };

    var nonce = PairingCode.RandomNonce();
    var started = await AskAsync(client, address, new { name = Environment.MachineName, commitment = PairingCode.Sha256(Encoding.UTF8.GetBytes(nonce)) }, cancel);
    if (started.pairing_id == null || !PairingCode.IsHex256(started.nonce) || trust.Fingerprint is not { } fingerprint) {
      throw new ProblemException("This host gave an answer that skylight doesn't understand.");
    }
    var code = PairingCode.Create(fingerprint, nonce, started.nonce!);
    var shown = false;
    for (var failures = 0;;) {
      Answer answer;
      try {
        answer = await AskAsync(client, address, new { started.pairing_id, nonce }, cancel);
        failures = 0;
      } catch (Exception e) when (e is HttpRequestException or TaskCanceledException && !cancel.IsCancellationRequested && failures < 3 && !trust.SawAnother) {
        failures++;  // a short network hiccup
        await Task.Delay(1000, cancel);
        continue;
      }
      switch (answer.state) {
        case "waiting":
          if (!shown) onCode(code);
          shown = true;
          await Task.Delay(1000, cancel);
          break;
        case "paired":
          // Only the host the user typed the code into knows these digits.
          if (!shown || answer.proof != code.Proof || !PairingCode.IsHex256(answer.token)) {
            throw new ProblemException("This host could not prove that you entered the code there. Something may be intercepting the connection.");
          }
          return new(started.name ?? address.Host, fingerprint, answer.token!);
        default:
          throw new ProblemException("The host did not accept the code. Check it and try again.");
      }
    }
  }

  private static async Task<Answer> AskAsync(HttpClient client, HostAddress address, object body, CancellationToken cancel) {
    using var response = await client.PostAsJsonAsync($"https://{address.Authority}/api/browser/pair", body, cancel);
    return response.StatusCode switch {
      HttpStatusCode.OK => await response.Content.ReadFromJsonAsync<Answer>(cancel) ?? throw new ProblemException("This host gave an answer that skylight doesn't understand."),
      HttpStatusCode.Forbidden => throw new ProblemException("The host does not accept connections from this network."),
      _ => throw new ProblemException("This host can't pair right now. Make sure it runs an up-to-date skylight, then try again."),
    };
  }

  /// <summary>Explain an error to the user.</summary>
  public static string Explain(Exception error) {
    if (error is ProblemException) return error.Message;
    for (var e = error; e != null; e = e.InnerException) {
      switch (e) {
        case SocketException { SocketErrorCode: SocketError.HostNotFound or SocketError.NoData }: return "No host with that address was found.";
        case SocketException { SocketErrorCode: SocketError.NetworkUnreachable or SocketError.NetworkDown }: return "This PC is not connected to a network.";
        case SocketException or OperationCanceledException: return "The host doesn't answer. Check that it is on and running skylight.";
        case WebSocketException { WebSocketErrorCode: WebSocketError.ConnectionClosedPrematurely }: return "The connection was lost.";
      }
    }
    return error.Message;
  }
}
