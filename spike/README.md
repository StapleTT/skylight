# Capture and encode spike

Can a small Rust host capture Hyprland and encode H.264 on the GPU fast enough for 2940x1846 at 60 fps? Yes.

The path is `ext-image-copy-capture-v1` into DMA-BUFs, a Vulkan compute shader to NV12, then one of two encoders. No
pixels pass through the CPU.

## Results

RTX 5070 Ti, driver 620.85.02, Hyprland 0.57.2, 2026-12-23. H.264 High, 50 Mbps CBR with a one-frame buffer. The test
page scrolls on every frame. Times are in ms, from the test app's `wl_surface.commit` to the finished bitstream in CPU
memory.

| GPU | Encoder | Convert + encode, median | Commit to bitstream, median | p95 | Luma PSNR | Bitrate used |
|---|---|---|---|---|---|---|
| idle | NVENC P1 | 3.5 | 4.6 | 4.9 | 54.5 dB | 26.5 Mbps |
| idle | Vulkan level 0 | 5.2 | 6.4 | 7.3 | 56.6 dB | 29.3 Mbps |
| idle | Vulkan level 6 | 7.7 | 9.0 | 12.8 | 56.9 dB | 28.4 Mbps |
| 99-100% busy, NVENC ran first | NVENC P1 | 6.5 | 10.6 | 14.8 | | |
| 99-100% busy, NVENC ran first | Vulkan level 0 | 7.0 | 9.0 | 10.6 | | |
| 99-100% busy, Vulkan ran first | Vulkan level 0 | 7.2 | 9.8 | 14.6 | | |
| 99-100% busy, Vulkan ran first | NVENC P1 | 6.8 | 8.7 | 10.2 | | |

Under load whichever encoder ran first did worse, so the two are tied there. Idle runs are 240 frames each, loaded runs
300, one run per row. The load was a Vulkan denoising filter, not a game.

After a one-second warm-up no run had a torn, unreadable, skipped or out-of-order frame. A few frames per run were
captured twice.

These times cover the host only. The fork's "about 15 ms" was measured on the client and includes network, decoding and
display, so the two numbers cannot be compared directly.

## Decision

Use NVENC where it works and fall back to Vulkan Video everywhere else (`src/encoder.rs`). NVENC is about 2 ms faster on an
idle GPU, which is the usual case for desktop work. The fallback happens when the encoder opens; an encoder that fails in
the middle of a stream is an error.

Checked by hiding `libnvidia-encode` and `/dev/nvidia-uvm` from the process with `bwrap`: both fall back to Vulkan. A
5120x2880 picture, which neither accepts, ends with an error and does not hang.

## Not covered


GPUs without Vulkan encoding, HDR and 10-bit, HEVC and AV1, rates above 60 fps, fullscreen games, other GPUs, and the same stage measured in the fork.

## Things learned

- NVIDIA's Vulkan driver rejects rate control unless each layer chains `VkVideoEncodeH264RateControlLayerInfoKHR`. It
  fails `vkEndCommandBuffer` with `ERROR_INVALID_VIDEO_STD_PARAMETERS_KHR`. The specification makes the structure optional.
- An NVENC session left open hangs the process at exit, also after a failed setup.
- H.264 encoding stops at 4096x4096 on this GPU. Larger screens need HEVC or AV1.
- Hyprland fades new surfaces in, which spoils measurements in the first second.
- Polling the DMA-BUF for the compositor's fence never waited, even under load, and no damaged frame followed. That does
  not prove the fence works, so keep the poll.

## Running it

    cargo build --release
    target/release/skylight selftest auto       # no compositor needed
    spike/compare.sh nvenc:0 vulkan:0           # makes a temporary headless output and removes it

Needs `shaderc` (glslc), `ffnvcodec-headers`, and for the checks `ffmpeg` and `python-numpy`.
