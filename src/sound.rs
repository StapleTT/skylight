//! What the computer plays, as Opus packets.
//!
//! PipeWire's own recorder does the capturing. It follows the default output by itself when that changes, and gets the sound
//! before the volume control, so a viewer hears it even when the computer is muted.
use crate::capture::now;
use anyhow::{Context, Result, ensure};
use std::ffi::{c_int, c_void};
use std::ptr::NonNull;
use tokio::io::AsyncReadExt;
use tokio::process::{Child, ChildStdout};

const RATE: usize = 48000;
const CHANNELS: usize = 2;
/// Samples per channel in a packet, which is 10 ms.
const PACKET: usize = RATE / 100;
const BITRATE: c_int = 160_000;
/// Packets of silence that are still sent, so that the end of a sound is not cut off.
const TAIL: usize = 20;

// From opus_defines.h
const OPUS_APPLICATION_RESTRICTED_LOWDELAY: c_int = 2051;
const OPUS_SET_BITRATE_REQUEST: c_int = 4002;

#[link(name = "opus")]
unsafe extern "C" {
    fn opus_encoder_create(rate: i32, channels: c_int, application: c_int, error: *mut c_int) -> *mut c_void;
    fn opus_encoder_ctl(encoder: *mut c_void, request: c_int, ...) -> c_int;
    fn opus_encode_float(encoder: *mut c_void, pcm: *const f32, samples: c_int, data: *mut u8, size: i32) -> i32;
    fn opus_encoder_destroy(encoder: *mut c_void);
}

struct Opus(NonNull<c_void>);
// An encoder is plain memory that any thread may use, one at a time.
unsafe impl Send for Opus {}

impl Opus {
    fn new() -> Result<Self> {
        let mut error = 0;
        let encoder = unsafe { opus_encoder_create(RATE as i32, CHANNELS as c_int, OPUS_APPLICATION_RESTRICTED_LOWDELAY, &mut error) };
        let encoder = Self(NonNull::new(encoder).with_context(|| format!("no Opus encoder, error {error}"))?);
        let result = unsafe { opus_encoder_ctl(encoder.0.as_ptr(), OPUS_SET_BITRATE_REQUEST, BITRATE) };
        ensure!(result == 0, "Opus refused the bitrate, error {result}");
        Ok(encoder)
    }

    fn encode(&mut self, pcm: &[f32; PACKET * CHANNELS]) -> Result<Vec<u8>> {
        let mut data = vec![0; 1275]; // the largest packet there is
        let length = unsafe { opus_encode_float(self.0.as_ptr(), pcm.as_ptr(), PACKET as c_int, data.as_mut_ptr(), data.len() as i32) };
        ensure!(length > 0, "Opus could not encode, error {length}");
        data.truncate(length as usize);
        Ok(data)
    }
}

impl Drop for Opus {
    fn drop(&mut self) {
        unsafe { opus_encoder_destroy(self.0.as_ptr()) }
    }
}

pub struct Packet {
    /// When its first sample was played, in nanoseconds of CLOCK_MONOTONIC.
    pub played: u64,
    pub data: Vec<u8>,
}

pub struct Sound {
    _recorder: Child, // ends when this is dropped
    pcm: ChildStdout,
    opus: Opus,
    silent: usize,
}

impl Sound {
    pub fn new() -> Result<Self> {
        // stdbuf, because it would otherwise collect 10 ms before it writes.
        let mut recorder = crate::helper(&[
            "stdbuf",
            "-o0",
            "pw-record",
            "--raw",
            "--rate=48000",
            "--channels=2",
            "--format=f32",
            "--latency=256",
        ])
        .args(["-P", r#"{ "stream.capture.sink": true, "node.name": "skylight" }"#, "-"])
        .spawn()
        .context("cannot start pw-record")?;
        Ok(Self {
            pcm: recorder.stdout.take().unwrap(),
            _recorder: recorder,
            opus: Opus::new()?,
            silent: TAIL,
        })
    }

    /// Wait for the next packet that is not silent.
    pub async fn next(&mut self) -> Result<Packet> {
        loop {
            let mut bytes = [0; PACKET * CHANNELS * size_of::<f32>()];
            self.pcm.read_exact(&mut bytes).await.context("pw-record ended")?;
            let played = now() - 1_000_000_000 * PACKET as u64 / RATE as u64;
            let (samples, _) = bytes.as_chunks();
            let pcm: [f32; PACKET * CHANNELS] = std::array::from_fn(|i| f32::from_le_bytes(samples[i]));
            self.silent = if pcm.iter().all(|s| *s == 0.0) { self.silent + 1 } else { 0 };
            if self.silent <= TAIL {
                return Ok(Packet {
                    played,
                    data: self.opus.encode(&pcm)?,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_at_the_bitrate() {
        let mut opus = Opus::new().unwrap();
        let mut noise = 1u32;
        let bytes: usize = (0..100)
            .map(|_| {
                let pcm = std::array::from_fn(|_| {
                    noise = noise.wrapping_mul(1664525).wrapping_add(1013904223);
                    noise as f32 / u32::MAX as f32 - 0.5
                });
                opus.encode(&pcm).unwrap().len()
            })
            .sum();
        assert!((140_000..180_000).contains(&(bytes * 8)), "{} bits in a second", bytes * 8);
    }
}
