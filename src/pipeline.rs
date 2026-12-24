//! Captures and encodes on its own thread while somebody watches.
use crate::capture::{Capture, now};
use crate::encoder::{Encoder, Settings};
use crate::gpu::Gpu;
use crate::rate;
use anyhow::{Context, Result, ensure};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;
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
/// How long a screen may be gone before the viewer is told so. It is while it changes its size.
const PATIENCE: u64 = 5_000_000_000;
/// How long the first picture may take. The compositor owes it at once, even if nothing moves on the screen.
const FIRST: u64 = 1_000_000_000;

pub enum Command {
    /// Send frames here from now on, starting with a key frame. Replaces the previous viewer.
    Watch(Viewer),
    /// The viewer lost data and needs a key frame.
    KeyFrame,
}

pub struct Viewer {
    /// Ends with the error if the screen cannot be captured any more.
    pub frames: UnboundedSender<Result<Frame>>,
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

/// Serve viewers until the command sender is gone.
pub fn run(output: &str, commands: Receiver<Command>) {
    let mut viewer: Option<Viewer> = None;
    let mut worked = now();
    loop {
        while viewer.as_ref().is_none_or(|v| v.frames.is_closed()) {
            match commands.recv() {
                Ok(Command::Watch(new)) => viewer = Some(new),
                Ok(Command::KeyFrame) => {}
                Err(_) => return,
            }
            worked = now();
        }
        // All of this is made anew when the screen changes, and gone while nobody watches.
        if let Err(error) = stream(output, &commands, &mut viewer, &mut worked) {
            if now() < worked + PATIENCE {
                std::thread::sleep(Duration::from_millis(50));
            } else if let Some(viewer) = viewer.take() {
                let _ = viewer.frames.send(Err(error.context("the screen cannot be captured")));
            }
        }
    }
}

/// Find out early whether capturing and encoding work.
pub fn check(output: &str) -> Result<()> {
    let gpu = Gpu::new()?;
    let (capture, _) = open(&gpu, output, rate::START)?;
    let (width, height) = capture.size;
    eprintln!("{output}: {width}x{height}");
    Ok(())
}

fn open(gpu: &Gpu, output: &str, bitrate: u64) -> Result<(Capture, Encoder)> {
    let capture = Capture::new(gpu, output)?;
    let settings = Settings {
        format: capture.format,
        size: capture.size,
        fps: FPS,
        bitrate,
        quality: 0,
    };
    let encoder = Encoder::new("auto", gpu, &capture.images, &settings).context("encoder")?;
    Ok((capture, encoder))
}

/// Returns when the viewer has left. `worked` is when the last picture was captured.
fn stream(output: &str, commands: &Receiver<Command>, viewer: &mut Option<Viewer>, worked: &mut u64) -> Result<()> {
    let mut bitrate = viewer.as_ref().map_or(rate::START, |v| v.limits.bitrate.load(Ordering::Relaxed));
    let gpu = Gpu::new()?;
    let (mut capture, mut encoder) = open(&gpu, output, bitrate)?;
    let mut key = true;
    let mut paid = 0u64; // time up to which the frame rate is used up
    let mut fresh = false; // whether `last` is still to be sent
    let mut last = None; // image and time of the newest picture
    let opened = now();
    let mut repeats = 0;
    let mut sent = 0;
    loop {
        loop {
            match commands.try_recv() {
                Ok(Command::Watch(new)) => *viewer = Some(new),
                Ok(Command::KeyFrame) => {}
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ok(()),
            }
            key = true;
        }
        if viewer.as_ref().is_none_or(|v| v.frames.is_closed()) {
            return Ok(());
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
            *worked = now();
        }
        let Some((index, presented)) = last else {
            ensure!(now() < opened + FIRST, "the compositor delivers no picture");
            continue;
        };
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
        if let Some(v) = viewer {
            let _ = v.frames.send(Ok(frame)); // a viewer who left is noticed above
        }
    }
}
