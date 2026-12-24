//! skylight: stream a Hyprland output to a browser.
mod capture;
mod clipboard;
mod cursor;
mod dashboard;
mod devices;
mod display;
mod encoder;
mod gpu;
mod input;
mod nvenc;
mod pipeline;
mod rate;
mod server;
mod settings;
mod sound;
mod source;
mod speakers;
mod theme;

mod vkenc;

use anyhow::{Context, Result, bail};
use capture::{Capture, now};
use encoder::{Encoder, Settings};
use std::io::Write;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["serve", output] => return server::run(output, "127.0.0.1:48100".parse()?),
        ["serve", output, address] => return server::run(output, address.parse()?),
        ["source", output, fps, step] => {
            let print = |number, at| writeln!(std::io::stdout(), "{number} {}", at / 1000).is_ok();
            return source::run(output, fps.parse()?, step.parse()?, print);
        }
        ["selftest", kind] => return selftest(kind, (2940, 1846)),
        ["selftest", kind, w, h] => return selftest(kind, (w.parse()?, h.parse()?)),
        _ => {}
    }
    if let [mode, out] = args.as_slice()
        && mode == "page"
    {
        return Ok(std::fs::write(out, source::draw_page(2940, 1846 * 2))?); // reference for spike/check.py
    }
    let [mode, output, encoder, quality, frames, fps, mbps, out] = args.as_slice() else {
        bail!(
            "usage: skylight serve OUTPUT|virtual [ADDRESS:PORT]\n       skylight selftest auto|nvenc|vulkan [WIDTH HEIGHT]\n       skylight bench OUTPUT auto|nvenc|vulkan QUALITY FRAMES FPS MBPS OUT_PREFIX"
        );
    };
    if mode != "bench" {
        bail!("unknown command {mode}");
    }
    let (quality, frames, fps): (u32, usize, u32) = (quality.parse()?, frames.parse()?, fps.parse()?);
    let bitrate = mbps.parse::<u64>()? * 1_000_000;

    let gpu = gpu::Gpu::new()?;
    let (sender, commits) = std::sync::mpsc::channel();
    let source = std::thread::spawn({
        let output = output.clone();
        move || source::run(&output, fps, 6, |number, at| sender.send((number, at)).is_ok())
    });
    // The picture must be up before the first capture.
    commits.recv().context("the test picture did not start")?;
    // Hyprland fades new surfaces in, which would show up as damaged frame numbers.
    std::thread::sleep(std::time::Duration::from_secs(1));

    let mut capture = Capture::new(&gpu, output)?;
    let settings = Settings {
        format: capture.format,
        size: capture.size,
        fps,
        bitrate,
        quality,
    };
    let mut encoder = Encoder::new(encoder, &gpu, &capture.images, &settings)?;
    eprintln!("encoder: {}", encoder.name());

    let mut stream = std::io::BufWriter::new(std::fs::File::create(format!("{out}.h264"))?);
    let mut rows = Vec::with_capacity(frames);
    let mut data = Vec::new();
    for i in 0..frames {
        let frame = capture.next(u64::MAX)?.context("no frame")?;
        data.clear();
        // One key frame in the middle, as a client asks for after losing data.
        let idr = i == frames / 2;
        encoder.encode(&gpu, frame.index, idr, &mut data)?;
        rows.push((frame, now(), data.len()));
        stream.write_all(&data)?;
    }
    stream.flush()?;
    let committed: Vec<_> = commits.try_iter().collect();
    drop(commits);
    source.join().expect("the test picture panicked")?;

    let mut csv = std::io::BufWriter::new(std::fs::File::create(format!("{out}.csv"))?);
    writeln!(csv, "presented,ready,fenced,encoded,bytes")?;
    for (f, encoded, bytes) in &rows {
        writeln!(csv, "{},{},{},{encoded},{bytes}", f.presented, f.ready, f.fenced)?;
    }
    let mut csv = std::io::BufWriter::new(std::fs::File::create(format!("{out}.commits.csv"))?);
    writeln!(csv, "number,committed")?;
    for (number, at) in committed {
        writeln!(csv, "{number},{at}")?;
    }
    Ok(())
}

/// A program that ends together with skylight, even after a crash. Dropping it ends it as well.
fn helper(arguments: &[&str]) -> tokio::process::Command {
    let mut command = tokio::process::Command::new("setpriv");
    command
        .args(["--pdeathsig", "TERM"])
        .args(arguments)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    command
}

/// Encode a few blank frames without a compositor, to tell driver problems from capture problems.
fn selftest(kind: &str, size: (u32, u32)) -> Result<()> {
    let gpu = gpu::Gpu::new()?;
    let settings = Settings {
        format: ash::vk::Format::B8G8R8A8_UNORM,
        size,
        fps: 60,
        bitrate: 50_000_000,
        quality: 0,
    };
    let images = [gpu::ScreenImage::any(&gpu, settings.format, size)?];
    let mut encoder = Encoder::new(kind, &gpu, &images, &settings)?;
    let mut data = Vec::new();
    for i in 0..5 {
        encoder.encode(&gpu, 0, i == 3, &mut data)?;
    }
    println!("{}: 5 frames, {} bytes", encoder.name(), data.len());
    Ok(())
}
