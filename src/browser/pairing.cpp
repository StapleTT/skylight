/**
 * @file src/browser/pairing.cpp
 * @brief Definitions for pairing native clients with a code instead of the web UI's sign-in.
 */
// standard includes
#include <algorithm>
#include <array>
#include <cstdint>
#include <format>
#include <mutex>
#include <span>
#include <utility>

// lib includes
#include <openssl/x509.h>

// local includes
#include "pairing.h"
#include "src/crypto.h"
#include "src/logging.h"

using namespace std::literals;

namespace browser::pairing {
  namespace {
    /**
     * @brief One client asking to be paired.
     */
    struct entry_t {
      std::string id;  ///< Request identifier.
      std::string name;  ///< Client's name for itself.
      std::string address;  ///< Client's network address.
      std::string commitment;  ///< Hash of the client's random value.
      std::string client_nonce;  ///< Client's random value, empty until revealed.
      std::string host_nonce;  ///< Host's random value.
      clock_t::time_point seen;  ///< When the client last asked.
      answer_t answer {.state = state_e::waiting};  ///< Where the request stands.
    };

    std::mutex mutex;  ///< Guards `entries`.
    std::vector<entry_t> entries;  ///< Requests, oldest first.

    /**
     * @brief Format bytes as uppercase hexadecimal digits.
     *
     * @param bytes Bytes.
     * @return Two digits per byte.
     */
    std::string hex(std::span<const std::uint8_t> bytes) {
      std::string out;
      out.reserve(bytes.size() * 2);
      for (const auto byte : bytes) {
        out += std::format("{:02X}", byte);
      }
      return out;
    }

    /**
     * @brief Make a random value.
     *
     * @return 64 uppercase hexadecimal digits.
     */
    std::string random_hex() {
      const auto bytes = crypto::rand(32);
      return hex({reinterpret_cast<const std::uint8_t *>(bytes.data()), bytes.size()});
    }

    /**
     * @brief Check for the one form hashes and random values have.
     *
     * @param text Text to check.
     * @return Whether it is 64 uppercase hexadecimal digits.
     */
    bool is_hex256(std::string_view text) {
      return text.size() == 64 && text.find_first_not_of("0123456789ABCDEF"sv) == std::string_view::npos;
    }

    /**
     * @brief Drop requests whose client stopped asking. `mutex` must be held.
     *
     * @param now Current time.
     */
    void expire(clock_t::time_point now) {
      std::erase_if(entries, [now](const entry_t &entry) {
        return now - entry.seen > TIMEOUT;
      });
    }

    /**
     * @brief Find a request that waits for a code. `mutex` must be held.
     *
     * @param id Request identifier.
     * @return Request, or the end of `entries`.
     */
    auto find_waiting(std::string_view id) {
      return std::ranges::find_if(entries, [id](const entry_t &entry) {
        return entry.id == id && !entry.client_nonce.empty() && entry.answer.state == state_e::waiting;
      });
    }
  }  // namespace

  std::string sha256(std::string_view text) {
    return hex(crypto::hash(text));
  }

  std::string check_digits(std::string_view fingerprint, std::string_view client_nonce, std::string_view host_nonce) {
    const auto hash = crypto::hash(std::format("skylight pairing {} {} {}", fingerprint, client_nonce, host_nonce));
    const auto number = std::uint32_t {hash[0]} << 24 | std::uint32_t {hash[1]} << 16 | std::uint32_t {hash[2]} << 8 | hash[3];
    return std::format("{:04}", number % 10000);
  }

  std::optional<started_t> start(std::string name, std::string address, std::string commitment, clock_t::time_point now) {
    if (!nvhttp::is_valid_pairing_name(name) || !is_hex256(commitment)) {
      return std::nullopt;
    }
    std::scoped_lock lock {mutex};
    expire(now);
    if (entries.size() >= MAX_WAITING) {
      return std::nullopt;
    }
    const auto &entry = entries.emplace_back(entry_t {
      .id = crypto::rand_alphabet(nvhttp::PAIRING_ID_SIZE, "0123456789abcdef"sv),
      .name = std::move(name),
      .address = std::move(address),
      .commitment = std::move(commitment),
      .client_nonce = {},
      .host_nonce = random_hex(),
      .seen = now,
    });
    return started_t {entry.id, entry.host_nonce};
  }

  answer_t ask(std::string_view id, std::string_view nonce, clock_t::time_point now) {
    std::scoped_lock lock {mutex};
    expire(now);
    const auto entry = std::ranges::find(entries, id, &entry_t::id);
    if (entry == entries.end() || !is_hex256(nonce) || sha256(nonce) != entry->commitment) {
      return {};
    }
    entry->client_nonce = nonce;
    entry->seen = now;
    // Kept until it times out, so a client that missed the answer can ask again.
    return entry->answer;
  }

  std::vector<nvhttp::pending_pairing_t> waiting(clock_t::time_point now) {
    std::scoped_lock lock {mutex};
    expire(now);
    std::vector<nvhttp::pending_pairing_t> out;
    for (const auto &entry : entries) {
      if (!entry.client_nonce.empty() && entry.answer.state == state_e::waiting) {
        out.push_back({entry.id, entry.name, entry.address});
      }
    }
    return out;
  }

  bool approve(std::string_view id, std::string_view code, const std::string &name, std::string_view fingerprint) {
    std::scoped_lock lock {mutex};
    const auto entry = find_waiting(id);
    if (entry == entries.end()) {
      return false;
    }
    entry->answer.state = state_e::denied;
    if (code.size() != CODE_SIZE || !is_hex256(fingerprint) || code.substr(0, 4) != check_digits(fingerprint, entry->client_nonce, entry->host_nonce)) {
      BOOST_LOG(warning) << "Pairing with ["sv << entry->address << "] refused: wrong code"sv;
      return false;
    }
    auto token = random_hex();
    nvhttp::add_token_client(name, sha256(token));
    entry->answer = {state_e::paired, std::string {code.substr(4)}, std::move(token)};
    BOOST_LOG(info) << "Paired with ["sv << entry->address << ']';
    return true;
  }

  bool cancel(std::string_view id) {
    std::scoped_lock lock {mutex};
    const auto entry = find_waiting(id);
    if (entry == entries.end()) {
      return false;
    }
    entry->answer.state = state_e::denied;
    return true;
  }

  std::string fingerprint(std::string_view pem) {
    const auto certificate = crypto::x509(pem);
    std::array<std::uint8_t, 32> digest;
    if (!certificate || X509_digest(certificate.get(), EVP_sha256(), digest.data(), nullptr) != 1) {
      return {};
    }
    return hex(digest);
  }
}  // namespace browser::pairing
