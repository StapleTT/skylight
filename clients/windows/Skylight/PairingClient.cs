using System.Net;
using System.Net.Http.Json;
using System.Net.Quic;
using System.Net.Sockets;
using System.Security.Authentication;
using System.Text.Json;
using Skylight.Core;

namespace Skylight;

/// <summary>A failure with a text for the user.</summary>
internal sealed class ProblemException(string message) : Exception(message);

/// <summary>Pairs this PC with a host: the host shows a code, and the user enters it here.</summary>
/// <remarks>From the first request on, only the certificate that the host showed then is accepted.</remarks>
internal sealed class PairingClient(HostAddress address) : IDisposable {
  public sealed record Result(string Fingerprint, string Token, string? Name);

  internal const string Nonsense = "This host gave an answer that skylight doesn't understand. Make sure it runs an up-to-date skylight.";

  private readonly HostTrust trust = new(null);
  private HttpClient Requests => field ??= Client(trust);

  private sealed record Answer(string? error, string? secret, string? name);

  /// <summary>A client for the host's HTTPS port.</summary>
  public static HttpClient Client(HostTrust trust) =>
    new(new SocketsHttpHandler { UseProxy = false, AllowAutoRedirect = false, SslOptions = { RemoteCertificateValidationCallback = trust.Check } }) { Timeout = TimeSpan.FromSeconds(8) };

  /// <summary>Make the host show a new code.</summary>
  public Task ShowCodeAsync(CancellationToken cancel) => AskAsync("code", new { }, cancel);

  /// <summary>Pair with the code that the host shows.</summary>
  public async Task<Result> PairAsync(string code, CancellationToken cancel) {
    var answer = await AskAsync("devices", new { code, name = Environment.MachineName }, cancel);
    return answer?.secret is { Length: > 0 } secret && trust.Fingerprint is { } fingerprint ? new(fingerprint, secret, answer.name) : throw new ProblemException(Nonsense);
  }

  private async Task<Answer?> AskAsync(string what, object body, CancellationToken cancel) {
    using var response = await Requests.PostAsJsonAsync($"https://{address.Authority}/api/{what}", body, cancel);
    if (response.StatusCode == HttpStatusCode.NoContent) return null;
    Answer? answer;
    try {
      answer = await response.Content.ReadFromJsonAsync<Answer>(cancel);
    } catch (Exception e) when (e is JsonException or NotSupportedException) {
      throw new ProblemException(Nonsense);
    }
    return response.IsSuccessStatusCode ? answer : throw new ProblemException(answer?.error ?? Nonsense);
  }

  public void Dispose() => Requests.Dispose();

  /// <summary>Explain an error to the user.</summary>
  public static string Explain(Exception error) {
    for (var e = error; e != null; e = e.InnerException) {
      switch (e) {
        case ProblemException: return e.Message;
        case QuicException { QuicError: QuicError.ConnectionTimeout or QuicError.ConnectionRefused }: return "The host answers, but its stream doesn't. A firewall may be blocking UDP.";
        case QuicException: return "The connection was lost.";
        case AuthenticationException: return "The host's certificate for the stream is not the one it announced.";
        case SocketException { SocketErrorCode: SocketError.HostNotFound or SocketError.NoData }: return "No host with that address was found.";
        case SocketException { SocketErrorCode: SocketError.NetworkUnreachable or SocketError.NetworkDown }: return "This PC is not connected to a network.";
        case SocketException or OperationCanceledException: return "The host doesn't answer. Check that it is on and running skylight.";
      }
    }
    return error.Message;
  }
}
