//! Captures and encodes on its own thread while somebody watches.
use crate::capture::{Capture, now};
use crate::encoder::{Encoder, Settings};
use crate::gpu::Gpu;
use crate::rate;
use anyhow::Result;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use tokio::sync::mpsc::UnboundedSender;

const FPS: u32 = 60;
const PERIOD: u64 = 1_000_000_000 / FPS as u64;
/// A still picture is sent again this many times, because each repeat sharpens what constant bitrate left blurry.
const REPEATS: u32 = 8;
/// Pause in the picture before those repeats, so they rarely delay a real frame.
const STILL: u64 = 50_000_000;
/// How often to look for commands while the picture does not change.
const POLL: u64 = 20_000_000;
/// The same while a picture waits for a busy viewer.
const BUSY_POLL: u64 = 2_000_000;

pub enum Command {
    /// Send frames here from now on, starting with a key frame. Replaces the previous viewer.
    Watch(Viewer),
    /// The viewer lost data and needs a key frame.
    KeyFrame,
}

pub struct Viewer {
    pub frames: UnboundedSender<Frame>,
    pub limits: Arc<Limits>,
}

/// What the viewer can take, which may change at any time.
pub struct Limits {
    /// Bitrate to encode at.
    pub bitrate: AtomicU64,
    /// Until then the viewer has enough to decode, and pictures sent would only wait there. Usually this ends early.
    pub busy_until: AtomicU64,
}

/// An encoded frame. Times are nanoseconds of CLOCK_MONOTONIC.
pub struct Frame {
    pub key: bool,
    /// Shows the same picture as the frame before.
    pub repeat: bool,
    pub presented: u64,
    pub encoded: u64,
    pub bitrate: u64,
    pub data: Vec<u8>,
}

/// Serve viewers until the command sender is gone. `started` gets the picture size once capturing works.
// ponytail: a changed screen size ends this with an error; rebuild capture and encoder when virtual displays need it.
pub fn run(output: &str, commands: Receiver<Command>, started: impl FnOnce((u32, u32))) -> Result<()> {
    let gpu = Gpu::new()?;
    let mut capture = Capture::new(&gpu, output)?;
    let settings = Settings {
        format: capture.format,
        size: capture.size,
        fps: FPS,
        bitrate: rate::START,
        quality: 0,
    };
    let mut encoder = Encoder::new("auto", &gpu, &capture.images, &settings)?;
    eprintln!("encoder: {}", encoder.name());
    started(capture.size);

    let mut viewer: Option<Viewer> = None;
    let mut bitrate = settings.bitrate;
    let mut key = false;
    let mut paid = 0u64; // time up to which the frame rate is used up
    let mut fresh = false; // whether `last` is still to be sent
    let mut last = None; // image and time of the newest picture
    let mut repeats = 0;
    let mut sent = 0;
    loop {
        // Without a viewer this waits here, and nothing is captured.
        loop {
            let command = if viewer.as_ref().is_some_and(|v| !v.frames.is_closed()) {
                match commands.try_recv() {
                    Ok(command) => command,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return Ok(()),
                }
            } else {
                let Ok(command) = commands.recv() else { return Ok(()) };
                command
            };
            if let Command::Watch(sender) = command {
                viewer = Some(sender);
            }
            key = true;
        }

        // Pictures may come faster than the stream's rate. Take them all, and send the newest once the rate allows.
        // One frame may come early, so that a source at the stream's own rate never waits.
        let allowed = paid.saturating_sub(PERIOD);
        let busy = viewer.as_ref().is_some_and(|v| now() < v.limits.busy_until.load(Ordering::Relaxed));
        let deadline = match (fresh, busy) {
            (true, true) => now() + BUSY_POLL,
            (true, false) => allowed.min(now() + POLL),
            (false, _) => now() + POLL,
        };
        if let Some(frame) = capture.next(deadline)? {
            last = Some((frame.index, frame.presented));
            fresh = true;
        }
        let Some((index, presented)) = last else { continue };
        let time = now();
        let repeat = !fresh;
        if (time < allowed || busy) && !key {
            continue;
        }
        if fresh {
            repeats = 0;
            sent = time;
        } else if !key {
            if time < sent + STILL || repeats == REPEATS {
                continue;
            }
            repeats += 1;
        }
        fresh = false;

        let wanted = viewer.as_ref().map_or(bitrate, |v| v.limits.bitrate.load(Ordering::Relaxed));
        if wanted != bitrate {
            encoder.set_bitrate(wanted)?;
            bitrate = wanted;
        }
        let mut data = Vec::new();
        encoder.encode(&gpu, index, key, &mut data)?;
        let encoded = now();
        // Slightly less than a period. Otherwise a burst would leave a source at exactly the stream's rate waiting the
        // same few milliseconds on every frame from then on. A frame far over its share of the bitrate takes longer:
        // a busy picture has a least size, and below that only fewer frames help.
        let share = data.len() as u64 * 8 * 1_000_000_000 / (bitrate * 11 / 10);
        paid = paid.max(time) + share.clamp(PERIOD * 15 / 16, 1_000_000_000);
        let frame = Frame {
            key,
            repeat,
            presented,
            encoded,
            bitrate,
            data,
        };
        key = false;
        if let Some(v) = &viewer {
            let _ = v.frames.send(frame); // a viewer who left is noticed above
        }
    }
}
