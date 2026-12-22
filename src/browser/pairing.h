/**
 * @file src/browser/pairing.h
 * @brief Declarations for pairing native clients with a code instead of the web UI's sign-in.
 *
 * The client shows an eight-digit code that the user types into the host's web UI. It has two halves:
 *
 * - The check half is derived from the certificate the client was shown and a random value from each side. The host
 *   derives it from its own certificate, so it only matches when nobody sits between the two. The client commits to its
 *   random value before it sees the host's, so neither half can be searched for.
 * - The proof half is a secret of the client. The host learns it only from the user, and sends it back once the check half
 *   matched. That tells the client that its user approved it, on this very host.
 *
 * An impostor gets one guess in 10,000 per code. The client then holds a random token that starts streams and nothing else.
 */
#pragma once

// standard includes
#include <chrono>
#include <cstddef>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

// local includes
#include "src/nvhttp.h"

namespace browser::pairing {
  /**
   * @brief Digits in a code: four to check, then four as proof.
   */
  constexpr std::size_t CODE_SIZE = 8;

  /**
   * @brief Most requests that may wait at once.
   */
  constexpr std::size_t MAX_WAITING = 8;

  /**
   * @brief How long a request lives after the client last asked about it.
   */
  constexpr auto TIMEOUT = std::chrono::seconds {15};

  /**
   * @brief Clock for request lifetimes.
   */
  using clock_t = std::chrono::steady_clock;

  /**
   * @brief Answer to a new request.
   */
  struct started_t {
    std::string id;  ///< Request identifier.
    std::string nonce;  ///< Host's random value, as 64 uppercase hexadecimal digits.
  };

  /**
   * @brief Where a request stands.
   */
  enum class state_e {
    waiting,  ///< The user has not entered the code yet.
    denied,  ///< Wrong code, cancelled, timed out or unknown.
    paired,  ///< The user entered the right code.
  };

  /**
   * @brief Answer to a client asking about its request.
   */
  struct answer_t {
    state_e state = state_e::denied;  ///< Where the request stands.
    std::string proof;  ///< Proof half of the code, once paired.
    std::string token;  ///< Token that starts streams, once paired.
  };

  /**
   * @brief Hash text with SHA-256.
   *
   * @param text Text to hash.
   * @return 64 uppercase hexadecimal digits.
   */
  std::string sha256(std::string_view text);

  /**
   * @brief Derive the check half of a code.
   *
   * @param fingerprint SHA-256 fingerprint of the host's certificate, as 64 uppercase hexadecimal digits.
   * @param client_nonce Client's random value, in the same form.
   * @param host_nonce Host's random value, in the same form.
   * @return Four digits.
   */
  std::string check_digits(std::string_view fingerprint, std::string_view client_nonce, std::string_view host_nonce);

  /**
   * @brief Start a request. It shows up for approval once the client reveals its random value.
   *
   * @param name Client's name for itself.
   * @param address Client's network address.
   * @param commitment SHA-256 hash of the client's random value.
   * @param now Current time.
   * @return Request, or nothing when the input is malformed or too many are waiting.
   */
  std::optional<started_t> start(std::string name, std::string address, std::string commitment, clock_t::time_point now = clock_t::now());

  /**
   * @brief Reveal the client's random value, and ask where the request stands.
   *
   * @param id Request identifier.
   * @param nonce Client's random value, which only it knows.
   * @param now Current time.
   * @return Where the request stands.
   */
  answer_t ask(std::string_view id, std::string_view nonce, clock_t::time_point now = clock_t::now());

  /**
   * @brief List the requests that wait for a code.
   *
   * @param now Current time.
   * @return Requests, oldest first.
   */
  std::vector<nvhttp::pending_pairing_t> waiting(clock_t::time_point now = clock_t::now());

  /**
   * @brief Enter the code for a request. A wrong one ends the request.
   *
   * @param id Request identifier.
   * @param code Code the user typed.
   * @param name Name to save the client under.
   * @param fingerprint SHA-256 fingerprint of the host's certificate, as 64 uppercase hexadecimal digits.
   * @return Whether the client is paired now.
   */
  bool approve(std::string_view id, std::string_view code, const std::string &name, std::string_view fingerprint);

  /**
   * @brief Refuse a request.
   *
   * @param id Request identifier.
   * @return Whether it was waiting.
   */
  bool cancel(std::string_view id);

  /**
   * @brief Fingerprint a certificate.
   *
   * @param pem PEM-encoded certificate.
   * @return SHA-256 fingerprint as 64 uppercase hexadecimal digits, or an empty string for an invalid certificate.
   */
  std::string fingerprint(std::string_view pem);
}  // namespace browser::pairing
