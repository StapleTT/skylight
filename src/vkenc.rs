//! H.264 encoding with Vulkan Video: one reference frame, constant bitrate, no reordering.
use crate::encoder::Settings;
use crate::gpu::{Converter, Gpu, ScreenImage, barrier, layers};
use anyhow::{Context, Result, ensure};
use ash::{khr, vk, vk::native::*};
use std::ptr;

pub struct VulkanEncoder {
    converter: Converter,
    queue: khr::video_queue::Device,
    encode: khr::video_encode_queue::Device,
    session: vk::VideoSessionKHR,
    parameters: vk::VideoSessionParametersKHR,
    headers: Vec<u8>,
    dpb: vk::Image,
    dpb_view: vk::ImageView,
    source_view: vk::ImageView,
    bitstream: vk::Buffer,
    mapped: *const u8,
    query: vk::QueryPool,
    cmd: vk::CommandBuffer,
    encode_queue: vk::Queue,
    fence: vk::Fence,
    coded: vk::Extent2D,
    capacity: u64,
    fps: u32,
    bitrate: u64,
    /// Bitrate the video session is set to, which every frame has to repeat.
    active_bitrate: u64,
    quality: u32,
    frame: u64,
    since_idr: u32,
    idr_count: u16,
}

impl VulkanEncoder {
    pub fn new(gpu: &Gpu, screens: &[ScreenImage], settings: &Settings) -> Result<Self> {
        let &Settings {
            format,
            size,
            fps,
            bitrate,
            quality,
        } = settings;
        let (encode_family, encode_queue) = gpu.encode.context("this GPU has no Vulkan H.264 encoding")?;
        unsafe {
            let d = &gpu.device;
            let queue = khr::video_queue::Device::new(&gpu.instance, d);
            let encode = khr::video_encode_queue::Device::new(&gpu.instance, d);
            let coded = (size.0.next_multiple_of(16), size.1.next_multiple_of(16));
            let extent = vk::Extent2D {
                width: coded.0,
                height: coded.1,
            };

            let mut h264 = vk::VideoEncodeH264ProfileInfoKHR::default().std_profile_idc(StdVideoH264ProfileIdc_STD_VIDEO_H264_PROFILE_IDC_HIGH);
            let mut usage = vk::VideoEncodeUsageInfoKHR::default()
                .video_usage_hints(vk::VideoEncodeUsageFlagsKHR::STREAMING)
                .video_content_hints(vk::VideoEncodeContentFlagsKHR::DESKTOP)
                .tuning_mode(vk::VideoEncodeTuningModeKHR::ULTRA_LOW_LATENCY);
            let profile = vk::VideoProfileInfoKHR::default()
                .video_codec_operation(vk::VideoCodecOperationFlagsKHR::ENCODE_H264)
                .chroma_subsampling(vk::VideoChromaSubsamplingFlagsKHR::TYPE_420)
                .luma_bit_depth(vk::VideoComponentBitDepthFlagsKHR::TYPE_8)
                .chroma_bit_depth(vk::VideoComponentBitDepthFlagsKHR::TYPE_8)
                .push_next(&mut h264)
                .push_next(&mut usage);

            // What the hardware can do.
            let video = khr::video_queue::Instance::new(gpu.entry(), &gpu.instance);
            let mut h264_caps = vk::VideoEncodeH264CapabilitiesKHR::default();
            let mut encode_caps = vk::VideoEncodeCapabilitiesKHR::default();
            let mut caps = vk::VideoCapabilitiesKHR::default().push_next(&mut encode_caps).push_next(&mut h264_caps);
            (video.fp().get_physical_device_video_capabilities_khr)(gpu.physical, &profile, &mut caps)
                .result()
                .context("video capabilities")?;
            let header = caps.std_header_version;
            let max = caps.max_coded_extent;
            let align = caps.min_bitstream_buffer_size_alignment;
            ensure!(
                max.width >= coded.0 && max.height >= coded.1,
                "encoder limit is {}x{}",
                max.width,
                max.height
            );
            eprintln!(
                "vulkan encoder: up to {}x{}, {} quality levels, {} reference slots, rate control {:?}",
                max.width, max.height, encode_caps.max_quality_levels, h264_caps.max_p_picture_l0_reference_count, encode_caps.rate_control_modes
            );
            let quality = quality.min(encode_caps.max_quality_levels - 1);

            let converter = Converter::new(gpu, screens, format, coded, Some(&profile))?;
            let source_view = gpu.view(
                converter.nv12,
                vk::Format::G8_B8R8_2PLANE_420_UNORM,
                vk::ImageAspectFlags::COLOR,
                vk::ImageUsageFlags::VIDEO_ENCODE_SRC_KHR,
            )?;

            // Session.
            let mut session = vk::VideoSessionKHR::null();
            let info = vk::VideoSessionCreateInfoKHR::default()
                .queue_family_index(encode_family)
                .video_profile(&profile)
                .picture_format(vk::Format::G8_B8R8_2PLANE_420_UNORM)
                .reference_picture_format(vk::Format::G8_B8R8_2PLANE_420_UNORM)
                .max_coded_extent(extent)
                .max_dpb_slots(2)
                .max_active_reference_pictures(1)
                .std_header_version(&header);
            (queue.fp().create_video_session_khr)(d.handle(), &info, ptr::null(), &mut session)
                .result()
                .context("video session")?;
            let destroy = queue.fp().destroy_video_session_khr;
            gpu.keep(move |d| destroy(d.handle(), session, ptr::null()));
            let mut count = 0;
            (queue.fp().get_video_session_memory_requirements_khr)(d.handle(), session, &mut count, ptr::null_mut()).result()?;
            let mut needs = vec![vk::VideoSessionMemoryRequirementsKHR::default(); count as usize];
            (queue.fp().get_video_session_memory_requirements_khr)(d.handle(), session, &mut count, needs.as_mut_ptr()).result()?;
            let mut binds = vec![];
            for need in &needs {
                let r = need.memory_requirements;
                let memory = gpu.allocate(
                    &vk::MemoryAllocateInfo::default()
                        .allocation_size(r.size)
                        .memory_type_index(gpu.memory_type(r.memory_type_bits, vk::MemoryPropertyFlags::empty())?),
                )?;
                binds.push(
                    vk::BindVideoSessionMemoryInfoKHR::default()
                        .memory_bind_index(need.memory_bind_index)
                        .memory(memory)
                        .memory_size(r.size),
                );
            }
            (queue.fp().bind_video_session_memory_khr)(d.handle(), session, binds.len() as u32, binds.as_ptr()).result()?;

            let (parameters, headers) = parameters(d, &queue, &encode, session, size, coded, fps, quality)?;
            let destroy = queue.fp().destroy_video_session_parameters_khr;
            gpu.keep(move |d| destroy(d.handle(), parameters, ptr::null()));

            // Reference pictures: one image with two layers.
            let mut profiles = vk::VideoProfileListInfoKHR::default().profiles(std::slice::from_ref(&profile));
            let dpb = gpu.image(
                &vk::ImageCreateInfo::default()
                    .image_type(vk::ImageType::TYPE_2D)
                    .format(vk::Format::G8_B8R8_2PLANE_420_UNORM)
                    .extent(extent.into())
                    .mip_levels(1)
                    .array_layers(2)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .usage(vk::ImageUsageFlags::VIDEO_ENCODE_DPB_KHR)
                    .push_next(&mut profiles),
            )?;
            gpu.bind_image(dpb, None)?;
            let dpb_view = gpu.image_view(
                &vk::ImageViewCreateInfo::default()
                    .image(dpb)
                    .view_type(vk::ImageViewType::TYPE_2D_ARRAY)
                    .format(vk::Format::G8_B8R8_2PLANE_420_UNORM)
                    .subresource_range(layers(vk::ImageAspectFlags::COLOR).layer_count(2)),
            )?;

            let capacity = (4u64 << 20).next_multiple_of(align);
            let mut profiles = vk::VideoProfileListInfoKHR::default().profiles(std::slice::from_ref(&profile));
            let bitstream = gpu.buffer(
                &vk::BufferCreateInfo::default()
                    .size(capacity)
                    .usage(vk::BufferUsageFlags::VIDEO_ENCODE_DST_KHR)
                    .push_next(&mut profiles),
            )?;
            let r = d.get_buffer_memory_requirements(bitstream);
            use vk::MemoryPropertyFlags as M;
            let host = gpu
                .memory_type(r.memory_type_bits, M::HOST_VISIBLE | M::HOST_COHERENT | M::HOST_CACHED)
                .or_else(|_| gpu.memory_type(r.memory_type_bits, M::HOST_VISIBLE | M::HOST_COHERENT))?;
            let memory = gpu.allocate(&vk::MemoryAllocateInfo::default().allocation_size(r.size).memory_type_index(host))?;
            d.bind_buffer_memory(bitstream, memory, 0)?;
            let mapped = d.map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())? as *const u8;

            let mut feedback = vk::QueryPoolVideoEncodeFeedbackCreateInfoKHR::default().encode_feedback_flags(
                vk::VideoEncodeFeedbackFlagsKHR::BITSTREAM_BUFFER_OFFSET | vk::VideoEncodeFeedbackFlagsKHR::BITSTREAM_BYTES_WRITTEN,
            );
            let mut query_info = vk::QueryPoolCreateInfo::default()
                .query_type(vk::QueryType::VIDEO_ENCODE_FEEDBACK_KHR)
                .query_count(1);
            feedback.p_next = (&raw const profile).cast();
            query_info.p_next = (&raw const feedback).cast();
            let query = d.create_query_pool(&query_info, None)?;
            gpu.keep(move |d| d.destroy_query_pool(query, None));
            let fence = d.create_fence(&vk::FenceCreateInfo::default(), None)?;
            gpu.keep(move |d| d.destroy_fence(fence, None));

            Ok(Self {
                converter,
                queue,
                encode,
                session,
                parameters,
                headers,
                dpb,
                dpb_view,
                source_view,
                bitstream,
                mapped,
                query,
                cmd: gpu.command_buffer(encode_family)?,
                encode_queue,
                fence,
                coded: extent,
                capacity,
                fps,
                bitrate,
                active_bitrate: bitrate,
                quality,
                frame: 0,
                since_idr: 0,
                idr_count: 0,
            })
        }
    }

    pub fn set_bitrate(&mut self, bitrate: u64) {
        self.bitrate = bitrate;
    }

    /// Encode one screen image and append it to `out` as Annex B.
    pub fn encode(&mut self, gpu: &Gpu, index: usize, idr: bool, out: &mut Vec<u8>) -> Result<()> {
        use vk::{AccessFlags2 as A, ImageLayout as L, PipelineStageFlags2 as S};
        let d = &gpu.device;
        let first = self.frame == 0;
        let idr = idr || first;
        if idr {
            self.since_idr = 0;
        }
        self.frame += 1;
        self.converter.submit(gpu, index, self.frame, |_| {})?;

        unsafe {
            d.begin_command_buffer(
                self.cmd,
                &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
            d.cmd_reset_query_pool(self.cmd, self.query, 0, 1);
            let base = vk::ImageMemoryBarrier2::default()
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .src_stage_mask(S::VIDEO_ENCODE_KHR)
                .dst_stage_mask(S::VIDEO_ENCODE_KHR);
            let mut barriers = vec![
                base.image(self.converter.nv12)
                    .subresource_range(layers(vk::ImageAspectFlags::COLOR))
                    .old_layout(L::GENERAL)
                    .new_layout(L::VIDEO_ENCODE_SRC_KHR)
                    .dst_access_mask(A::VIDEO_ENCODE_READ_KHR),
            ];
            let dpb = base
                .image(self.dpb)
                .subresource_range(layers(vk::ImageAspectFlags::COLOR).layer_count(2))
                .new_layout(L::VIDEO_ENCODE_DPB_KHR);
            barriers.push(if first {
                dpb.old_layout(L::UNDEFINED)
                    .dst_access_mask(A::VIDEO_ENCODE_READ_KHR | A::VIDEO_ENCODE_WRITE_KHR)
            } else {
                dpb.old_layout(L::VIDEO_ENCODE_DPB_KHR)
                    .src_access_mask(A::VIDEO_ENCODE_WRITE_KHR)
                    .dst_access_mask(A::VIDEO_ENCODE_READ_KHR | A::VIDEO_ENCODE_WRITE_KHR)
            });
            barrier(self.cmd, d, &barriers);

            // The two slots swap roles each frame.
            let setup = (self.frame % 2) as i32;
            let picture = |layer: i32| {
                vk::VideoPictureResourceInfoKHR::default()
                    .coded_extent(self.coded)
                    .base_array_layer(layer as u32)
                    .image_view_binding(self.dpb_view)
            };
            let reference_info = |number: u32, idr: bool| StdVideoEncodeH264ReferenceInfo {
                primary_pic_type: picture_type(idr),
                FrameNum: number % MAX_FRAME_NUM,
                PicOrderCnt: (number * 2) as i32,
                ..std::mem::zeroed()
            };
            let (setup_picture, previous_picture) = (picture(setup), picture(1 - setup));
            let setup_std = reference_info(self.since_idr, idr);
            let previous_std = reference_info(self.since_idr.wrapping_sub(1), self.since_idr == 1);
            let mut setup_h264 = vk::VideoEncodeH264DpbSlotInfoKHR::default().std_reference_info(&setup_std);
            let mut setup_begin_h264 = setup_h264;
            let mut previous_h264 = vk::VideoEncodeH264DpbSlotInfoKHR::default().std_reference_info(&previous_std);
            let setup_slot = vk::VideoReferenceSlotInfoKHR::default()
                .slot_index(setup)
                .picture_resource(&setup_picture)
                .push_next(&mut setup_h264);
            let opening = vk::VideoReferenceSlotInfoKHR::default()
                .slot_index(-1)
                .picture_resource(&setup_picture)
                .push_next(&mut setup_begin_h264);
            let previous = vk::VideoReferenceSlotInfoKHR::default()
                .slot_index(1 - setup)
                .picture_resource(&previous_picture)
                .push_next(&mut previous_h264);
            let slots = [opening, previous];
            let slots = if idr { &slots[..1] } else { &slots[..] };

            // Optional in the specification, but without it NVIDIA's driver (620.85) fails vkEndCommandBuffer
            // with ERROR_INVALID_VIDEO_STD_PARAMETERS_KHR.
            let mut h264_layer = vk::VideoEncodeH264RateControlLayerInfoKHR::default();
            let mut h264_layer_after = h264_layer;
            let fps = self.fps;
            let layer = |bitrate| {
                vk::VideoEncodeRateControlLayerInfoKHR::default()
                    .average_bitrate(bitrate)
                    .max_bitrate(bitrate)
                    .frame_rate_numerator(fps)
                    .frame_rate_denominator(1)
            };
            let before = [layer(self.active_bitrate).push_next(&mut h264_layer)];
            let after = [layer(self.bitrate).push_next(&mut h264_layer_after)];
            // A buffer of one frame keeps every frame close to the same size.
            let window = 1000u32.div_ceil(self.fps);
            let rate = |layers| {
                vk::VideoEncodeRateControlInfoKHR::default()
                    .rate_control_mode(vk::VideoEncodeRateControlModeFlagsKHR::CBR)
                    .layers(layers)
                    .virtual_buffer_size_in_ms(window)
                    .initial_virtual_buffer_size_in_ms(window)
            };
            let h264_rate = || {
                vk::VideoEncodeH264RateControlInfoKHR::default()
                    .gop_frame_count(u32::MAX)
                    .idr_period(u32::MAX)
                    .temporal_layer_count(1)
            };
            let (mut rate1, mut rate2, mut h1, mut h2) = (rate(&before), rate(&after), h264_rate(), h264_rate());
            let mut begin = vk::VideoBeginCodingInfoKHR::default()
                .video_session(self.session)
                .video_session_parameters(self.parameters)
                .reference_slots(slots);
            if !first {
                begin = begin.push_next(&mut rate1).push_next(&mut h1);
            }
            (self.queue.fp().cmd_begin_video_coding_khr)(self.cmd, &begin);
            if first || self.bitrate != self.active_bitrate {
                use vk::VideoCodingControlFlagsKHR as C;
                let mut level = vk::VideoEncodeQualityLevelInfoKHR::default().quality_level(self.quality);
                let mut control = vk::VideoCodingControlInfoKHR::default()
                    .flags(C::ENCODE_RATE_CONTROL)
                    .push_next(&mut rate2)
                    .push_next(&mut h2);
                if first {
                    control = control.push_next(&mut level);
                    control.flags |= C::RESET | C::ENCODE_QUALITY_LEVEL;
                }
                (self.queue.fp().cmd_control_video_coding_khr)(self.cmd, &control);
                self.active_bitrate = self.bitrate;
            }

            let mut lists: StdVideoEncodeH264ReferenceListsInfo = std::mem::zeroed();
            lists.RefPicList0 = [0xff; 32];
            lists.RefPicList1 = [0xff; 32];
            if !idr {
                lists.RefPicList0[0] = (1 - setup) as u8;
            }
            let mut std_picture: StdVideoEncodeH264PictureInfo = std::mem::zeroed();
            std_picture.flags.set_IdrPicFlag(idr as u32);
            std_picture.flags.set_is_reference(1);
            std_picture.idr_pic_id = self.idr_count;
            std_picture.primary_pic_type = picture_type(idr);
            std_picture.frame_num = self.since_idr % MAX_FRAME_NUM;
            std_picture.PicOrderCnt = (self.since_idr * 2) as i32;
            std_picture.pRefLists = &lists;
            let slice_header = StdVideoEncodeH264SliceHeader {
                slice_type: if idr {
                    StdVideoH264SliceType_STD_VIDEO_H264_SLICE_TYPE_I
                } else {
                    StdVideoH264SliceType_STD_VIDEO_H264_SLICE_TYPE_P
                },
                ..std::mem::zeroed()
            };
            let slices = [vk::VideoEncodeH264NaluSliceInfoKHR::default().std_slice_header(&slice_header)];
            let mut h264 = vk::VideoEncodeH264PictureInfoKHR::default()
                .nalu_slice_entries(&slices)
                .std_picture_info(&std_picture);
            let references = [previous];
            let info = vk::VideoEncodeInfoKHR::default()
                .dst_buffer(self.bitstream)
                .dst_buffer_range(self.capacity)
                .src_picture_resource(
                    vk::VideoPictureResourceInfoKHR::default()
                        .coded_extent(self.coded)
                        .image_view_binding(self.source_view),
                )
                .setup_reference_slot(&setup_slot)
                .reference_slots(if idr { &[] } else { &references })
                .push_next(&mut h264);
            d.cmd_begin_query(self.cmd, self.query, 0, vk::QueryControlFlags::empty());
            (self.encode.fp().cmd_encode_video_khr)(self.cmd, &info);
            d.cmd_end_query(self.cmd, self.query, 0);
            (self.queue.fp().cmd_end_video_coding_khr)(self.cmd, &vk::VideoEndCodingInfoKHR::default());
            d.end_command_buffer(self.cmd)
                .with_context(|| format!("recording frame {}, idr {idr}", self.frame))?;

            let wait = [vk::SemaphoreSubmitInfo::default()
                .semaphore(self.converter.done)
                .value(self.frame)
                .stage_mask(S::VIDEO_ENCODE_KHR)];
            let cmds = [vk::CommandBufferSubmitInfo::default().command_buffer(self.cmd)];
            d.queue_submit2(
                self.encode_queue,
                &[vk::SubmitInfo2::default().wait_semaphore_infos(&wait).command_buffer_infos(&cmds)],
                self.fence,
            )
            .context("encode submit")?;
            d.wait_for_fences(&[self.fence], true, 1_000_000_000).context("encode wait")?;
            d.reset_fences(&[self.fence])?;

            // Offset, size, status.
            let mut result = [[0u32; 3]];
            d.get_query_pool_results(self.query, 0, &mut result, vk::QueryResultFlags::WITH_STATUS_KHR)?;
            let [offset, bytes, status] = result[0];
            ensure!(
                status as i32 == vk::QueryResultStatusKHR::COMPLETE.as_raw(),
                "encoding failed with status {}",
                status as i32
            );
            if idr {
                out.extend(&self.headers);
                self.idr_count = self.idr_count.wrapping_add(1);
            }
            out.extend(std::slice::from_raw_parts(self.mapped.add(offset as usize), bytes as usize));
        }
        self.since_idr += 1;
        Ok(())
    }
}

const LOG2_MAX_FRAME_NUM: u32 = 8;
const MAX_FRAME_NUM: u32 = 1 << LOG2_MAX_FRAME_NUM;

fn picture_type(idr: bool) -> StdVideoH264PictureType {
    if idr {
        StdVideoH264PictureType_STD_VIDEO_H264_PICTURE_TYPE_IDR
    } else {
        StdVideoH264PictureType_STD_VIDEO_H264_PICTURE_TYPE_P
    }
}

/// Create the SPS and PPS, and return them encoded.
#[allow(clippy::too_many_arguments)]
fn parameters(
    d: &ash::Device,
    queue: &khr::video_queue::Device,
    encode: &khr::video_encode_queue::Device,
    session: vk::VideoSessionKHR,
    size: (u32, u32),
    coded: (u32, u32),
    fps: u32,
    quality: u32,
) -> Result<(vk::VideoSessionParametersKHR, Vec<u8>)> {
    unsafe {
        let mut vui: StdVideoH264SequenceParameterSetVui = std::mem::zeroed();
        vui.flags.set_video_signal_type_present_flag(1);
        vui.flags.set_color_description_present_flag(1);
        vui.flags.set_timing_info_present_flag(1);
        vui.flags.set_bitstream_restriction_flag(1); // tells decoders not to hold frames back
        vui.video_format = 5;
        (vui.colour_primaries, vui.transfer_characteristics, vui.matrix_coefficients) = (1, 1, 1); // BT.709
        (vui.num_units_in_tick, vui.time_scale) = (1, fps * 2);
        (vui.max_num_reorder_frames, vui.max_dec_frame_buffering) = (0, 1);

        let mut sps: StdVideoH264SequenceParameterSet = std::mem::zeroed();
        sps.flags.set_direct_8x8_inference_flag(1);
        sps.flags.set_frame_mbs_only_flag(1);
        sps.flags.set_vui_parameters_present_flag(1);
        sps.flags.set_frame_cropping_flag((size != coded) as u32);
        sps.profile_idc = StdVideoH264ProfileIdc_STD_VIDEO_H264_PROFILE_IDC_HIGH;
        sps.level_idc = StdVideoH264LevelIdc_STD_VIDEO_H264_LEVEL_IDC_5_2;
        sps.chroma_format_idc = StdVideoH264ChromaFormatIdc_STD_VIDEO_H264_CHROMA_FORMAT_IDC_420;
        sps.log2_max_frame_num_minus4 = (LOG2_MAX_FRAME_NUM - 4) as u8;
        sps.pic_order_cnt_type = StdVideoH264PocType_STD_VIDEO_H264_POC_TYPE_2;
        sps.max_num_ref_frames = 1;
        sps.pic_width_in_mbs_minus1 = coded.0 / 16 - 1;
        sps.pic_height_in_map_units_minus1 = coded.1 / 16 - 1;
        sps.frame_crop_right_offset = (coded.0 - size.0) / 2;
        sps.frame_crop_bottom_offset = (coded.1 - size.1) / 2;
        sps.pSequenceParameterSetVui = &vui;

        let mut pps: StdVideoH264PictureParameterSet = std::mem::zeroed();
        pps.flags.set_transform_8x8_mode_flag(1);
        pps.flags.set_entropy_coding_mode_flag(1);
        pps.flags.set_deblocking_filter_control_present_flag(1);

        let (all_sps, all_pps) = ([sps], [pps]);
        let add = vk::VideoEncodeH264SessionParametersAddInfoKHR::default()
            .std_sp_ss(&all_sps)
            .std_pp_ss(&all_pps);
        let mut h264 = vk::VideoEncodeH264SessionParametersCreateInfoKHR::default()
            .max_std_sps_count(1)
            .max_std_pps_count(1)
            .parameters_add_info(&add);
        let mut level = vk::VideoEncodeQualityLevelInfoKHR::default().quality_level(quality);
        let info = vk::VideoSessionParametersCreateInfoKHR::default()
            .video_session(session)
            .push_next(&mut h264)
            .push_next(&mut level);
        let mut parameters = vk::VideoSessionParametersKHR::null();
        (queue.fp().create_video_session_parameters_khr)(d.handle(), &info, ptr::null(), &mut parameters)
            .result()
            .context("SPS and PPS")?;

        let mut which = vk::VideoEncodeH264SessionParametersGetInfoKHR::default()
            .write_std_sps(true)
            .write_std_pps(true);
        let get = vk::VideoEncodeSessionParametersGetInfoKHR::default()
            .video_session_parameters(parameters)
            .push_next(&mut which);
        let mut length = 0;
        let f = encode.fp().get_encoded_video_session_parameters_khr;
        f(d.handle(), &get, ptr::null_mut(), &mut length, ptr::null_mut())
            .result()
            .context("size of the encoded SPS and PPS")?;
        let mut bytes = vec![0u8; length];
        f(d.handle(), &get, ptr::null_mut(), &mut length, bytes.as_mut_ptr().cast())
            .result()
            .context("encoded SPS and PPS")?;
        bytes.truncate(length);
        Ok((parameters, bytes))
    }
}
