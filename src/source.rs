//! Test picture: a page that scrolls every frame, with the frame's number drawn at the top and at the bottom.
//! A decoded frame whose two numbers differ is torn; one whose number repeats or runs backwards is stale.
use crate::capture::now;
use anyhow::{Context, Result};
use rustix::fs::MemfdFlags;
use std::fs::File;
use std::io::Write;
use std::os::fd::AsFd;
use std::time::Duration;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_output, wl_region, wl_registry, wl_shm, wl_shm_pool, wl_subcompositor, wl_subsurface, wl_surface,
};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

pub const BITS: u32 = 24;
pub const CELL: u32 = 24;
const SLOTS: u32 = 4;

#[derive(Default)]
struct State {
    names: Vec<(wl_output::WlOutput, String)>,
    size: Option<(u32, u32)>,
}

/// Draw frames at `fps` on an output until `committed`, called with each frame's number and time, returns false.
/// The page scrolls by `step` rows per frame; a large, odd step makes a picture that needs all the bitrate it can get.
pub fn run(output: &str, fps: u32, step: u32, committed: impl Fn(u32, u64) -> bool) -> Result<()> {
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
    let qh = queue.handle();
    let compositor: wl_compositor::WlCompositor = globals.bind(&qh, 4..=4, ())?;
    let subcompositor: wl_subcompositor::WlSubcompositor = globals.bind(&qh, 1..=1, ())?;
    let shm: wl_shm::WlShm = globals.bind(&qh, 1..=1, ())?;
    let viewporter: WpViewporter = globals.bind(&qh, 1..=1, ())?;
    let shell: ZwlrLayerShellV1 = globals.bind(&qh, 1..=4, ())?;
    let mut state = State::default();
    for global in globals.contents().clone_list() {
        if global.interface == wl_output::WlOutput::interface().name {
            globals.registry().bind::<wl_output::WlOutput, _, _>(global.name, 4, &qh, ());
        }
    }
    queue.roundtrip(&mut state)?;
    let target = state
        .names
        .iter()
        .find(|(_, n)| n == output)
        .map(|(o, _)| o.clone())
        .context("no such output for the test picture")?;

    let page = compositor.create_surface(&qh, ());
    let layer = shell.get_layer_surface(&page, Some(&target), Layer::Overlay, "skylight-spike".into(), &qh, ());
    layer.set_anchor(Anchor::all());
    layer.set_exclusive_zone(-1);
    layer.set_keyboard_interactivity(KeyboardInteractivity::None);
    // Never take the user's pointer.
    let nowhere = compositor.create_region(&qh, ());
    page.set_input_region(Some(&nowhere));
    page.commit();
    while state.size.is_none() {
        queue.blocking_dispatch(&mut state)?;
    }
    let (w, h) = state.size.unwrap();

    // One tall page. Scrolling moves the viewport, so no pixels are uploaded per frame.
    let tall = h * 2;
    let page_buffer = buffer(&shm, &qh, w, tall, &draw_page(w, tall))?;
    page.attach(Some(&page_buffer), 0, 0);
    page.damage_buffer(0, 0, i32::MAX, i32::MAX);
    let viewport = viewporter.get_viewport(&page, &qh, ());
    viewport.set_destination(w as i32, h as i32);

    let code_size = (BITS * CELL * CELL * 4) as usize;
    let file = memfd(&vec![0; code_size * SLOTS as usize])?;
    let pool = shm.create_pool(file.as_fd(), code_size as i32 * SLOTS as i32, &qh, ());
    let codes: Vec<_> = (0..SLOTS)
        .map(|i| {
            pool.create_buffer(
                i as i32 * code_size as i32,
                (BITS * CELL) as i32,
                CELL as i32,
                (BITS * CELL * 4) as i32,
                wl_shm::Format::Xrgb8888,
                &qh,
                (),
            )
        })
        .collect();
    let labels: Vec<_> = [0, h - CELL]
        .iter()
        .map(|&y| {
            let surface = compositor.create_surface(&qh, ());
            surface.set_input_region(Some(&nowhere));
            let sub = subcompositor.get_subsurface(&surface, &page, &qh, ());
            sub.set_position(0, y as i32);
            (surface, sub)
        })
        .collect();

    let period = 1_000_000_000 / fps as u64;
    let start = now();
    for number in 0u32.. {
        let due = start + number as u64 * period;
        std::thread::sleep(Duration::from_nanos(due.saturating_sub(now())));
        let slot = number % SLOTS;
        let pixels: Vec<u8> = (0..CELL)
            .flat_map(|_| (0..BITS * CELL).flat_map(|x| [if number >> (x / CELL) & 1 == 1 { 0xff } else { 0 }; 4]))
            .collect();
        std::os::unix::fs::FileExt::write_all_at(&file, &pixels, slot as u64 * code_size as u64)?;
        for (surface, _) in &labels {
            surface.attach(Some(&codes[slot as usize]), 0, 0);
            surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
            surface.commit();
        }
        viewport.set_source(0.0, (number.wrapping_mul(step) % h) as f64, w as f64, h as f64);
        page.commit();
        let at = now();
        connection.flush()?;
        if !committed(number, at) {
            break;
        }
        queue.dispatch_pending(&mut state)?;
        if let Some(guard) = connection.prepare_read() {
            // Take in what has arrived, such as buffer releases, without waiting.
            let _ = guard.read();
        }
    }
    Ok(())
}

/// Rows of dark "words" on a light page beside a colorful gradient: sharp edges and smooth areas.
pub fn draw_page(w: u32, h: u32) -> Vec<u8> {
    let mut seed = 1u32;
    let mut random = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let glyphs: Vec<u32> = (0..4096).map(|_| random()).collect();
    let mut pixels = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let rgb = if x < w * 2 / 3 {
                let (column, row) = (x / 9, y / 20);
                let glyph = glyphs[((column * 31 + row * 977) % 4096) as usize];
                let bit = (x % 9 / 2) + (y % 20 / 2) * 4;
                let ink = !glyph.is_multiple_of(6) && x % 9 < 8 && y % 20 < 14 && glyph >> (bit % 32) & 1 == 1;
                if ink { [30, 30, 40] } else { [245, 245, 240] }
            } else {
                [(x * 255 / w) as u8, (y * 255 / h) as u8, ((x + y) / 8 % 256) as u8]
            };
            pixels.extend([rgb[2], rgb[1], rgb[0], 0xff]);
        }
    }
    pixels
}

fn memfd(contents: &[u8]) -> Result<File> {
    let mut file = File::from(rustix::fs::memfd_create("skylight", MemfdFlags::CLOEXEC)?);
    file.write_all(contents)?;
    Ok(file)
}

fn buffer(shm: &wl_shm::WlShm, qh: &QueueHandle<State>, w: u32, h: u32, pixels: &[u8]) -> Result<wl_buffer::WlBuffer> {
    let pool = shm.create_pool(memfd(pixels)?.as_fd(), pixels.len() as i32, qh, ());
    Ok(pool.create_buffer(0, w as i32, h as i32, w as i32 * 4, wl_shm::Format::Xrgb8888, qh, ()))
}

impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(state: &mut Self, output: &wl_output::WlOutput, event: wl_output::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_output::Event::Name { name } = event {
            state.names.push((output.clone(), name));
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, ()> for State {
    fn event(state: &mut Self, surface: &ZwlrLayerSurfaceV1, event: zwlr_layer_surface_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let zwlr_layer_surface_v1::Event::Configure { serial, width, height } = event {
            surface.ack_configure(serial);
            state.size = Some((width, height));
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_subcompositor::WlSubcompositor);
delegate_noop!(State: ignore wl_subsurface::WlSubsurface);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore wl_region::WlRegion);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore WpViewporter);
delegate_noop!(State: ignore WpViewport);
delegate_noop!(State: ignore ZwlrLayerShellV1);
