/**
 * @file tests/unit/browser/test_pairing.cpp
 * @brief Test src/browser/pairing.*
 */

// test includes
#include "../../certificate_test_utils.h"
#include "../../tests_common.h"

// standard includes
#include <filesystem>
#include <fstream>
#include <string>

// local includes
#include <src/browser/pairing.h>
#include <src/config.h>
#include <src/nvhttp.h>

namespace pairing = browser::pairing;
using namespace std::literals;

namespace {
  const std::string FINGERPRINT(64, 'A');  ///< Host certificate the client was shown.
  const std::string NONCE(64, 'B');  ///< Client's random value.
}  // namespace

/**
 * @brief Keep paired clients out of the user's state, and leave no requests behind.
 */
class BrowserPairingTest: public BaseTest {
protected:
  void SetUp() override {
    BaseTest::SetUp();
    original_state_file = config::nvhttp.file_state;
    original_fresh_state = config::skylight.flags[config::flag::FRESH_STATE];
    config::nvhttp.file_state = (std::filesystem::path {SKYLIGHT_TEST_BIN_DIR} / "browser_pairing_state.json").string();
    config::skylight.flags[config::flag::FRESH_STATE] = false;
    std::filesystem::remove(config::nvhttp.file_state);
    nvhttp::test_support::reset_client_state();
  }

  void TearDown() override {
    pairing::waiting(pairing::clock_t::time_point::max());
    nvhttp::test_support::reset_client_state();
    std::filesystem::remove(config::nvhttp.file_state);
    config::nvhttp.file_state = original_state_file;
    config::skylight.flags[config::flag::FRESH_STATE] = original_fresh_state;
    BaseTest::TearDown();
  }

  /**
   * @brief Start a request and reveal the client's random value.
   *
   * @return Request.
   */
  static pairing::started_t ask_to_pair() {
    const auto started = pairing::start("MacBook", "192.0.2.7", pairing::sha256(NONCE));
    EXPECT_TRUE(started);
    EXPECT_EQ(pairing::ask(started->id, NONCE).state, pairing::state_e::waiting);
    return *started;
  }

  std::string original_state_file;  ///< State file restored after each test.
  bool original_fresh_state = false;  ///< Fresh-state flag restored after each test.
};

TEST_F(BrowserPairingTest, CheckDigitsMatchTheMacClient) {
  // The same values are in clients/macos/Tests/SkylightCoreTests/PairingTests.swift.
  EXPECT_EQ(pairing::check_digits(std::string(64, 'A'), std::string(64, 'B'), std::string(64, 'C')), "2133");
  EXPECT_EQ(pairing::sha256("abc"), "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD");
}

TEST_F(BrowserPairingTest, RightCodeGivesATokenThatSurvivesARestart) {
  const auto started = ask_to_pair();
  const auto waiting = pairing::waiting();
  ASSERT_EQ(waiting.size(), 1);
  EXPECT_EQ(waiting.front().id, started.id);
  EXPECT_EQ(waiting.front().name, "MacBook");
  EXPECT_EQ(waiting.front().address, "192.0.2.7");

  EXPECT_TRUE(pairing::approve(started.id, pairing::check_digits(FINGERPRINT, NONCE, started.nonce) + "0427", "Laptop", FINGERPRINT));
  EXPECT_TRUE(pairing::waiting().empty());
  EXPECT_FALSE(pairing::approve(started.id, pairing::check_digits(FINGERPRINT, NONCE, started.nonce) + "0427", "Laptop", FINGERPRINT));
  const auto answer = pairing::ask(started.id, NONCE);
  ASSERT_EQ(answer.state, pairing::state_e::paired);
  EXPECT_EQ(answer.proof, "0427");
  EXPECT_EQ(answer.token.size(), 64);
  EXPECT_EQ(pairing::ask(started.id, std::string(64, 'D')).token, "");

  nvhttp::test_support::reset_client_state();
  nvhttp::test_support::reload_client_state();
  const auto uuid = nvhttp::authorize_token(pairing::sha256(answer.token));
  ASSERT_FALSE(uuid.empty());
  EXPECT_EQ(nvhttp::get_all_clients().front()["name"], "Laptop");
  EXPECT_TRUE(nvhttp::authorize_token(answer.token).empty());
  EXPECT_TRUE(nvhttp::authorize_token("").empty());

  ASSERT_TRUE(nvhttp::set_client_enabled(uuid, false));
  EXPECT_TRUE(nvhttp::authorize_token(pairing::sha256(answer.token)).empty());
  ASSERT_TRUE(nvhttp::set_client_enabled(uuid, true));
  ASSERT_TRUE(nvhttp::unpair_client(uuid));
  EXPECT_TRUE(nvhttp::authorize_token(pairing::sha256(answer.token)).empty());
}

TEST_F(BrowserPairingTest, WrongCodeOrAnotherCertificateEndsTheRequest) {
  const auto wrong = ask_to_pair();
  const auto digits = pairing::check_digits(FINGERPRINT, NONCE, wrong.nonce);
  EXPECT_FALSE(pairing::approve(wrong.id, (digits == "0000" ? "0001" : "0000") + "0427"s, "Laptop", FINGERPRINT));
  EXPECT_FALSE(pairing::approve(wrong.id, digits + "0427", "Laptop", FINGERPRINT));
  EXPECT_EQ(pairing::ask(wrong.id, NONCE).state, pairing::state_e::denied);
  EXPECT_TRUE(pairing::ask(wrong.id, NONCE).proof.empty());

  const auto short_code = ask_to_pair();
  EXPECT_FALSE(pairing::approve(short_code.id, pairing::check_digits(FINGERPRINT, NONCE, short_code.nonce), "Laptop", FINGERPRINT));

  // An impostor shows the client its own certificate, so the client's digits come from that one.
  const auto intercepted = ask_to_pair();
  const auto seen = pairing::check_digits(std::string(64, 'E'), NONCE, intercepted.nonce);
  if (seen != pairing::check_digits(FINGERPRINT, NONCE, intercepted.nonce)) {
    EXPECT_FALSE(pairing::approve(intercepted.id, seen + "0427", "Laptop", FINGERPRINT));
  }
  const auto no_certificate = ask_to_pair();
  EXPECT_FALSE(pairing::approve(no_certificate.id, pairing::check_digits("", NONCE, no_certificate.nonce) + "0427", "Laptop", ""));
  EXPECT_TRUE(nvhttp::get_all_clients().empty());
}

TEST_F(BrowserPairingTest, RequestsNeedTheCommittedValueAndTimeOut) {
  const auto now = pairing::clock_t::now();
  EXPECT_FALSE(pairing::start("", "", pairing::sha256(NONCE), now));
  EXPECT_FALSE(pairing::start("MacBook", "", "abc", now));

  const auto started = pairing::start("MacBook", "", pairing::sha256(NONCE), now);
  ASSERT_TRUE(started);
  EXPECT_TRUE(pairing::waiting(now).empty());
  EXPECT_EQ(pairing::ask(started->id, std::string(64, 'D'), now).state, pairing::state_e::denied);
  EXPECT_EQ(pairing::ask(started->id, "", now).state, pairing::state_e::denied);
  EXPECT_FALSE(pairing::approve(started->id, "00000000", "Laptop", FINGERPRINT));

  EXPECT_EQ(pairing::ask(started->id, NONCE, now + 10s).state, pairing::state_e::waiting);
  EXPECT_EQ(pairing::waiting(now + 20s).size(), 1);
  EXPECT_TRUE(pairing::waiting(now + 40s).empty());
  EXPECT_EQ(pairing::ask(started->id, NONCE, now + 40s).state, pairing::state_e::denied);
}

TEST_F(BrowserPairingTest, LimitsAndCancelsRequests) {
  const auto started = ask_to_pair();
  for (std::size_t i = 1; i < pairing::MAX_WAITING; ++i) {
    EXPECT_TRUE(pairing::start("MacBook", "", pairing::sha256(NONCE)));
  }
  EXPECT_FALSE(pairing::start("MacBook", "", pairing::sha256(NONCE)));
  EXPECT_TRUE(pairing::cancel(started.id));
  EXPECT_FALSE(pairing::cancel(started.id));
  EXPECT_EQ(pairing::ask(started.id, NONCE).state, pairing::state_e::denied);
}

TEST_F(BrowserPairingTest, FingerprintsCertificates) {
  const auto credentials = test_utils::certificates::generate_ca_credentials();
  EXPECT_EQ(pairing::fingerprint(credentials.x509).size(), 64);
  EXPECT_NE(pairing::fingerprint(credentials.x509), pairing::fingerprint(test_utils::certificates::generate_ca_credentials().x509));
  EXPECT_TRUE(pairing::fingerprint("not a certificate").empty());
}
