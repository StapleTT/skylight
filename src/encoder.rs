//! Picks the H.264 encoder: NVENC where it works, Vulkan Video everywhere else.
use crate::gpu::{Gpu, ScreenImage};
use crate::{nvenc::Nvenc, vkenc::VulkanEncoder};
use anyhow::{Context, Result, bail};
use ash::vk;

pub enum Encoder {
    Nvenc(Nvenc),
    Vulkan(Box<VulkanEncoder>),
}

pub struct Settings {
    pub format: vk::Format,
    pub size: (u32, u32),
    pub fps: u32,
    pub bitrate: u64,
    /// 0 is the fastest.
    pub quality: u32,
}

impl Encoder {
    /// `kind` is `auto`, or the name of one encoder to use without a fallback.
    pub fn new(kind: &str, gpu: &Gpu, screens: &[ScreenImage], settings: &Settings) -> Result<Self> {
        let nvenc = || Nvenc::new(gpu, screens, settings).map(Self::Nvenc);
        let vulkan = || VulkanEncoder::new(gpu, screens, settings).map(|e| Self::Vulkan(Box::new(e)));
        match kind {
            "auto" => nvenc().or_else(|error| {
                eprintln!("NVENC is not available ({error:#}), using Vulkan");
                vulkan().context("Vulkan encoding does not work either")
            }),
            "nvenc" => nvenc(),
            "vulkan" => vulkan(),
            other => bail!("unknown encoder {other}"),
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::Nvenc(_) => "nvenc",
            Self::Vulkan(_) => "vulkan",
        }
    }

    /// Change the bitrate from the next frame on, without a key frame.
    pub fn set_bitrate(&mut self, bitrate: u64) -> Result<()> {
        match self {
            Self::Nvenc(e) => e.set_bitrate(bitrate),
            Self::Vulkan(e) => {
                e.set_bitrate(bitrate);
                Ok(())
            }
        }
    }

    /// Encode one screen image and append it to `out` as Annex B.
    pub fn encode(&mut self, gpu: &Gpu, index: usize, idr: bool, out: &mut Vec<u8>) -> Result<()> {
        match self {
            Self::Nvenc(e) => e.encode(gpu, index, idr, out),
            Self::Vulkan(e) => e.encode(gpu, index, idr, out),
        }
    }
}
