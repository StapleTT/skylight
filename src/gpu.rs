//! Vulkan device, DMA-BUF images for the compositor to draw into, and RGB to NV12 conversion.
use anyhow::{Context, Result, anyhow, bail};
use ash::{khr, vk};
use std::cell::RefCell;
use std::ffi::CStr;
use std::os::fd::{FromRawFd, OwnedFd};

type Destroy = Box<dyn FnOnce(&ash::Device)>;

/// Everything made with it lives until it is dropped, so that must come last.
pub struct Gpu {
    entry: ash::Entry,
    pub instance: ash::Instance,
    pub physical: vk::PhysicalDevice,
    pub device: ash::Device,
    pub compute_family: u32,
    /// Family and queue for Vulkan Video, on GPUs that can encode H.264 with it.
    pub encode: Option<(u32, vk::Queue)>,
    /// Identifies the GPU to CUDA.
    pub uuid: [u8; vk::UUID_SIZE],
    pub compute_queue: vk::Queue,
    pub external_memory: khr::external_memory_fd::Device,
    pub drm_modifier: ash::ext::image_drm_format_modifier::Device,
    memory: vk::PhysicalDeviceMemoryProperties,
    made: RefCell<Vec<Destroy>>,
}

impl Drop for Gpu {
    fn drop(&mut self) {
        unsafe {
            let _ = self.device.device_wait_idle();
            for destroy in self.made.take().into_iter().rev() {
                destroy(&self.device);
            }
            self.device.destroy_device(None);
            self.instance.destroy_instance(None);
        }
    }
}

impl Gpu {
    pub fn new() -> Result<Self> {
        unsafe {
            let entry = ash::Entry::load()?;
            let app = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_3);
            let layers: Vec<_> = if std::env::var_os("SKYLIGHT_VALIDATE").is_some() {
                vec![c"VK_LAYER_KHRONOS_validation".as_ptr()]
            } else {
                vec![]
            };
            let instance = entry.create_instance(
                &vk::InstanceCreateInfo::default().application_info(&app).enabled_layer_names(&layers),
                None,
            )?;

            let needed = [
                vk::KHR_EXTERNAL_MEMORY_FD_NAME,
                vk::EXT_EXTERNAL_MEMORY_DMA_BUF_NAME,
                vk::EXT_IMAGE_DRM_FORMAT_MODIFIER_NAME,
            ];
            // Only the Vulkan encoder needs these; NVENC works without them.
            let video = [vk::KHR_VIDEO_QUEUE_NAME, vk::KHR_VIDEO_ENCODE_QUEUE_NAME, vk::KHR_VIDEO_ENCODE_H264_NAME];
            let supports = |p, names: &[&CStr]| {
                let all = instance.enumerate_device_extension_properties(p).unwrap_or_default();
                names.iter().all(|n| all.iter().any(|e| e.extension_name_as_c_str() == Ok(*n)))
            };
            // ponytail: prefers a discrete GPU, which may not be the compositor's; match its dmabuf_device when that matters.
            let physical = instance
                .enumerate_physical_devices()?
                .into_iter()
                .filter(|&p| supports(p, &needed))
                .max_by_key(|&p| {
                    let kind = instance.get_physical_device_properties(p).device_type;
                    (kind == vk::PhysicalDeviceType::DISCRETE_GPU, supports(p, &video))
                })
                .context("no GPU can share images with the compositor")?;
            let mut id = vk::PhysicalDeviceIDProperties::default();
            instance.get_physical_device_properties2(physical, &mut vk::PhysicalDeviceProperties2::default().push_next(&mut id));

            let families = instance.get_physical_device_queue_family_properties(physical);
            let find = |want: vk::QueueFlags, avoid: vk::QueueFlags| {
                families
                    .iter()
                    .position(|f| f.queue_flags.contains(want) && !f.queue_flags.intersects(avoid))
                    .map(|i| i as u32)
            };
            // A compute-only queue keeps running while a game fills the graphics queue.
            let compute_family = find(vk::QueueFlags::COMPUTE, vk::QueueFlags::GRAPHICS)
                .or_else(|| find(vk::QueueFlags::COMPUTE, vk::QueueFlags::empty()))
                .context("no compute queue")?;
            let encode_family = find(vk::QueueFlags::VIDEO_ENCODE_KHR, vk::QueueFlags::empty()).filter(|_| supports(physical, &video));

            let priorities = [1.0];
            let queues: Vec<_> = std::iter::once(compute_family)
                .chain(encode_family)
                .map(|f| vk::DeviceQueueCreateInfo::default().queue_family_index(f).queue_priorities(&priorities))
                .collect();
            let video = if encode_family.is_some() { &video[..] } else { &[] };
            let extensions: Vec<_> = needed.iter().chain(video).map(|n| n.as_ptr()).collect();
            let mut v12 = vk::PhysicalDeviceVulkan12Features::default().timeline_semaphore(true);
            let mut v13 = vk::PhysicalDeviceVulkan13Features::default().synchronization2(true);
            let device = instance.create_device(
                physical,
                &vk::DeviceCreateInfo::default()
                    .queue_create_infos(&queues)
                    .enabled_extension_names(&extensions)
                    .push_next(&mut v12)
                    .push_next(&mut v13),
                None,
            )?;
            Ok(Self {
                physical,
                compute_family,
                encode: encode_family.map(|f| (f, device.get_device_queue(f, 0))),
                uuid: id.device_uuid,
                compute_queue: device.get_device_queue(compute_family, 0),
                external_memory: khr::external_memory_fd::Device::new(&instance, &device),
                drm_modifier: ash::ext::image_drm_format_modifier::Device::new(&instance, &device),
                memory: instance.get_physical_device_memory_properties(physical),
                made: RefCell::default(),
                device,
                instance,
                entry,
            })
        }
    }

    pub fn entry(&self) -> &ash::Entry {
        &self.entry
    }

    /// Destroy something along with the device. Things go in the opposite order.
    pub fn keep(&self, destroy: impl FnOnce(&ash::Device) + 'static) {
        self.made.borrow_mut().push(Box::new(destroy));
    }

    pub fn allocate(&self, info: &vk::MemoryAllocateInfo) -> Result<vk::DeviceMemory> {
        let memory = unsafe { self.device.allocate_memory(info, None)? };
        self.keep(move |d| unsafe { d.free_memory(memory, None) });
        Ok(memory)
    }

    pub fn image(&self, info: &vk::ImageCreateInfo) -> Result<vk::Image> {
        let image = unsafe { self.device.create_image(info, None)? };
        self.keep(move |d| unsafe { d.destroy_image(image, None) });
        Ok(image)
    }

    pub fn image_view(&self, info: &vk::ImageViewCreateInfo) -> Result<vk::ImageView> {
        let view = unsafe { self.device.create_image_view(info, None)? };
        self.keep(move |d| unsafe { d.destroy_image_view(view, None) });
        Ok(view)
    }

    pub fn buffer(&self, info: &vk::BufferCreateInfo) -> Result<vk::Buffer> {
        let buffer = unsafe { self.device.create_buffer(info, None)? };
        self.keep(move |d| unsafe { d.destroy_buffer(buffer, None) });
        Ok(buffer)
    }

    pub fn memory_type(&self, bits: u32, want: vk::MemoryPropertyFlags) -> Result<u32> {
        (0..self.memory.memory_type_count)
            .find(|&i| bits & (1 << i) != 0 && self.memory.memory_types[i as usize].property_flags.contains(want))
            .ok_or_else(|| anyhow!("no memory type for {want:?}"))
    }

    /// Allocate device memory for an image and bind it. `export` makes it shareable through a file descriptor.
    pub fn bind_image(&self, image: vk::Image, export: Option<vk::ExternalMemoryHandleTypeFlags>) -> Result<vk::DeviceMemory> {
        unsafe {
            let needs = self.device.get_image_memory_requirements(image);
            let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
            let mut exported = vk::ExportMemoryAllocateInfo::default().handle_types(export.unwrap_or_default());
            let mut info = vk::MemoryAllocateInfo::default()
                .allocation_size(needs.size)
                .memory_type_index(self.memory_type(needs.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL)?)
                .push_next(&mut dedicated);
            if export.is_some() {
                info = info.push_next(&mut exported);
            }
            let memory = self.allocate(&info)?;
            self.device.bind_image_memory(image, memory, 0)?;
            Ok(memory)
        }
    }

    pub fn view(&self, image: vk::Image, format: vk::Format, aspect: vk::ImageAspectFlags, usage: vk::ImageUsageFlags) -> Result<vk::ImageView> {
        let mut usage = vk::ImageViewUsageCreateInfo::default().usage(usage);
        let info = vk::ImageViewCreateInfo::default()
            .image(image)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(format)
            .subresource_range(layers(aspect))
            .push_next(&mut usage);
        self.image_view(&info)
    }

    pub fn command_buffer(&self, family: u32) -> Result<vk::CommandBuffer> {
        unsafe {
            let pool = self.device.create_command_pool(
                &vk::CommandPoolCreateInfo::default()
                    .queue_family_index(family)
                    .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                None,
            )?;
            self.keep(move |d| d.destroy_command_pool(pool, None));
            let info = vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1);
            Ok(self.device.allocate_command_buffers(&info)?[0])
        }
    }
}

pub fn layers(aspect: vk::ImageAspectFlags) -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange::default().aspect_mask(aspect).level_count(1).layer_count(1)
}

pub fn barrier(cmd: vk::CommandBuffer, device: &ash::Device, barriers: &[vk::ImageMemoryBarrier2]) {
    unsafe {
        device.cmd_pipeline_barrier2(cmd, &vk::DependencyInfo::default().image_memory_barriers(barriers));
    }
}

/// An image the compositor copies the screen into.
pub struct ScreenImage {
    pub image: vk::Image,
    pub fd: OwnedFd,
    pub modifier: u64,
    pub planes: Vec<(u32, u32)>, // offset, stride
}

impl ScreenImage {
    /// An image in any layout the GPU likes, for tests without a compositor.
    pub fn any(gpu: &Gpu, format: vk::Format, size: (u32, u32)) -> Result<Self> {
        Self::with_layouts(gpu, format, size, |_| true)
    }

    pub fn new(gpu: &Gpu, format: vk::Format, size: (u32, u32), offered: &[u64]) -> Result<Self> {
        Self::with_layouts(gpu, format, size, |m| offered.contains(&m))
    }

    fn with_layouts(gpu: &Gpu, format: vk::Format, size: (u32, u32), accept: impl Fn(u64) -> bool) -> Result<Self> {
        unsafe {
            let mut list = vk::DrmFormatModifierPropertiesListEXT::default();
            let mut props = vk::FormatProperties2::default().push_next(&mut list);
            gpu.instance.get_physical_device_format_properties2(gpu.physical, format, &mut props);
            let mut known = vec![vk::DrmFormatModifierPropertiesEXT::default(); list.drm_format_modifier_count as usize];
            let mut list = vk::DrmFormatModifierPropertiesListEXT::default().drm_format_modifier_properties(&mut known);
            let mut props = vk::FormatProperties2::default().push_next(&mut list);
            gpu.instance.get_physical_device_format_properties2(gpu.physical, format, &mut props);
            let usable: Vec<u64> = known
                .iter()
                .filter(|m| accept(m.drm_format_modifier) && m.drm_format_modifier_tiling_features.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE))
                .map(|m| m.drm_format_modifier)
                .collect();
            if usable.is_empty() {
                bail!("the compositor and the GPU share no buffer layout");
            }

            let dma_buf = vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT;
            let mut external = vk::ExternalMemoryImageCreateInfo::default().handle_types(dma_buf);
            let mut modifiers = vk::ImageDrmFormatModifierListCreateInfoEXT::default().drm_format_modifiers(&usable);
            let image = gpu.image(
                &vk::ImageCreateInfo::default()
                    .image_type(vk::ImageType::TYPE_2D)
                    .format(format)
                    .extent(vk::Extent3D {
                        width: size.0,
                        height: size.1,
                        depth: 1,
                    })
                    .mip_levels(1)
                    .array_layers(1)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
                    .usage(vk::ImageUsageFlags::SAMPLED)
                    .push_next(&mut external)
                    .push_next(&mut modifiers),
            )?;
            let memory = gpu.bind_image(image, Some(dma_buf))?;
            let fd = gpu
                .external_memory
                .get_memory_fd(&vk::MemoryGetFdInfoKHR::default().memory(memory).handle_type(dma_buf))?;
            let mut chosen = vk::ImageDrmFormatModifierPropertiesEXT::default();
            gpu.drm_modifier.get_image_drm_format_modifier_properties(image, &mut chosen)?;
            let modifier = chosen.drm_format_modifier;
            let count = known
                .iter()
                .find(|m| m.drm_format_modifier == modifier)
                .unwrap()
                .drm_format_modifier_plane_count;
            let planes = [
                vk::ImageAspectFlags::MEMORY_PLANE_0_EXT,
                vk::ImageAspectFlags::MEMORY_PLANE_1_EXT,
                vk::ImageAspectFlags::MEMORY_PLANE_2_EXT,
            ][..count as usize]
                .iter()
                .map(|&aspect| {
                    let layout = gpu
                        .device
                        .get_image_subresource_layout(image, vk::ImageSubresource::default().aspect_mask(aspect));
                    (layout.offset as u32, layout.row_pitch as u32)
                })
                .collect();
            Ok(Self {
                image,
                fd: OwnedFd::from_raw_fd(fd),
                modifier,
                planes,
            })
        }
    }
}

/// Converts screen images to one NV12 image. Signals `done` with the frame's number.
pub struct Converter {
    pub nv12: vk::Image,
    pub done: vk::Semaphore,
    pipeline: vk::Pipeline,
    layout: vk::PipelineLayout,
    sets: Vec<(vk::Image, vk::DescriptorSet)>,
    cmd: vk::CommandBuffer,
    coded: (u32, u32),
}

impl Converter {
    /// `profiles` makes the NV12 image usable by a Vulkan encoder.
    pub fn new(
        gpu: &Gpu,
        screens: &[ScreenImage],
        format: vk::Format,
        coded: (u32, u32),
        profiles: Option<&vk::VideoProfileInfoKHR>,
    ) -> Result<Self> {
        unsafe {
            let d = &gpu.device;
            let families: Vec<_> = std::iter::once(gpu.compute_family).chain(gpu.encode.map(|(f, _)| f)).collect();
            let mut usage = vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::TRANSFER_SRC;
            let list = profiles.map(std::slice::from_ref).unwrap_or_default();
            let mut profile_list = vk::VideoProfileListInfoKHR::default().profiles(list);
            let mut info = vk::ImageCreateInfo::default()
                .flags(vk::ImageCreateFlags::MUTABLE_FORMAT | vk::ImageCreateFlags::EXTENDED_USAGE)
                .image_type(vk::ImageType::TYPE_2D)
                .format(vk::Format::G8_B8R8_2PLANE_420_UNORM)
                .extent(vk::Extent3D {
                    width: coded.0,
                    height: coded.1,
                    depth: 1,
                })
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .tiling(vk::ImageTiling::OPTIMAL)
                .sharing_mode(vk::SharingMode::EXCLUSIVE);
            if profiles.is_some() {
                usage |= vk::ImageUsageFlags::VIDEO_ENCODE_SRC_KHR;
                info = info
                    .sharing_mode(vk::SharingMode::CONCURRENT)
                    .queue_family_indices(&families)
                    .push_next(&mut profile_list);
            }
            let nv12 = gpu.image(&info.usage(usage)).context("NV12 image")?;
            gpu.bind_image(nv12, None)?;
            let luma = gpu.view(nv12, vk::Format::R8_UNORM, vk::ImageAspectFlags::PLANE_0, vk::ImageUsageFlags::STORAGE)?;
            let chroma = gpu.view(nv12, vk::Format::R8G8_UNORM, vk::ImageAspectFlags::PLANE_1, vk::ImageUsageFlags::STORAGE)?;

            let binding = |n, ty| {
                vk::DescriptorSetLayoutBinding::default()
                    .binding(n)
                    .descriptor_type(ty)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::COMPUTE)
            };
            let bindings = [
                binding(0, vk::DescriptorType::COMBINED_IMAGE_SAMPLER),
                binding(1, vk::DescriptorType::STORAGE_IMAGE),
                binding(2, vk::DescriptorType::STORAGE_IMAGE),
            ];
            let set_layout = d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings), None)?;
            gpu.keep(move |d| d.destroy_descriptor_set_layout(set_layout, None));
            let set_layouts = vec![set_layout; screens.len()];
            let layout = d.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&set_layouts[..1]), None)?;
            gpu.keep(move |d| d.destroy_pipeline_layout(layout, None));
            let code = ash::util::read_spv(&mut std::io::Cursor::new(include_bytes!(concat!(env!("OUT_DIR"), "/nv12.spv"))))?;
            let module = d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&code), None)?;
            gpu.keep(move |d| d.destroy_shader_module(module, None));
            let stage = vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::COMPUTE)
                .module(module)
                .name(c"main");
            let pipeline = d
                .create_compute_pipelines(
                    vk::PipelineCache::null(),
                    &[vk::ComputePipelineCreateInfo::default().stage(stage).layout(layout)],
                    None,
                )
                .map_err(|(_, e)| e)?[0];
            gpu.keep(move |d| d.destroy_pipeline(pipeline, None));

            let n = screens.len() as u32;
            let sizes = [
                vk::DescriptorPoolSize {
                    ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                    descriptor_count: n,
                },
                vk::DescriptorPoolSize {
                    ty: vk::DescriptorType::STORAGE_IMAGE,
                    descriptor_count: 2 * n,
                },
            ];
            let pool = d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(n).pool_sizes(&sizes), None)?;
            gpu.keep(move |d| d.destroy_descriptor_pool(pool, None));
            let sets = d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&set_layouts))?;
            let sampler = d.create_sampler(&vk::SamplerCreateInfo::default(), None)?;
            gpu.keep(move |d| d.destroy_sampler(sampler, None));
            for (screen, &set) in screens.iter().zip(&sets) {
                let view = gpu.view(screen.image, format, vk::ImageAspectFlags::COLOR, vk::ImageUsageFlags::SAMPLED)?;
                let info = |view, layout| {
                    [vk::DescriptorImageInfo {
                        sampler,
                        image_view: view,
                        image_layout: layout,
                    }]
                };
                let source = info(view, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
                let (y, uv) = (info(luma, vk::ImageLayout::GENERAL), info(chroma, vk::ImageLayout::GENERAL));
                let write = |n, ty, info| {
                    vk::WriteDescriptorSet::default()
                        .dst_set(set)
                        .dst_binding(n)
                        .descriptor_type(ty)
                        .image_info(info)
                };
                d.update_descriptor_sets(
                    &[
                        write(0, vk::DescriptorType::COMBINED_IMAGE_SAMPLER, &source),
                        write(1, vk::DescriptorType::STORAGE_IMAGE, &y),
                        write(2, vk::DescriptorType::STORAGE_IMAGE, &uv),
                    ],
                    &[],
                );
            }
            let mut timeline = vk::SemaphoreTypeCreateInfo::default().semaphore_type(vk::SemaphoreType::TIMELINE);
            let done = d.create_semaphore(&vk::SemaphoreCreateInfo::default().push_next(&mut timeline), None)?;
            gpu.keep(move |d| d.destroy_semaphore(done, None));
            Ok(Self {
                nv12,
                done,
                pipeline,
                layout,
                sets: screens.iter().map(|s| s.image).zip(sets).collect(),
                cmd: gpu.command_buffer(gpu.compute_family)?,
                coded,
            })
        }
    }

    /// Submit the conversion of screen image `index`; `then` records more work after it.
    /// The previous frame must be finished.
    pub fn submit(&self, gpu: &Gpu, index: usize, frame: u64, then: impl FnOnce(vk::CommandBuffer)) -> Result<()> {
        use vk::{AccessFlags2 as A, ImageLayout as L, PipelineStageFlags2 as S};
        unsafe {
            let d = &gpu.device;
            let (screen, set) = self.sets[index];
            d.begin_command_buffer(
                self.cmd,
                &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
            let base = vk::ImageMemoryBarrier2::default()
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED);
            let nv12 = base.image(self.nv12).subresource_range(layers(vk::ImageAspectFlags::COLOR));
            let screen = base.image(screen).subresource_range(layers(vk::ImageAspectFlags::COLOR));
            barrier(
                self.cmd,
                d,
                &[
                    // Take the picture over from the compositor.
                    screen
                        .old_layout(L::GENERAL)
                        .new_layout(L::SHADER_READ_ONLY_OPTIMAL)
                        .src_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
                        .dst_queue_family_index(gpu.compute_family)
                        .dst_stage_mask(S::COMPUTE_SHADER)
                        .dst_access_mask(A::SHADER_SAMPLED_READ),
                    nv12.old_layout(L::UNDEFINED)
                        .new_layout(L::GENERAL)
                        .dst_stage_mask(S::COMPUTE_SHADER)
                        .dst_access_mask(A::SHADER_STORAGE_WRITE),
                ],
            );
            d.cmd_bind_pipeline(self.cmd, vk::PipelineBindPoint::COMPUTE, self.pipeline);
            d.cmd_bind_descriptor_sets(self.cmd, vk::PipelineBindPoint::COMPUTE, self.layout, 0, &[set], &[]);
            d.cmd_dispatch(self.cmd, self.coded.0.div_ceil(16), self.coded.1.div_ceil(16), 1);
            barrier(
                self.cmd,
                d,
                &[
                    screen
                        .old_layout(L::SHADER_READ_ONLY_OPTIMAL)
                        .new_layout(L::GENERAL)
                        .src_queue_family_index(gpu.compute_family)
                        .dst_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
                        .src_stage_mask(S::COMPUTE_SHADER),
                    nv12.old_layout(L::GENERAL)
                        .new_layout(L::GENERAL)
                        .src_stage_mask(S::COMPUTE_SHADER)
                        .src_access_mask(A::SHADER_STORAGE_WRITE)
                        .dst_stage_mask(S::ALL_COMMANDS)
                        .dst_access_mask(A::MEMORY_READ),
                ],
            );
            then(self.cmd);
            d.end_command_buffer(self.cmd)?;
            let cmds = [vk::CommandBufferSubmitInfo::default().command_buffer(self.cmd)];
            let signal = [vk::SemaphoreSubmitInfo::default()
                .semaphore(self.done)
                .value(frame)
                .stage_mask(S::ALL_COMMANDS)];
            let submit = vk::SubmitInfo2::default().command_buffer_infos(&cmds).signal_semaphore_infos(&signal);
            d.queue_submit2(gpu.compute_queue, &[submit], vk::Fence::null())?;
            Ok(())
        }
    }

    pub fn wait(&self, gpu: &Gpu, frame: u64) -> Result<()> {
        let (semaphores, values) = ([self.done], [frame]);
        let info = vk::SemaphoreWaitInfo::default().semaphores(&semaphores).values(&values);
        unsafe { gpu.device.wait_semaphores(&info, 1_000_000_000)? };
        Ok(())
    }
}
