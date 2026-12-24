// NVENC through CUDA: encodes H.264 from one NV12 buffer in memory shared by Vulkan.
#include <ffnvcodec/dynlink_loader.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

struct sky_nvenc {
  CudaFunctions *cuda;
  NvencFunctions *loader;
  NV_ENCODE_API_FUNCTION_LIST api;
  CUcontext context;
  CUexternalMemory memory;
  void *session;
  NV_ENC_REGISTERED_PTR input;
  NV_ENC_OUTPUT_PTR output;
  uint32_t width, height, pitch, frame;
  int locked;
  NV_ENC_CONFIG config;
  NV_ENC_INITIALIZE_PARAMS init;
};

#define CHECK(call) \
  do { \
    int code = (int) (call); \
    if (code) { \
      fprintf(stderr, "nvenc: error %d at %s\n", code, #call); \
      goto fail; \
    } \
  } while (0)

// Also takes an encoder that opened only halfway, or NULL. An open session would hang the process at exit.
void sky_nvenc_close(struct sky_nvenc *e) {
  if (!e) {
    return;
  }
  if (e->session) {
    if (e->locked) {
      e->api.nvEncUnlockBitstream(e->session, e->output);
    }
    if (e->input) {
      e->api.nvEncUnregisterResource(e->session, e->input);
    }
    if (e->output) {
      e->api.nvEncDestroyBitstreamBuffer(e->session, e->output);
    }
    e->api.nvEncDestroyEncoder(e->session);
  }
  if (e->memory) {
    e->cuda->cuDestroyExternalMemory(e->memory);
  }
  if (e->context) {
    e->cuda->cuCtxDestroy(e->context);
  }
  nvenc_free_functions(&e->loader);
  cuda_free_functions(&e->cuda);
  free(e);
}

// `uuid` names the GPU that Vulkan uses. Takes over `fd`, an opaque Vulkan memory handle of `size` bytes.
// Returns NULL when this GPU, driver or picture size does not work with NVENC.
struct sky_nvenc *sky_nvenc_open(const uint8_t *uuid, int fd, uint64_t size, uint32_t width, uint32_t height, uint32_t pitch, uint32_t fps, uint32_t bitrate, int preset) {
  struct sky_nvenc *e = calloc(1, sizeof(*e));
  if (!e) {
    close(fd);
    return NULL;
  }
  e->width = width;
  e->height = height;
  e->pitch = pitch;
  CHECK(cuda_load_functions(&e->cuda, NULL));
  CHECK(nvenc_load_functions(&e->loader, NULL));

  CHECK(e->cuda->cuInit(0));
  int count, found = 0;
  CUdevice device;
  CHECK(e->cuda->cuDeviceGetCount(&count));
  for (int i = 0; i < count && !found; i++) {
    CUuuid candidate;
    CHECK(e->cuda->cuDeviceGet(&device, i));
    CHECK(e->cuda->cuDeviceGetUuid(&candidate, device));
    found = !memcmp(&candidate, uuid, sizeof(candidate));
  }
  if (!found) {
    fprintf(stderr, "nvenc: the GPU in use is not a CUDA device\n");
    goto fail;
  }
  CHECK(e->cuda->cuCtxCreate(&e->context, CU_CTX_SCHED_BLOCKING_SYNC, device));

  CUDA_EXTERNAL_MEMORY_HANDLE_DESC handle = {.type = CU_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_FD, .handle.fd = fd, .size = size};
  CUDA_EXTERNAL_MEMORY_BUFFER_DESC buffer = {.size = size};
  CUdeviceptr pointer;
  CHECK(e->cuda->cuImportExternalMemory(&e->memory, &handle));
  fd = -1;  // CUDA owns it now
  CHECK(e->cuda->cuExternalMemoryGetMappedBuffer(&pointer, e->memory, &buffer));

  e->api.version = NV_ENCODE_API_FUNCTION_LIST_VER;
  CHECK(e->loader->NvEncodeAPICreateInstance(&e->api));
  NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS open = {
    .version = NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER,
    .deviceType = NV_ENC_DEVICE_TYPE_CUDA,
    .device = e->context,
    .apiVersion = NVENCAPI_VERSION,
  };
  CHECK(e->api.nvEncOpenEncodeSessionEx(&open, &e->session));

  const GUID presets[] = {NV_ENC_PRESET_P1_GUID, NV_ENC_PRESET_P2_GUID, NV_ENC_PRESET_P3_GUID, NV_ENC_PRESET_P4_GUID, NV_ENC_PRESET_P5_GUID, NV_ENC_PRESET_P6_GUID, NV_ENC_PRESET_P7_GUID};
  const GUID guid = presets[preset < 0 ? 0 : preset > 6 ? 6 : preset];
  NV_ENC_PRESET_CONFIG preset_config = {.version = NV_ENC_PRESET_CONFIG_VER, .presetCfg = {.version = NV_ENC_CONFIG_VER}};
  CHECK(e->api.nvEncGetEncodePresetConfigEx(e->session, NV_ENC_CODEC_H264_GUID, guid, NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY, &preset_config));
  NV_ENC_CONFIG config = preset_config.presetCfg;
  config.profileGUID = NV_ENC_H264_PROFILE_HIGH_GUID;
  config.gopLength = NVENC_INFINITE_GOPLENGTH;
  config.frameIntervalP = 1;
  config.rcParams.rateControlMode = NV_ENC_PARAMS_RC_CBR;
  config.rcParams.zeroReorderDelay = 1;
  config.rcParams.averageBitRate = bitrate;
  config.rcParams.vbvBufferSize = bitrate / fps;
  config.rcParams.vbvInitialDelay = bitrate / fps;
  NV_ENC_CONFIG_H264 *h264 = &config.encodeCodecConfig.h264Config;
  h264->repeatSPSPPS = 1;
  h264->idrPeriod = NVENC_INFINITE_GOPLENGTH;
  h264->maxNumRefFrames = 1;
  h264->h264VUIParameters.bitstreamRestrictionFlag = 1;
  h264->h264VUIParameters.videoSignalTypePresentFlag = 1;
  h264->h264VUIParameters.videoFormat = NV_ENC_VUI_VIDEO_FORMAT_UNSPECIFIED;
  h264->h264VUIParameters.colourDescriptionPresentFlag = 1;
  h264->h264VUIParameters.colourPrimaries = NV_ENC_VUI_COLOR_PRIMARIES_BT709;
  h264->h264VUIParameters.transferCharacteristics = NV_ENC_VUI_TRANSFER_CHARACTERISTIC_BT709;
  h264->h264VUIParameters.colourMatrix = NV_ENC_VUI_MATRIX_COEFFS_BT709;

  NV_ENC_INITIALIZE_PARAMS init = {
    .version = NV_ENC_INITIALIZE_PARAMS_VER,
    .encodeGUID = NV_ENC_CODEC_H264_GUID,
    .presetGUID = guid,
    .tuningInfo = NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY,
    .encodeWidth = width,
    .encodeHeight = height,
    .darWidth = width,
    .darHeight = height,
    .frameRateNum = fps,
    .frameRateDen = 1,
    .enablePTD = 1,
    .encodeConfig = &config,
  };
  CHECK(e->api.nvEncInitializeEncoder(e->session, &init));
  e->config = config;
  e->init = init;
  e->init.encodeConfig = &e->config;

  NV_ENC_REGISTER_RESOURCE resource = {
    .version = NV_ENC_REGISTER_RESOURCE_VER,
    .resourceType = NV_ENC_INPUT_RESOURCE_TYPE_CUDADEVICEPTR,
    .width = width,
    .height = height,
    .pitch = pitch,
    .resourceToRegister = (void *) pointer,
    .bufferFormat = NV_ENC_BUFFER_FORMAT_NV12,
    .bufferUsage = NV_ENC_INPUT_IMAGE,
  };
  CHECK(e->api.nvEncRegisterResource(e->session, &resource));
  e->input = resource.registeredResource;
  NV_ENC_CREATE_BITSTREAM_BUFFER bitstream = {.version = NV_ENC_CREATE_BITSTREAM_BUFFER_VER};
  CHECK(e->api.nvEncCreateBitstreamBuffer(e->session, &bitstream));
  e->output = bitstream.bitstreamBuffer;
  return e;

fail:
  if (fd >= 0) {
    close(fd);
  }
  sky_nvenc_close(e);
  return NULL;
}

// Change the bitrate from the next frame on, without a key frame.
int sky_nvenc_set_bitrate(struct sky_nvenc *e, uint32_t bitrate) {
  e->config.rcParams.averageBitRate = bitrate;
  e->config.rcParams.vbvBufferSize = bitrate / e->init.frameRateNum;
  e->config.rcParams.vbvInitialDelay = bitrate / e->init.frameRateNum;
  NV_ENC_RECONFIGURE_PARAMS change = {.version = NV_ENC_RECONFIGURE_PARAMS_VER, .reInitEncodeParams = e->init};
  CHECK(e->api.nvEncReconfigureEncoder(e->session, &change));
  return 0;

fail:
  return -1;
}

// Encode the buffer's current contents. The data stays valid until the next call.
int sky_nvenc_encode(struct sky_nvenc *e, int idr, const void **data, size_t *length) {
  if (e->locked) {
    e->locked = 0;
    CHECK(e->api.nvEncUnlockBitstream(e->session, e->output));
  }
  NV_ENC_MAP_INPUT_RESOURCE map = {.version = NV_ENC_MAP_INPUT_RESOURCE_VER, .registeredResource = e->input};
  CHECK(e->api.nvEncMapInputResource(e->session, &map));
  NV_ENC_PIC_PARAMS picture = {
    .version = NV_ENC_PIC_PARAMS_VER,
    .inputWidth = e->width,
    .inputHeight = e->height,
    .inputPitch = e->pitch,
    .encodePicFlags = idr ? NV_ENC_PIC_FLAG_FORCEIDR | NV_ENC_PIC_FLAG_OUTPUT_SPSPPS : 0,
    .frameIdx = e->frame,
    .inputTimeStamp = e->frame,
    .inputBuffer = map.mappedResource,
    .outputBitstream = e->output,
    .bufferFmt = map.mappedBufferFmt,
    .pictureStruct = NV_ENC_PIC_STRUCT_FRAME,
  };
  e->frame++;
  CHECK(e->api.nvEncEncodePicture(e->session, &picture));
  NV_ENC_LOCK_BITSTREAM lock = {.version = NV_ENC_LOCK_BITSTREAM_VER, .outputBitstream = e->output};
  CHECK(e->api.nvEncLockBitstream(e->session, &lock));
  e->locked = 1;
  *data = lock.bitstreamBufferPtr;
  *length = lock.bitstreamSizeInBytes;
  CHECK(e->api.nvEncUnmapInputResource(e->session, map.mappedResource));
  return 0;

fail:
  return -1;
}

