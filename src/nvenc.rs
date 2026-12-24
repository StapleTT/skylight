//! H.264 encoding with NVENC, fed through memory that Vulkan and CUDA share.
use crate::encoder::Settings;
use crate::gpu::{Converter, Gpu, ScreenImage};
use anyhow::{Result, bail, ensure};
use ash::vk;
use std::ffi::{c_int, c_void};

unsafe extern "C" {
    fn sky_nvenc_open(
        uuid: *const u8,
        fd: c_int,
        size: u64,
        width: u32,
        height: u32,
        pitch: u32,
        fps: u32,
        bitrate: u32,
        preset: c_int,
    ) -> *mut c_void;
    fn sky_nvenc_encode(encoder: *mut c_void, idr: c_int, data: *mut *const u8, length: *mut usize) -> c_int;
    fn sky_nvenc_set_bitrate(encoder: *mut c_void, bitrate: u32) -> c_int;
    fn sky_nvenc_close(encoder: *mut c_void);
}

pub struct Nvenc {
    converter: Converter,
    buffer: vk::Buffer,
    session: Session,
    size: (u32, u32),
    pitch: u32,
    frame: u64,
}

impl Nvenc {
    pub fn new(gpu: &Gpu, screens: &[ScreenImage], settings: &Settings) -> Result<Self> {
        let &Settings {
            format,
            size,
            fps,
            bitrate,
            quality,
        } = settings;
        let pitch = size.0.next_multiple_of(256);
        let opaque = vk::ExternalMemoryHandleTypeFlags::OPAQUE_FD;
        unsafe {
            let d = &gpu.device;
            let mut external = vk::ExternalMemoryBufferCreateInfo::default().handle_types(opaque);
            let info = vk::BufferCreateInfo::default()
                .size(pitch as u64 * size.1 as u64 * 3 / 2)
                .usage(vk::BufferUsageFlags::TRANSFER_DST)
                .push_next(&mut external);
            let buffer = d.create_buffer(&info, None)?;
            let needs = d.get_buffer_memory_requirements(buffer);
            let mut export = vk::ExportMemoryAllocateInfo::default().handle_types(opaque);
            let info = vk::MemoryAllocateInfo::default()
                .allocation_size(needs.size)
                .memory_type_index(gpu.memory_type(needs.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL)?)
                .push_next(&mut export);
            let memory = d.allocate_memory(&info, None)?;
            d.bind_buffer_memory(buffer, memory, 0)?;
            let fd = gpu
                .external_memory
                .get_memory_fd(&vk::MemoryGetFdInfoKHR::default().memory(memory).handle_type(opaque))?;
            let session = Session(sky_nvenc_open(
                gpu.uuid.as_ptr(),
                fd,
                needs.size,
                size.0,
                size.1,
                pitch,
                fps,
                bitrate as u32,
                quality as c_int,
            ));
            if session.0.is_null() {
                d.destroy_buffer(buffer, None);
                d.free_memory(memory, None);
                bail!("it did not open");
            }
            Ok(Self {
                converter: Converter::new(gpu, screens, format, size, None)?,
                buffer,
                session,
                size,
                pitch,
                frame: 0,
            })
        }
    }

    pub fn set_bitrate(&mut self, bitrate: u64) -> Result<()> {
        ensure!(
            unsafe { sky_nvenc_set_bitrate(self.session.0, bitrate as u32) } == 0,
            "NVENC refused {bitrate} bits per second"
        );
        Ok(())
    }

    pub fn encode(&mut self, gpu: &Gpu, index: usize, idr: bool, out: &mut Vec<u8>) -> Result<()> {
        self.frame += 1;
        let (w, h) = self.size;
        let plane = |aspect, offset, div, texel| {
            vk::BufferImageCopy::default()
                .buffer_offset(offset)
                .buffer_row_length(self.pitch / texel)
                .image_subresource(vk::ImageSubresourceLayers::default().aspect_mask(aspect).layer_count(1))
                .image_extent(vk::Extent3D {
                    width: w / div,
                    height: h / div,
                    depth: 1,
                })
        };
        let regions = [
            plane(vk::ImageAspectFlags::PLANE_0, 0, 1, 1),
            plane(vk::ImageAspectFlags::PLANE_1, self.pitch as u64 * h as u64, 2, 2),
        ];
        self.converter.submit(gpu, index, self.frame, |cmd| unsafe {
            gpu.device
                .cmd_copy_image_to_buffer(cmd, self.converter.nv12, vk::ImageLayout::GENERAL, self.buffer, &regions);
        })?;
        // ponytail: waits on the CPU; a semaphore imported into CUDA would save the wakeup.
        self.converter.wait(gpu, self.frame)?;
        let (mut data, mut length) = (std::ptr::null(), 0);
        unsafe {
            ensure!(
                sky_nvenc_encode(self.session.0, (idr || self.frame == 1) as c_int, &mut data, &mut length) == 0,
                "NVENC failed"
            );
            out.extend(std::slice::from_raw_parts(data, length));
        }
        Ok(())
    }
}

/// The C side of the encoder; null when it did not open.
struct Session(*mut c_void);

impl Drop for Session {
    fn drop(&mut self) {
        unsafe { sky_nvenc_close(self.0) }
    }
}
