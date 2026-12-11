/**
 * @file src/nvenc/nvenc_utils.h
 * @brief Declarations for NVENC utilities.
 */
#pragma once

// plafform includes
#ifdef _WIN32
  #include <dxgiformat.h>
#endif

// local includes
#include "nvenc_colorspace.h"
#include "nvenc_sdk.h"
#include "src/platform/common.h"
#include "src/video_colorspace.h"

namespace NVENC_NAMESPACE {

#ifdef _WIN32
  /**
   * @brief Convert an NVENC buffer format to the matching DXGI format.
   *
   * @param format Pixel, audio, or protocol format being converted.
   * @return DXGI texture format that matches the NVENC buffer format.
   */
  DXGI_FORMAT dxgi_format_from_nvenc_format(NV_ENC_BUFFER_FORMAT format);
#endif

  /**
   * @brief Convert a skylight pixel format to the matching NVENC buffer format.
   *
   * @param format Pixel, audio, or protocol format being converted.
   * @return NVENC buffer format compatible with the skylight pixel format.
   */
  NV_ENC_BUFFER_FORMAT nvenc_format_from_skylight_format(platf::pix_fmt_e format);

  /**
   * @brief Convert skylight colorspace metadata to NVENC VUI metadata.
   *
   * @param skylight_colorspace skylight colorspace.
   * @return NVENC colorspace and VUI fields for the skylight metadata.
   */
  nvenc_colorspace_t nvenc_colorspace_from_skylight_colorspace(const video::skylight_colorspace_t &skylight_colorspace);

}  // namespace NVENC_NAMESPACE
