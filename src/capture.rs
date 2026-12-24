//! Screen capture with ext-image-copy-capture-v1 into DMA-BUFs.
use crate::gpu::{Gpu, ScreenImage};
use anyhow::{Context, Result, bail};
use ash::vk;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::os::fd::AsFd;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_buffer, wl_output, wl_registry};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_image_capture_source_v1::ExtImageCaptureSourceV1, ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_frame_v1::{self as frame, ExtImageCopyCaptureFrameV1},
    ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1, Options},
    ext_image_copy_capture_session_v1::{self as session, ExtImageCopyCaptureSessionV1},
};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1::{Flags, ZwpLinuxBufferParamsV1},
    zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
};

pub const BUFFERS: usize = 3;

/// DRM formats the converter can read.
const FORMATS: [(&[u8; 4], vk::Format); 4] = [
    (b"XR24", vk::Format::B8G8R8A8_UNORM),
    (b"AR24", vk::Format::B8G8R8A8_UNORM),
    (b"XB24", vk::Format::R8G8B8A8_UNORM),
    (b"XR30", vk::Format::A2R10G10B10_UNORM_PACK32),
];

#[derive(Default)]
struct State {
    names: Vec<(wl_output::WlOutput, String)>,
    size: (u32, u32),
    formats: Vec<(u32, Vec<u64>)>,
    constrained: bool,
    stopped: bool,
    presented: u64,
    answer: Option<Result<u64, String>>,
}

/// When a captured frame passed each point, in nanoseconds of CLOCK_MONOTONIC.
#[derive(Clone, Copy)]
pub struct Captured {
    pub index: usize,
    /// The compositor's own time for the frame.
    pub presented: u64,
    /// The compositor said the copy is ready.
    pub ready: u64,
    /// The GPU finished the copy.
    pub fenced: u64,
}

pub struct Capture {
    queue: EventQueue<State>,
    state: State,
    session: ExtImageCopyCaptureSessionV1,
    frame: Option<ExtImageCopyCaptureFrameV1>,
    buffers: Vec<wl_buffer::WlBuffer>,
    next: usize,
    pub size: (u32, u32),
    pub format: vk::Format,
    pub images: Vec<ScreenImage>,
}

pub fn now() -> u64 {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

impl Capture {
    pub fn new(gpu: &Gpu, output: &str) -> Result<Self> {
        let connection = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
        let qh = queue.handle();
        let sources: ExtOutputImageCaptureSourceManagerV1 = globals.bind(&qh, 1..=1, ())?;
        let manager: ExtImageCopyCaptureManagerV1 = globals.bind(&qh, 1..=1, ())?;
        let dmabuf: ZwpLinuxDmabufV1 = globals.bind(&qh, 3..=3, ())?;
        let mut state = State::default();
        for global in globals.contents().clone_list() {
            if global.interface == wl_output::WlOutput::interface().name {
                globals.registry().bind::<wl_output::WlOutput, _, _>(global.name, 4, &qh, ());
            }
        }
        queue.roundtrip(&mut state)?;
        let output = state
            .names
            .iter()
            .find(|(_, n)| n == output)
            .map(|(o, _)| o.clone())
            .with_context(|| format!("no output {output}"))?;

        let source = sources.create_source(&output, &qh, ());
        let session = manager.create_session(&source, Options::empty(), &qh, ());
        while !state.constrained {
            queue.blocking_dispatch(&mut state)?;
        }
        let (fourcc, format, modifiers) = FORMATS
            .iter()
            .find_map(|&(code, format)| {
                let code = u32::from_le_bytes(*code);
                state.formats.iter().find(|(f, _)| *f == code).map(|(_, m)| (code, format, m.clone()))
            })
            .with_context(|| format!("no known capture format in {:x?}", state.formats))?;

        let size = state.size;
        let mut images = vec![];
        let mut buffers = vec![];
        for _ in 0..BUFFERS {
            let image = ScreenImage::new(gpu, format, size, &modifiers)?;
            let params = dmabuf.create_params(&qh, ());
            for (i, &(offset, stride)) in image.planes.iter().enumerate() {
                params.add(
                    image.fd.as_fd(),
                    i as u32,
                    offset,
                    stride,
                    (image.modifier >> 32) as u32,
                    image.modifier as u32,
                );
            }
            buffers.push(params.create_immed(size.0 as i32, size.1 as i32, fourcc, Flags::empty(), &qh, ()));
            images.push(image);
        }
        eprintln!(
            "capture: {}x{} {} modifier {:#x}",
            size.0,
            size.1,
            String::from_utf8_lossy(&fourcc.to_le_bytes()),
            images[0].modifier
        );
        let mut capture = Self {
            queue,
            state,
            session,
            frame: None,
            buffers,
            next: 0,
            size,
            format,
            images,
        };
        capture.request();
        Ok(capture)
    }

    /// Ask for the next changed frame.
    fn request(&mut self) {
        let qh = self.queue.handle();
        let frame = self.session.create_frame(&qh, ());
        frame.attach_buffer(&self.buffers[self.next]);
        frame.damage_buffer(0, 0, self.size.0 as i32, self.size.1 as i32);
        frame.capture();
        self.frame = Some(frame);
    }

    /// Wait for a changed frame until `deadline`. The image stays valid until the next frame is returned.
    ///
    /// The frame after it is already requested when this returns. Hyprland answers a waiting request about 1 ms after an
    /// app draws, but one that comes after the drawing only around 10 ms later. So never delay requests to limit the rate.
    pub fn next(&mut self, deadline: u64) -> Result<Option<Captured>> {
        let answer = loop {
            self.queue.dispatch_pending(&mut self.state)?;
            if let Some(answer) = self.state.answer.take() {
                break answer;
            }
            if self.state.stopped {
                bail!("the compositor ended the capture");
            }
            if self.state.size != self.size {
                bail!("the screen has another size now");
            }
            self.queue.flush()?;
            let Some(guard) = self.queue.prepare_read() else { continue };
            let left = deadline.saturating_sub(now());
            let timeout = Timespec {
                tv_sec: (left / 1_000_000_000) as _,
                tv_nsec: (left % 1_000_000_000) as _,
            };
            let ready = match poll(&mut [PollFd::new(&guard.connection_fd(), PollFlags::IN)], Some(&timeout)) {
                Err(rustix::io::Errno::INTR) => continue,
                other => other?,
            };
            if ready == 0 {
                return Ok(None);
            }
            guard.read()?;
        };
        let ready = answer.map_err(|e| anyhow::anyhow!("capture failed: {e}"))?;
        let (index, presented) = (self.next, self.state.presented);
        self.frame.take().unwrap().destroy();
        self.next = (self.next + 1) % BUFFERS;
        self.request();
        self.queue.flush()?;

        // "Ready" may come before the GPU has finished; the buffer's fence says when it has.
        let mut fds = [PollFd::new(&self.images[index].fd, PollFlags::IN)];
        if poll(
            &mut fds,
            Some(&Timespec {
                tv_sec: 0,
                tv_nsec: 100_000_000,
            }),
        )? == 0
        {
            bail!("the compositor's copy did not finish");
        }
        Ok(Some(Captured {
            index,
            presented,
            ready,
            fenced: now(),
        }))
    }
}

impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(state: &mut Self, output: &wl_output::WlOutput, event: wl_output::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_output::Event::Name { name } = event {
            state.names.push((output.clone(), name));
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, ()> for State {
    fn event(state: &mut Self, _: &ExtImageCopyCaptureSessionV1, event: session::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            session::Event::BufferSize { width, height } => state.size = (width, height),
            session::Event::DmabufFormat { format, modifiers } => {
                let modifiers = modifiers.as_chunks().0.iter().map(|c| u64::from_ne_bytes(*c)).collect();
                state.formats.push((format, modifiers));
            }
            session::Event::Done => state.constrained = true,
            session::Event::Stopped => state.stopped = true,
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, ()> for State {
    fn event(state: &mut Self, _: &ExtImageCopyCaptureFrameV1, event: frame::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            frame::Event::PresentationTime {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
            } => {
                state.presented = ((tv_sec_hi as u64) << 32 | tv_sec_lo as u64) * 1_000_000_000 + tv_nsec as u64;
            }
            frame::Event::Ready => state.answer = Some(Ok(now())),
            frame::Event::Failed { reason } => state.answer = Some(Err(format!("{reason:?}"))),
            _ => {}
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
delegate_noop!(State: ignore ZwpLinuxDmabufV1);
delegate_noop!(State: ignore ZwpLinuxBufferParamsV1);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore ExtImageCaptureSourceV1);
delegate_noop!(State: ignore ExtOutputImageCaptureSourceManagerV1);
delegate_noop!(State: ignore ExtImageCopyCaptureManagerV1);
