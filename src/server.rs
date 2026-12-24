//! Serves the page over HTTPS and the stream over WebTransport, on the same port number.
//!
//! The apps in `clients` do the same as the browser here. It opens one bidirectional stream for text lines. It first sends the secret it got when it was
//! paired, see `devices`. Then comes `open ID`, with a random
//! name that it makes up, or `return ID` when it connects again by itself. The host only lets it return if nobody else has
//! opened the stream or used the computer since. `limit MBPS` is the most that the picture may take. The fourth line is `screen WIDTH HEIGHT SCALE`,
//! the size of its window in real pixels and how many of them a CSS pixel has on each side. It says the latter again after
//! every change, and a virtual screen follows it. After that the browser may send `ping X`, answered with `pong X MICROSECONDS`, `key` to ask for a
//! key frame after its decoder failed, `decoded SEQUENCE` for every frame it has decoded, so that the host sends no more than it can take, and
//! `stats TEXT` with measurements for the host to print. Mouse and keyboard are `move X Y` from 0 to 65535 across the
//! screen, `button CODE 1|0`, `scroll RIGHT DOWN` in notches of a wheel, `press CODE 1|0` for keys, all with the codes of
//! linux/input-event-codes.h, and `release` for everything held. While something is held, the browser has to say
//! something at least every second, such as `hold`, or the host releases it. The host says `bye REASON` before it ends a stream.
//! Both say `clipboard TEXT` with the text of `clipboard::escape`, the host when something was copied there and the browser
//! before a paste. Without text, something was copied that is not passed on.
//!
//! Each video frame comes on its own unidirectional stream: a 28-byte little-endian header (sequence u32, flags u32 with
//! bit 0 for key frames and bit 1 for repeats of a still picture, time shown and time encoded in microseconds as u64,
//! encoder bitrate in kbps as u32), then Annex B. Sound comes the same way, with bit 2 of the flags set, sequences of its
//! own. Each stream has 10 ms of Opus, after a copy of the packet before it and its length as u16, so that a lost packet need
//! not be waited for. Silence is left out. Bit 3 is for a new look of the cursor: width, height and the position of the pixel
//! that points as u16, then RGBA, then what CSS calls this cursor, if that is known. Without a size there is none, and with
//! only a height it is not known.
use crate::capture::now;
use crate::clipboard;
use crate::cursor::Cursors;
use crate::dashboard;
use crate::devices::{self, Devices, write_private};
use crate::display::{self, Mode, Request};
use crate::input::Input;
use crate::pipeline::{self, Command, Frame, Limits, Viewer};
use crate::rate::Rate;
use crate::settings::Store;
use crate::sound::Sound;
use crate::speakers;
use crate::theme;
use anyhow::{Context, Result, ensure};
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc::Sender};
use std::time::{Duration, SystemTime};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::sync::{mpsc, oneshot, watch};
use wtransport::endpoint::IncomingSession;
use wtransport::quinn;
use wtransport::tls::{Certificate, CertificateChain, PrivateKey};
use wtransport::{Connection, Endpoint, Identity, RecvStream, SendStream, ServerConfig, VarInt};

/// Browsers accept a pinned certificate only when it is valid for 14 days or less.
const STREAM_CERTIFICATE_DAYS: u32 = 13;
const DAY: Duration = Duration::from_secs(86400);
/// Bytes before the picture in each frame.
const HEADER: usize = 28;
/// A browser that says nothing for this long may be gone, so nothing it holds stays held.
const SILENCE: Duration = Duration::from_secs(1);
/// A browser that has not answered for this long is gone.
const GONE: Duration = Duration::from_secs(10);
/// Sound older than this is of no use any more.
const SOUND_AGE: Duration = Duration::from_millis(300);
/// Between two looks of the cursor, as an animated one changes with every refresh of the screen.
const CURSOR_PAUSE: Duration = Duration::from_millis(30);
/// Longest line of a browser that has not shown its secret yet.
const MAX_LINE: u64 = 256;

/// What is known about the way to a browser, and what follows from it for the encoder.
struct Network {
    rate: Mutex<Rate>,
    limits: Arc<Limits>,
}

impl Network {
    fn update<T>(&self, change: impl FnOnce(&mut Rate) -> T) -> T {
        let mut rate = self.rate.lock().unwrap();
        let before = rate.target();
        let result = change(&mut rate);
        if rate.target() < before {
            let [before, after] = [before, rate.target()].map(|bits| bits as f64 / 1e6);
            eprintln!(
                "network too slow: pictures wait {} ms, {before:.1} to {after:.1} Mbps",
                rate.queue() / 1_000_000
            );
        }
        self.limits.bitrate.store(rate.target(), Ordering::Relaxed);
        self.limits.busy_until.store(rate.busy_until(), Ordering::Relaxed);
        result
    }
}

pub struct Host {
    /// Of this computer.
    pub name: String,
    pub devices: Devices,
    pub settings: Store,
    /// Of the stream's certificate.
    pub fingerprint: Mutex<[u8; 32]>,
    output: String,
    commands: Sender<Command>,
    viewers: watch::Sender<usize>,
    /// The id of each viewer's device. The last one has the stream.
    watching: Mutex<Vec<String>>,
    /// The name of the browser that opened the stream last.
    latest: Mutex<String>,
    /// Takes sizes for the virtual screen, if this is one.
    screen: Option<mpsc::UnboundedSender<Request>>,
    /// Of the virtual screen, in quarters.
    scale: Arc<AtomicU32>,
}

impl Host {
    /// The id of the device that shows the stream.
    pub fn watching(&self) -> Option<String> {
        self.watching.lock().unwrap().last().cloned()
    }

    pub fn is_virtual(&self) -> bool {
        self.screen.is_some()
    }

    /// Whether to let a browser in that is paired. The error is for its viewer.
    async fn admit(&self, visit: &str) -> Result<()> {
        if let Some(id) = visit.strip_prefix("open ") {
            *self.latest.lock().unwrap() = id.to_owned();
            return Ok(());
        }
        let id = visit.strip_prefix("return ").context("sent no visit")?;
        {
            // It is empty after a new start of skylight.
            let mut latest = self.latest.lock().unwrap();
            ensure!(latest.is_empty() || *latest == id, "it was opened on another device");
            *latest = id.to_owned();
        }
        // Such as a laptop that wakes up later.
        ensure!(self.screen.is_none() || !display::is_used().await?, "somebody is using the computer now");
        Ok(())
    }

    /// Fit a virtual screen to the viewer's window.
    async fn fit(&self, mode: Mode) -> Result<()> {
        let Some(screen) = &self.screen else { return Ok(()) };
        self.scale.store(mode.quarters, Ordering::Relaxed);
        let (done, result) = oneshot::channel();
        screen.send(Request { mode, done })?;
        result.await.context("the virtual screen was closed")?
    }
}

/// Counts a viewer for as long as it exists.
struct Counted<'a>(&'a Host, String);

impl<'a> Counted<'a> {
    fn new(host: &'a Host, device: String) -> Self {
        host.watching.lock().unwrap().push(device.clone());
        host.viewers.send_modify(|count| *count += 1);
        Self(host, device)
    }
}

impl Drop for Counted<'_> {
    fn drop(&mut self) {
        let mut watching = self.0.watching.lock().unwrap();
        if let Some(at) = watching.iter().position(|id| *id == self.1) {
            watching.remove(at);
        }
        drop(watching);
        self.0.viewers.send_modify(|count| *count -= 1);
    }
}

pub fn run(output: &str, address: SocketAddr) -> Result<()> {
    let is_virtual = output == "virtual";
    let output = if is_virtual { display::NAME } else { output }.to_owned();
    if !is_virtual {
        pipeline::check(&output)?;
    }
    let folder = devices::folder()?;
    let identity = stream_identity()?;
    let (commands, receiver) = std::sync::mpsc::channel();
    let (screen, requests) = mpsc::unbounded_channel();
    let host = Arc::new(Host {
        name: std::fs::read_to_string("/proc/sys/kernel/hostname")?.trim().to_owned(),
        devices: Devices::load(&folder)?,
        settings: Store::load(&folder)?,
        fingerprint: Mutex::new(fingerprint(&identity)),
        output: output.clone(),
        commands,
        viewers: watch::Sender::new(0),
        watching: Mutex::default(),
        latest: Mutex::default(),
        screen: is_virtual.then_some(screen),
        scale: Arc::new(AtomicU32::new(4)),
    });
    std::thread::spawn(move || pipeline::run(&output, receiver));
    tokio::runtime::Runtime::new()?.block_on(async {
        if is_virtual {
            let host = host.clone();
            tokio::spawn(async move { display::run(host.viewers.subscribe(), requests, &host.settings).await });
        }
        serve(host, address, identity, page_identity(&folder)?).await
    })
}

async fn serve(host: Arc<Host>, address: SocketAddr, identity: Identity, page_identity: Identity) -> Result<()> {
    let endpoint = Arc::new(Endpoint::server(stream_config(address, identity)).context("stream port")?);

    // Replace the stream's certificate well before it runs out. Open connections are not affected.
    let (renewed, renewing) = (host.clone(), endpoint.clone());
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(DAY * (STREAM_CERTIFICATE_DAYS / 2)).await;
            let result = stream_identity().and_then(|identity| {
                let hash = fingerprint(&identity);
                renewing.reload_config(stream_config(address, identity), false)?;
                *renewed.fingerprint.lock().unwrap() = hash;
                Ok(())
            });
            if let Err(error) = result {
                eprintln!("could not renew the stream certificate: {error:#}");
            }
        }
    });

    tokio::spawn(speakers::silence_while_watched(host.viewers.subscribe(), host.settings.follow()));

    let tls = axum_server::tls_rustls::RustlsConfig::from_der(
        page_identity.certificate_chain().as_slice().iter().map(|c| c.der().to_vec()).collect(),
        page_identity.private_key().secret_der().to_vec(),
    )
    .await?;
    let listener = std::net::TcpListener::bind(address).context("page port")?;
    listener.set_nonblocking(true)?;
    let mut addresses = vec![address.to_string()];
    if address.ip().is_unspecified() {
        let answer = crate::helper(&["ip", "-4", "-br", "address"]).output().await;
        let own = answer.map(|a| connected(&String::from_utf8_lossy(&a.stdout))).unwrap_or_default();
        if !own.is_empty() {
            addresses = own.into_iter().map(|ip| SocketAddr::new(ip, address.port()).to_string()).collect();
        }
        // The name stays the same when the address changes. Avahi tells it to the network.
        if Path::new("/run/avahi-daemon/socket").exists() {
            addresses.insert(0, format!("{}.local:{}", host.name.to_lowercase(), address.port()));
        }
    }
    for (i, address) in addresses.iter().enumerate() {
        println!("{} https://{address}/", if i == 0 { "open" } else { "  or" });
    }
    // Skylight's own apps look for this. Without Avahi, the address has to be entered there.
    let mut announcement = crate::helper(&["avahi-publish", "-s", &host.name, "_skylight._tcp", &address.port().to_string()]);
    let _announced = (!address.ip().is_loopback()).then(|| announcement.stdout(Stdio::null()).stderr(Stdio::null()).spawn());
    let page =
        axum_server::from_tcp_rustls(listener, tls)?.serve(dashboard::routes(host.clone()).into_make_service_with_connect_info::<SocketAddr>());

    let accept = async {
        loop {
            let session = endpoint.accept().await;
            let host = host.clone();
            tokio::spawn(async move {
                let from = session.remote_address();
                if let Err(error) = watch_screen(host, session).await {
                    eprintln!("{from}: {error:#}");
                }
            });
        }
    };
    tokio::select! {
        result = page => Ok(result?),
        () = accept => unreachable!(),
    }
}

/// This computer's addresses in the answer of `ip -br address`, without unused networks. Private networks
/// such as Tailscale's have no state. 198.18.0.0/15 is only used inside of a computer.
fn connected(answer: &str) -> Vec<IpAddr> {
    let address = |line: &str| {
        let mut words = line.split_whitespace();
        let state = words.nth(1)?;
        let address: IpAddr = words.next()?.split('/').next()?.parse().ok()?;
        let is_internal = address.is_loopback() || matches!(address, IpAddr::V4(a) if a.octets()[0] == 198 && a.octets()[1] & 254 == 18);
        (state == "UP" || state == "UNKNOWN" && !is_internal).then_some(address)
    };
    answer.lines().filter_map(address).collect()
}

/// Handle one browser from its first packet until it leaves.
async fn watch_screen(host: Arc<Host>, session: IncomingSession) -> Result<()> {
    let hello = async {
        let request = session.await?;
        if request.path() != "/stream" {
            request.not_found().await;
            anyhow::bail!("asked for an unknown path");
        }
        let connection = request.accept().await?;
        let (reply, lines) = connection.accept_bi().await?;
        let mut lines = BufReader::new(lines);
        let secret = read_line(&mut lines, MAX_LINE).await?;
        let visit = read_line(&mut lines, MAX_LINE).await?;
        let limit = read_line(&mut lines, MAX_LINE).await?;
        let window = read_line(&mut lines, MAX_LINE).await?;
        Ok((connection, reply, lines, secret, visit, limit, window))
    };
    let (connection, mut reply, mut lines, secret, visit, limit, window) =
        tokio::time::timeout(Duration::from_secs(10), hello).await.context("said nothing")??;
    let Some(device) = host.devices.find(&secret) else {
        say_goodbye(&connection, &mut reply, "this device is not paired").await;
        anyhow::bail!("is not paired");
    };
    let limit: u32 = limit.strip_prefix("limit ").context("did not tell its limit")?.parse()?;
    let window = window_size(window.strip_prefix("screen ").context("did not tell its size")?)?;
    if let Err(error) = host.admit(&visit).await {
        say_goodbye(&connection, &mut reply, &format!("{error:#}")).await;
        return Err(error.context("was not let in"));
    }
    let _counted = Counted::new(&host, device.id.clone());
    let prepare = async {
        host.fit(window).await?;
        Input::new(&host.output)
    };
    let mut input = match prepare.await {
        Ok(input) => input,
        Err(error) => {
            say_goodbye(&connection, &mut reply, &format!("{error:#}")).await;
            return Err(error);
        }
    };
    eprintln!("{}: {} is watching", connection.remote_address(), device.name);
    if let Err(error) = host.devices.touch(&device.id) {
        eprintln!("{error:#}");
    }

    let (sender, frames) = mpsc::unbounded_channel();
    let rate = Rate::new(limit as u64 * 1_000_000);
    let limits = Arc::new(Limits {
        bitrate: AtomicU64::new(rate.target()),
        busy_until: AtomicU64::new(0),
    });
    let network = Arc::new(Network {
        rate: Mutex::new(rate),
        limits: limits.clone(),
    });
    host.commands.send(Command::Watch(Viewer { frames: sender, limits }))?;
    let (copy, mut copied) = mpsc::unbounded_channel();
    // Whichever ends first ends the other.
    let result = tokio::select! {
        result = answer(&host, &network, &mut input, &mut lines, &mut reply, &mut copied) => result,
        result = send_frames(&host, &connection, frames, &network) => result,
        result = send_sound(&connection) => result,
        never = without("clipboard", clipboard::follow(&copy)) => never,
        never = without("cursor shapes", send_cursors(&host, &connection)) => never,
        () = host.devices.removed(&device.id) => Ok(Ended::Removed),
        _ = connection.closed() => Ok(Ended::Left),
    };
    if let Ok(Ended::TakenOver) = result {
        say_goodbye(&connection, &mut reply, "it was opened on another device").await;
    } else if let Ok(Ended::Removed) = result {
        say_goodbye(&connection, &mut reply, "this device is not paired any more").await;
    } else if let Err(error) = &result {
        say_goodbye(&connection, &mut reply, &format!("{error:#}")).await;
    }
    connection.close(VarInt::from_u32(0), b"");
    eprintln!("{}: left", connection.remote_address());
    result.map(|_| ())
}

enum Ended {
    Left,
    TakenOver,
    /// The device was removed from the list.
    Removed,
}

/// Tell the browser why its stream ends. The reason in a QUIC close does not reach scripts.
async fn say_goodbye(connection: &Connection, reply: &mut SendStream, reason: &str) {
    let say = async {
        reply.write_all(format!("bye {}\n", reason.replace('\n', " ")).as_bytes()).await?;
        reply.finish().await // returns once the browser has it
    };
    let _ = tokio::time::timeout(Duration::from_secs(1), say).await;
    connection.close(VarInt::from_u32(0), b"");
}

async fn answer(
    host: &Arc<Host>,
    network: &Network,
    input: &mut Input,
    lines: &mut BufReader<RecvStream>,
    reply: &mut SendStream,
    copied: &mut mpsc::UnboundedReceiver<Option<String>>,
) -> Result<Ended> {
    let mut pasted = None;
    loop {
        let line = {
            let mut line = std::pin::pin!(read_line(lines, 2 * clipboard::LONGEST + MAX_LINE));
            loop {
                tokio::select! {
                    line = &mut line => break line?,
                    Some(text) = copied.recv() => {
                        if text.is_none() || text != pasted {
                            let text = text.map(|t| format!(" {}", clipboard::escape(&t))).unwrap_or_default();
                            reply.write_all(format!("clipboard{text}\n").as_bytes()).await?;
                        }
                    }
                    _ = tokio::time::sleep(SILENCE) => input.release_all()?,
                }
            }
        };
        match line.split_once(' ') {
            Some(("move", at)) => {
                let (x, y) = pair(at)?;
                input.move_to(x, y)?;
            }
            Some(("button", change)) => {
                let (button, down) = pair::<u32>(change)?;
                input.button(button, down != 0)?;
            }
            Some(("press", change)) => {
                let (key, down) = pair::<u32>(change)?;
                input.key(key, down != 0)?;
            }
            Some(("scroll", distance)) => {
                let (right, down) = pair(distance)?;
                input.scroll(right, down)?;
            }
            Some(("clipboard", text)) => {
                let text = clipboard::unescape(text);
                if let Err(error) = clipboard::copy(&text).await {
                    eprintln!("cannot paste: {error:#}");
                }
                pasted = Some(text); // it comes back as something copied here
            }
            Some(("screen", size)) => {
                let (host, size) = (host.clone(), window_size(size)?);
                tokio::spawn(async move {
                    if let Err(error) = host.fit(size).await {
                        eprintln!("cannot change the size: {error:#}");
                    }
                });
            }
            None if line == "hold" => {}
            None if line == "release" => input.release_all()?,
            Some(("ping", echo)) => reply.write_all(format!("pong {echo} {}\n", now() / 1000).as_bytes()).await?,
            Some(("decoded", sequence)) => {
                let sequence = sequence.parse().context("sent a wrong sequence")?;
                network.update(|rate| rate.decoded(now(), sequence));
            }
            Some(("stats", text)) => {
                let text: String = text.chars().filter(|c| !c.is_control()).collect(); // it goes to a terminal
                eprintln!("viewer: {text}, holds back {}", network.update(|rate| rate.held()));
            }
            None if line == "key" => {
                network.update(Rate::decoder_restarted);
                host.commands.send(Command::KeyFrame)?;
            }
            None if line.is_empty() => return Ok(Ended::Left), // the browser closed the stream
            _ => anyhow::bail!("sent an unknown message"),
        }
    }
}

/// Say so when a part that can be done without fails, and then never end.
async fn without(what: &str, part: impl Future<Output = Result<()>>) -> Result<Ended> {
    if let Err(error) = part.await {
        eprintln!("no {what}: {error:#}");
    }
    std::future::pending().await
}

async fn send_cursors(host: &Host, connection: &Connection) -> Result<()> {
    theme::learn().await;
    let mut cursors = Cursors::new(&host.output, host.scale.clone())?;
    for sequence in 0u32.. {
        let cursor = cursors.next().await?;
        let mut stream = connection.open_uni().await?.await?;
        stream.set_priority(i32::MAX);
        let mut content = vec![0; HEADER];
        content[..4].copy_from_slice(&sequence.to_le_bytes());
        content[4..8].copy_from_slice(&8u32.to_le_bytes());
        for number in [cursor.width, cursor.height, cursor.hotspot.0, cursor.hotspot.1] {
            content.extend(number.to_le_bytes());
        }
        content.extend(cursor.pixels);
        content.extend(cursor.name.as_bytes());
        stream.write_all(&content).await?;
        tokio::spawn(async move { stream.finish().await });
        tokio::time::sleep(CURSOR_PAUSE).await;
    }
    Ok(())
}

/// Ends only when the connection does. A computer without sound can still be watched.
async fn send_sound(connection: &Connection) -> Result<Ended> {
    let mut sequence = 0u32;
    let mut told = false;
    let mut before = Vec::new();
    loop {
        let result = async {
            let mut sound = Sound::new()?;
            loop {
                let packet = sound.next().await?;
                told = false;
                // The connection is watched elsewhere, so a stream that cannot be opened is not reported here.
                let Ok(opening) = connection.open_uni().await else { continue };
                let Ok(mut stream) = opening.await else { continue };
                stream.set_priority(i32::MAX); // before any picture
                let mut header = [0; HEADER];
                header[..4].copy_from_slice(&sequence.to_le_bytes());
                header[4..8].copy_from_slice(&4u32.to_le_bytes());
                header[8..16].copy_from_slice(&(packet.played / 1000).to_le_bytes());
                header[16..24].copy_from_slice(&(now() / 1000).to_le_bytes());
                sequence = sequence.wrapping_add(1);
                let content = [&header, &(before.len() as u16).to_le_bytes()[..], &before, &packet.data].concat();
                before = packet.data;
                tokio::spawn(async move {
                    let send = async {
                        stream.write_all(&content).await?;
                        stream.finish().await
                    };
                    if tokio::time::timeout(SOUND_AGE, send).await.is_err() {
                        let _ = stream.reset(VarInt::from_u32(0));
                    }
                });
            }
        };
        let result: Result<()> = result.await;
        if let Err(error) = result
            && !told
        {
            eprintln!("no sound: {error:#}");
            told = true;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

async fn send_frames(
    host: &Host,
    connection: &Connection,
    mut frames: mpsc::UnboundedReceiver<Result<Frame>>,
    network: &Arc<Network>,
) -> Result<Ended> {
    let (abandon, _) = watch::channel(());
    let mut stuck = false;
    let mut sequence = 0u32;
    // Ends when another browser takes over.
    while let Some(frame) = frames.recv().await {
        let frame = frame?;
        // Each frame needs those before it, so one can only be skipped along with all up to the next key frame.
        if stuck && !frame.key {
            continue;
        }
        stuck = false;
        let hopeless = network.update(|rate| {
            let hopeless = rate.hopeless(now());
            if hopeless {
                rate.abandoned(now());
            }
            hopeless
        });
        if hopeless {
            abandon.send_replace(());
            host.commands.send(Command::KeyFrame)?;
            stuck = true;
            continue;
        }
        let mut stream = connection.open_uni().await?.await?;
        stream.set_priority(-(sequence as i32)); // older frames first
        let mut header = [0; HEADER];
        header[..4].copy_from_slice(&sequence.to_le_bytes());
        header[4..8].copy_from_slice(&(frame.key as u32 | (frame.repeat as u32) << 1).to_le_bytes());
        header[8..16].copy_from_slice(&(frame.presented / 1000).to_le_bytes());
        header[16..24].copy_from_slice(&(frame.encoded / 1000).to_le_bytes());
        header[24..].copy_from_slice(&((frame.bitrate / 1000) as u32).to_le_bytes());
        network.update(|rate| rate.sent(now(), sequence, frame.data.len(), connection.rtt().as_nanos() as u64));

        let (network, commands, mut abandoned) = (network.clone(), host.commands.clone(), abandon.subscribe());
        tokio::spawn(async move {
            let send = async {
                stream.write_all(&header).await?;
                stream.write_all(&frame.data).await?;
                stream.finish().await // returns once the browser has it all
            };
            let sent = tokio::select! {
                result = send => result.is_ok(),
                _ = abandoned.changed() => {
                    let _ = stream.reset(VarInt::from_u32(0));
                    return;
                }
            };
            network.update(|rate| rate.arrived(now(), sequence));
            if !sent {
                network.update(Rate::decoder_restarted);
                let _ = commands.send(Command::KeyFrame); // the viewer refused it, and cannot decode the next ones without it
            }
        });
        sequence = sequence.wrapping_add(1);
    }
    Ok(Ended::TakenOver)
}

/// Width, height and scale.
fn window_size(text: &str) -> Result<Mode> {
    let (width, rest) = text.split_once(' ').context("sent no window size")?;
    let (height, scale) = pair(rest)?;
    Mode::fitting(width.parse()?, height, scale)
}

/// Two numbers with a space between them.
fn pair<T: std::str::FromStr>(text: &str) -> Result<(T, T)> {
    let numbers = text.split_once(' ').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)));
    numbers.context("sent something that is not two numbers")
}

/// Read one line without its end. Empty when the stream has ended.
async fn read_line(lines: &mut BufReader<RecvStream>, longest: u64) -> Result<String> {
    let mut line = String::new();
    if lines.take(longest).read_line(&mut line).await.is_err() {
        return Ok(String::new()); // the browser left without closing the stream
    }
    ensure!(line.is_empty() || line.ends_with('\n'), "sent an overlong or unfinished line");
    Ok(line.trim_end_matches('\n').to_owned())
}

fn stream_config(address: SocketAddr, identity: Identity) -> ServerConfig {
    let mut transport = quinn::TransportConfig::default();
    // The default, Cubic, slows down for every lost packet: with 80 ms round trips and 0.5% loss that left 2 fps.
    transport.congestion_controller_factory(Arc::new(quinn::congestion::BbrConfig::default()));
    ServerConfig::builder()
        .with_bind_address(address)
        .with_custom_transport(identity, transport)
        .keep_alive_interval(Some(Duration::from_secs(3)))
        .max_idle_timeout(Some(GONE))
        .expect("a short time")
        .build()
}

/// Certificate for the stream. The page tells the browser its fingerprint, so nobody has to confirm it.
fn stream_identity() -> Result<Identity> {
    self_signed(STREAM_CERTIFICATE_DAYS)
}

fn self_signed(days: u32) -> Result<Identity> {
    // An hour back, for clients whose clocks are behind.
    let start = SystemTime::now() - Duration::from_secs(3600);
    Ok(Identity::self_signed_builder()
        .subject_alt_names(["localhost", "127.0.0.1", "::1"])
        .not_before(start.into())
        .validity_days(days)
        .build()?)
}

fn fingerprint(identity: &Identity) -> [u8; 32] {
    *identity.certificate_chain().as_slice()[0].hash().as_ref()
}

/// Certificate for the page, kept on disk so that a browser has to be told only once to trust it.
fn page_identity(folder: &Path) -> Result<Identity> {
    let path = folder.join("page-certificate.der");
    let key_path = folder.join("page-key.der");
    if let (Ok(certificate), Ok(key)) = (std::fs::read(&path), std::fs::read(&key_path)) {
        let certificate = Certificate::from_der(certificate)
            .ok()
            .context("page-certificate.der is damaged; delete it")?;
        return Ok(Identity::new(CertificateChain::single(certificate), PrivateKey::from_der_pkcs8(key)));
    }
    // Safari refuses certificates that are valid for longer than 825 days.
    // ponytail: not renewed; delete the files when it runs out.
    let identity = self_signed(800)?;
    write_private(&path, identity.certificate_chain().as_slice()[0].der())?;
    write_private(&key_path, identity.private_key().secret_der())?;
    Ok(identity)
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_its_addresses() {
        let answer = "lo UNKNOWN 127.0.0.1/8\neno1 UP 192.168.1.10/24 metric 100\nwlan0 UP 10.0.0.7/24 \n\
                      docker0 DOWN 172.17.0.1/16\ntun0 UNKNOWN 198.18.0.1/24\neth1 UP\ntailscale0 UNKNOWN 100.64.0.9/32\n";
        let addresses: Vec<_> = super::connected(answer).iter().map(|a| a.to_string()).collect();
        assert_eq!(addresses, ["192.168.1.10", "10.0.0.7", "100.64.0.9"]);
    }

    #[test]
    fn takes_only_two_numbers() {
        assert_eq!(super::pair::<u32>("30 1").unwrap(), (30, 1));
        assert_eq!(super::pair::<f64>("0 -0.3").unwrap(), (0.0, -0.3));
        for wrong in ["", "30", "30 1 2", "-1 1", "a b", "4294967296 1", "1  1"] {
            assert!(super::pair::<u32>(wrong).is_err(), "{wrong}");
        }
    }
}
