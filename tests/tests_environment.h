/**
 * @file tests/tests_environment.h
 * @brief Declarations for skylightEnvironment.
 */
#pragma once

// test includes
#include "tests_common.h"

struct skylightEnvironment: testing::Environment {
  void SetUp() override {
    mail::man = std::make_shared<safe::mail_raw_t>();
    deinit_log = logging::init(0, "test_skylight.log");
  }

  void TearDown() override {
    deinit_log = {};
    mail::man = {};
  }

  std::unique_ptr<logging::deinit_t> deinit_log;
};
