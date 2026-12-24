//! Keeps the computer's own speakers silent while somebody watches. A viewer still hears everything, see sound.rs.
use crate::settings::Settings;
use anyhow::{Context, Result, bail};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::watch;

/// The speakers stay off at least this long after the last viewer, so that a lost connection does not make a sudden noise.
const LINGER: Duration = Duration::from_secs(30);

/// Mutes the default output until its input is closed. That also happens when skylight crashes, so the speakers never stay
/// off because of that. Does nothing if the output is muted already.
const MUTE: &str = r#"
trap '' INT TERM HUP
id=$(wpctl inspect @DEFAULT_AUDIO_SINK@ | sed -n '1s/^id \([0-9]*\),.*/\1/p')
case $(wpctl get-volume "$id") in *MUTED*) exit ;; esac
wpctl set-mute "$id" 1
cat >/dev/null
wpctl set-mute "$id" 0
"#;

/// Never ends. `viewers` is how many there are.
pub async fn silence_while_watched(mut viewers: watch::Receiver<usize>, settings: watch::Receiver<Settings>) {
    let mut wanted = settings.clone();
    while viewers.wait_for(|count| *count > 0).await.is_ok() {
        let _ = wanted.wait_for(|s| s.silence).await;
        if *viewers.borrow() == 0 {
            continue;
        }
        let mut muted = Vec::new();
        // Not before the computer is locked.
        let time = || settings.borrow().wait().max(LINGER);
        tokio::select! {
            () = unwatched(&mut viewers, time) => {}
            _ = wanted.wait_for(|s| !s.silence) => {}
            () = mute_outputs(&mut muted) => {}
        }
        for mut helper in muted {
            drop(helper.stdin.take());
            let _ = helper.wait().await;
        }
    }
}

/// Wait until there has been no viewer for some time, which is asked for when the last one leaves.
pub async fn unwatched(viewers: &mut watch::Receiver<usize>, time: impl Fn() -> Duration) {
    loop {
        let _ = viewers.wait_for(|count| *count == 0).await;
        if tokio::time::timeout(time(), viewers.wait_for(|count| *count > 0)).await.is_err() {
            return;
        }
    }
}

/// Mute the default output, and each one that becomes the default later. Never ends.
async fn mute_outputs(muted: &mut Vec<Child>) {
    let mut told = false;
    loop {
        let Err(error) = follow_default(muted).await;
        if !told {
            eprintln!("the computer's own speakers may stay on: {error:#}");
            told = true;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

async fn follow_default(muted: &mut Vec<Child>) -> Result<std::convert::Infallible> {
    let mut monitor = crate::helper(&["stdbuf", "-oL", "pw-metadata", "-m", "0", "default.audio.sink"])
        .spawn()
        .context("cannot start pw-metadata")?;
    let mut lines = BufReader::new(monitor.stdout.take().unwrap()).lines();
    while let Some(line) = lines.next_line().await? {
        if line.starts_with("update:") {
            let helper = Command::new("sh")
                .args(["-c", MUTE])
                .stdin(Stdio::piped())
                .process_group(0) // or Ctrl+C would reach its programs as well
                .spawn()
                .context("cannot start sh")?;
            muted.push(helper);
        }
    }
    bail!("pw-metadata ended")
}
