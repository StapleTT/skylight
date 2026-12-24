//! The host's cursor images. The picture comes without a cursor, and the viewer's own computer draws it, so it moves at once.
use crate::theme::{self, Area, Found, Theme};
use anyhow::{Context, Result, bail};
use rustix::fs::{MemfdFlags, ftruncate, memfd_create};
use std::env::var_os;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use tokio::io::unix::AsyncFd;
use tokio::time::Instant;
use wayland_client::backend::WaylandError;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_buffer, wl_output, wl_pointer, wl_registry, wl_seat, wl_shm, wl_shm_pool};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_image_capture_source_v1::ExtImageCaptureSourceV1, ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_cursor_session_v1::{self as cursor, ExtImageCopyCaptureCursorSessionV1},
    ext_image_copy_capture_frame_v1::{self as frame, ExtImageCopyCaptureFrameV1},
    ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1,
    ext_image_copy_capture_session_v1::{self as session, ExtImageCopyCaptureSessionV1},
};

use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1::{self as copy, ZwlrScreencopyFrameV1},
    zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
};

/// How far around the pointer to look for the cursor, as it may be moving.
const AROUND: i32 = 128;
/// How often to look at a cursor that is not recognized, as the screen under it may be changing.
const TRIES: u32 = 12;
const TRY_AGAIN: Duration = Duration::from_millis(60);
/// A mistake must not last: the two copies may show different moments, and a hidden cursor is hard to get back.
const LOOK_AGAIN: Duration = Duration::from_secs(1);

/// Larger ones are not cursors.
const LARGEST: u32 = 1024;

/// A cursor without its empty margins, as RGBA. An invisible one has no size, and an unknown one only a height.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Cursor {
    pub width: u16,
    pub height: u16,
    /// The pixel that points.
    pub hotspot: (u16, u16),
    pub pixels: Vec<u8>,
    /// What CSS calls it, or empty. For viewers that show their own cursors instead of this image.
    pub name: &'static str,
}

impl Cursor {
    fn unknown() -> Self {
        Self {
            height: 1,
            ..Self::default()
        }
    }

    /// From little-endian ARGB with its colors multiplied by alpha, as Wayland has it.
    pub fn new(argb: &[u8], width: usize, hotspot: (i32, i32)) -> Self {
        let (pixels, _) = argb.as_chunks::<4>();
        let visible = || pixels.iter().enumerate().filter(|(_, p)| p[3] != 0).map(|(i, _)| (i % width, i / width));
        let Some(left) = visible().map(|p| p.0).min() else {
            return Self::default();
        };
        let right = visible().map(|p| p.0).max().unwrap();
        let (top, bottom) = (visible().next().unwrap().1, visible().next_back().unwrap().1);
        let place = |at: i32, from: usize, to: usize| (at.clamp(from as i32, to as i32) as usize - from) as u16;
        Self {
            width: (right - left + 1) as u16,
            height: (bottom - top + 1) as u16,
            hotspot: (place(hotspot.0, left, right), place(hotspot.1, top, bottom)),
            pixels: (top..=bottom)
                .flat_map(|y| &pixels[y * width + left..=y * width + right])
                .flat_map(|&[b, g, r, a]| {
                    let plain = |c: u8| (c as u32 * 255 / (a as u32).max(1)).min(255) as u8;
                    [plain(r), plain(g), plain(b), a]
                })
                .collect(),
            name: "",
        }
    }
}

#[derive(Default)]
struct State {
    outputs: Vec<(wl_output::WlOutput, String)>,
    size: (u32, u32),
    /// Size and format of the buffer were told anew.
    constrained: bool,
    has_argb: bool,
    hotspot: (i32, i32),
    /// Where each output is among all of them.
    places: Vec<(wl_output::WlOutput, i32, i32)>,
    /// The cursor may look different now.
    changed: bool,
    /// Copies of the screen with and without the cursor.
    copies: [Copy; 2],
    /// Whether the last request succeeded.
    answer: Option<bool>,
    stopped: bool,
}

#[derive(Default)]
struct Copy {
    /// Format, width, height and bytes per row.
    wanted: Option<(wl_shm::Format, u32, u32, u32)>,
    done: Option<bool>,
}

struct Buffer {
    memory: File,
    buffer: wl_buffer::WlBuffer,
    size: (u32, u32),
    stride: u32,
    format: wl_shm::Format,
}

impl Buffer {
    fn new(shm: &wl_shm::WlShm, size: (u32, u32), stride: u32, format: wl_shm::Format, qh: &QueueHandle<State>) -> Result<Self> {
        let bytes = stride * size.1;
        let memory = memfd_create("skylight-cursor", MemfdFlags::CLOEXEC)?;
        ftruncate(&memory, bytes as u64)?;
        let pool = shm.create_pool(memory.as_fd(), bytes as i32, qh, ());
        let buffer = pool.create_buffer(0, size.0 as i32, size.1 as i32, stride as i32, format, qh, ());
        pool.destroy();
        Ok(Self {
            memory: memory.into(),
            buffer,
            size,
            stride,
            format,
        })
    }

    fn area(&self) -> Result<Area> {
        use wl_shm::Format::{Abgr8888, Argb8888, Xbgr8888, Xrgb8888};
        let mut bytes = vec![0; (self.stride * self.size.1) as usize];
        self.memory.read_exact_at(&mut bytes, 0)?;
        let rows = bytes.chunks(self.stride as usize).map(|row| &row[..self.size.0 as usize * 4]);
        let pixels = rows.flat_map(|row| row.as_chunks::<4>().0);
        Ok(Area {
            width: self.size.0 as usize,
            pixels: match self.format {
                Xrgb8888 | Argb8888 => pixels.map(|p| [p[2], p[1], p[0]]).collect(),
                Xbgr8888 | Abgr8888 => pixels.map(|p| [p[0], p[1], p[2]]).collect(),
                other => bail!("cannot read a screen in {other:?}"),
            },
        })
    }
}

pub struct Cursors {
    socket: AsyncFd<OwnedFd>,
    queue: EventQueue<State>,
    state: State,
    shm: wl_shm::WlShm,
    session: ExtImageCopyCaptureSessionV1,
    frame: Option<ExtImageCopyCaptureFrameV1>,
    buffer: Option<Buffer>,
    last: Option<Cursor>,
    output: wl_output::WlOutput,
    screencopy: Option<ZwlrScreencopyManagerV1>,
    copies: Vec<(ZwlrScreencopyFrameV1, Option<Buffer>)>,
    theme: Option<(u32, Theme)>,
    tries: u32,
    look_at: Option<Instant>,
    /// Of the screen, in quarters.
    scale: Arc<AtomicU32>,
}

impl Cursors {
    /// There must be a pointer already, for example the virtual one of input.rs.
    pub fn new(output: &str, scale: Arc<AtomicU32>) -> Result<Self> {
        let connection = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
        let qh = queue.handle();
        let sources: ExtOutputImageCaptureSourceManagerV1 = globals.bind(&qh, 1..=1, ())?;
        let manager: ExtImageCopyCaptureManagerV1 = globals.bind(&qh, 1..=1, ())?;
        let shm: wl_shm::WlShm = globals.bind(&qh, 1..=1, ())?;
        let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=7, ())?;
        for global in globals.contents().clone_list() {
            if global.interface == wl_output::WlOutput::interface().name {
                globals.registry().bind::<wl_output::WlOutput, _, _>(global.name, 4, &qh, ());
            }
        }
        let mut state = State::default();
        queue.roundtrip(&mut state)?;
        let (output, _) = state
            .outputs
            .iter()
            .find(|(_, n)| n == output)
            .with_context(|| format!("no output {output}"))?;
        let output = output.clone();
        let source = sources.create_source(&output, &qh, ());
        let pointer = seat.get_pointer(&qh, ());
        let session = manager
            .create_pointer_cursor_session(&source, &pointer, &qh, ())
            .get_capture_session(&qh, ());
        Ok(Self {
            // SAFETY: an OwnedFd stays the same open file until it is dropped, which the AsyncFd does.
            socket: unsafe { AsyncFd::register(connection.as_fd().try_clone_to_owned()?)? },
            queue,
            state,
            shm,
            session,
            frame: None,
            buffer: None,
            last: None,
            output,
            screencopy: globals.bind(&qh, 1..=1, ()).ok(),
            copies: vec![],
            theme: None,
            tries: 0,
            look_at: Some(Instant::now()),
            scale,
        })
    }

    /// Wait until the cursor looks different from last time.
    pub async fn next(&mut self) -> Result<Cursor> {
        loop {
            self.queue.dispatch_pending(&mut self.state)?;
            if self.state.stopped {
                bail!("the compositor ended the capture of the cursor");
            }
            if let Some(succeeded) = self.state.answer.take() {
                self.frame.take().unwrap().destroy();
                if succeeded {
                    let Buffer { memory, size, .. } = self.buffer.as_ref().unwrap();
                    let mut argb = vec![0; (size.0 * size.1 * 4) as usize];
                    memory.read_exact_at(&mut argb, 0)?;
                    let cursor = Cursor::new(&argb, size.0 as usize, self.state.hotspot);
                    if cursor.width > 0 {
                        self.screencopy = None; // this compositor does deliver the image
                    }
                    if self.screencopy.is_none() && self.hidden_shape().is_none() && self.is_new(&cursor) {
                        return Ok(cursor);
                    }
                } else {
                    tokio::time::sleep(Duration::from_millis(50)).await; // usually another size is on its way
                }
            }
            if self.frame.is_none() && self.state.constrained {
                self.request()?;
            }
            if std::mem::take(&mut self.state.changed) {
                self.tries = 0;
                self.look_at = Some(Instant::now());
                if let Some(shape) = self.hidden_shape() {
                    let scale = self.scale.load(Ordering::Relaxed) as f64 / 4.0;
                    let cursor = theme::shape(shape, scale).unwrap_or_else(Cursor::unknown);
                    if self.is_new(&cursor) {
                        return Ok(cursor);
                    }
                }
            }
            if let Some(cursor) = self.look()?
                && self.hidden_shape().is_none()
                && self.is_new(&cursor)
            {
                return Ok(cursor);
            }
            match self.queue.flush() {
                Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                result => result?,
            }
            let Some(guard) = self.queue.prepare_read() else { continue };
            let mut ready = tokio::select! {
                ready = self.socket.readable() => ready?,
                () = tokio::time::sleep_until(self.look_at.unwrap_or_else(Instant::now)), if self.look_at.is_some() => continue,
            };
            match guard.read() {
                Ok(0) => ready.clear_ready(),
                Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => ready.clear_ready(),
                result => drop(result?),
            }
        }
    }

    fn hidden_shape(&self) -> Option<usize> {
        theme::hidden_shape(self.state.size)
    }

    fn is_new(&mut self, cursor: &Cursor) -> bool {
        let new = self.last.as_ref() != Some(cursor);
        self.last = Some(cursor.clone());
        new
    }

    /// Recognize the cursor by what it does to the screen, a step at a time.
    fn look(&mut self) -> Result<Option<Cursor>> {
        let hidden = self.hidden_shape().is_some() && self.copies.is_empty();
        let Some(screencopy) = self.screencopy.as_ref().filter(|_| !hidden) else {
            self.look_at = None;
            return Ok(None);
        };
        let qh = self.queue.handle();
        if self.copies.is_empty() {
            if self.look_at.is_none_or(|at| at > Instant::now()) || !self.state.constrained {
                return Ok(None);
            }
            self.look_at = None;
            self.state.copies = Default::default();
            let place = self.state.places.iter().find(|p| p.0 == self.output);
            let (Some((x, y)), Some(place)) = (pointer(), place) else {
                self.screencopy = None; // not Hyprland, so its bug is not to be expected either
                return Ok(None);
            };
            let (x, y) = (x - place.1 - AROUND, y - place.2 - AROUND);
            for (i, with_cursor) in [1, 0].into_iter().enumerate() {
                let copy = screencopy.capture_output_region(with_cursor, &self.output, x, y, 2 * AROUND, 2 * AROUND, &qh, i);
                self.copies.push((copy, None));
            }
        }
        for (i, (copy, buffer)) in self.copies.iter_mut().enumerate() {
            if let Some((format, width, height, stride)) = self.state.copies[i].wanted.take() {
                let new = Buffer::new(&self.shm, (width, height), stride, format, &qh)?;
                copy.copy(&new.buffer);
                *buffer = Some(new);
            }
        }
        let [Copy { done: Some(first), .. }, Copy { done: Some(second), .. }] = self.state.copies else {
            return Ok(None);
        };
        let areas: Option<Vec<Area>> = self.copies.iter().map(|(_, buffer)| buffer.as_ref()?.area().ok()).collect();
        for (copy, buffer) in self.copies.drain(..) {
            copy.destroy();
            if let Some(buffer) = buffer {
                buffer.buffer.destroy();
            }
        }
        let width = self.state.size.0;
        if self.theme.as_ref().is_none_or(|t| t.0 != width) {
            self.theme = Some((width, Theme::load(width)));
        }
        let found = match areas {
            Some(areas) if first && second => self.theme.as_ref().unwrap().1.find(&areas[0], &areas[1]),
            _ => Found::Unknown,
        };
        self.tries += 1;
        Ok(match found {
            Found::Image(cursor) => {
                // Until the same is found again.
                if self.last.as_ref() != Some(&cursor) {
                    self.look_at = Some(Instant::now() + LOOK_AGAIN);
                }
                Some(cursor)
            }
            // The pointer may just have moved out of the area, or to another screen.
            Found::Hidden if self.tries < 3 => {
                self.look_at = Some(Instant::now() + TRY_AGAIN);
                None
            }
            Found::Hidden => {
                self.look_at = Some(Instant::now() + LOOK_AGAIN);
                Some(Cursor::default())
            }
            Found::Unknown if self.tries < TRIES => {
                self.look_at = Some(Instant::now() + TRY_AGAIN);
                None
            }
            Found::Unknown => Some(Cursor::unknown()),
        })
    }

    /// Ask for the image, which is answered as soon as it is another one than before.
    fn request(&mut self) -> Result<()> {
        let qh = self.queue.handle();
        let size = self.state.size;
        if self.buffer.as_ref().is_none_or(|b| b.size != size) {
            if size.0 == 0 || size.1 == 0 || size.0 > LARGEST || size.1 > LARGEST || !self.state.has_argb {
                bail!("cannot capture a cursor of {}x{}", size.0, size.1);
            }
            let new = Buffer::new(&self.shm, size, size.0 * 4, wl_shm::Format::Argb8888, &qh)?;
            if let Some(old) = self.buffer.replace(new) {
                old.buffer.destroy();
            }
        }
        let frame = self.session.create_frame(&qh, ());
        frame.attach_buffer(&self.buffer.as_ref().unwrap().buffer);
        frame.damage_buffer(0, 0, size.0 as i32, size.1 as i32);
        frame.capture();
        self.frame = Some(frame);
        Ok(())
    }
}

/// Where the pointer is among all outputs, from Hyprland's own socket. The position that the capture tells may be an old one.
fn pointer() -> Option<(i32, i32)> {
    let folder = Path::new(&var_os("XDG_RUNTIME_DIR")?)
        .join("hypr")
        .join(var_os("HYPRLAND_INSTANCE_SIGNATURE")?);
    let mut socket = UnixStream::connect(folder.join(".socket.sock")).ok()?;
    socket.set_read_timeout(Some(Duration::from_millis(100))).ok()?;
    socket.write_all(b"cursorpos").ok()?;
    let mut answer = String::new();
    socket.read_to_string(&mut answer).ok()?;
    let (x, y) = answer.split_once(',')?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
}

impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(state: &mut Self, output: &wl_output::WlOutput, event: wl_output::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_output::Event::Name { name } => state.outputs.push((output.clone(), name)),
            wl_output::Event::Geometry { x, y, .. } => {
                state.places.retain(|p| p.0 != *output);
                state.places.push((output.clone(), x, y));
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureCursorSessionV1, ()> for State {
    fn event(state: &mut Self, _: &ExtImageCopyCaptureCursorSessionV1, event: cursor::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            cursor::Event::Hotspot { x, y } => state.hotspot = (x, y),
            cursor::Event::Enter => state.changed = true,
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, ()> for State {
    fn event(state: &mut Self, _: &ExtImageCopyCaptureSessionV1, event: session::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            session::Event::BufferSize { width, height } => state.size = (width, height),
            session::Event::ShmFormat { format } => state.has_argb |= format == WEnum::Value(wl_shm::Format::Argb8888),
            session::Event::Done => {
                state.constrained = true;
                state.changed = true; // Hyprland says all this again whenever the cursor changes
            }
            session::Event::Stopped => state.stopped = true,
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, ()> for State {
    fn event(state: &mut Self, _: &ExtImageCopyCaptureFrameV1, event: frame::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            frame::Event::Ready => state.answer = Some(true),
            frame::Event::Failed { .. } => state.answer = Some(false),
            _ => {}
        }
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, usize> for State {
    fn event(state: &mut Self, _: &ZwlrScreencopyFrameV1, event: copy::Event, index: &usize, _: &Connection, _: &QueueHandle<Self>) {
        let copy = &mut state.copies[*index];
        match event {
            copy::Event::Buffer {
                format: WEnum::Value(format),
                width,
                height,
                stride,
            } => copy.wanted = Some((format, width, height, stride)),
            copy::Event::Ready { .. } => copy.done = Some(true),
            copy::Event::Failed => copy.done = Some(false),
            _ => {}
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore wl_pointer::WlPointer);
delegate_noop!(State: ignore ZwlrScreencopyManagerV1);
delegate_noop!(State: ignore ExtImageCaptureSourceV1);
delegate_noop!(State: ignore ExtOutputImageCaptureSourceManagerV1);
delegate_noop!(State: ignore ExtImageCopyCaptureManagerV1);

#[cfg(test)]
mod tests {
    use super::*;

    /// Only looks: OUTPUT=DP-3 cargo test --release -- --ignored --nocapture, and move the mouse over different things.
    #[tokio::test]
    #[ignore = "needs a screen and somebody who looks"]
    async fn watch_the_real_cursor() {
        let mut cursors = Cursors::new(&std::env::var("OUTPUT").unwrap(), Arc::new(AtomicU32::new(4))).unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        while let Ok(cursor) = tokio::time::timeout_at(end, cursors.next()).await {
            let Cursor { width, height, hotspot, .. } = cursor.unwrap();
            println!(
                "{width}x{height}, points with {hotspot:?}, Hyprland says {:?} in {:?}",
                cursors.state.hotspot, cursors.state.size
            );
        }
        println!("Hyprland delivers the images itself: {}", cursors.screencopy.is_none());
    }

    #[test]
    fn cuts_the_margins_off() {
        // 4x3 with two pixels in the second row: half transparent red, and white.
        let mut argb = [0; 48];
        argb[20..24].copy_from_slice(&[0, 0, 128, 128]);
        argb[24..28].copy_from_slice(&[255; 4]);
        let cursor = Cursor::new(&argb, 4, (2, 1));
        assert_eq!((cursor.width, cursor.height, cursor.hotspot), (2, 1, (1, 0)));
        assert_eq!(cursor.pixels, [255, 0, 0, 128, 255, 255, 255, 255]);
        assert_eq!(Cursor::new(&argb, 4, (0, 9)).hotspot, (0, 0));
        assert_eq!(Cursor::new(&[0; 48], 4, (2, 1)), Cursor::default());
    }
}
