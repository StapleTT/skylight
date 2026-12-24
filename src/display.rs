//! A screen of its own for the viewer, in the size and scale of the viewer's window. The computer's other screens are off
//! meanwhile, so their windows are on this one, and nobody in the room sees them.
// ponytail: Hyprland with a Lua configuration only
use crate::settings::Store;
use crate::speakers::unwatched;
use crate::theme;
use anyhow::{Context, Result, bail, ensure};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant, sleep};

pub const NAME: &str = "SKYLIGHT";
/// Twice the stream's rate, so that a picture never waits long for the next refresh.
const REFRESH: u32 = 120;
/// Longest wait for Hyprland to change its screens.
const SETTLE: Duration = Duration::from_secs(3);
/// Desktop shells ask for the list of screens after each change. If the next change comes before the answer, they may show
/// their bars on a screen that is gone.
const SHELLS: Duration = Duration::from_millis(300);
/// How often to see whether the screens are still as they should be. Hyprland resets them when its configuration is edited.
const CHECK: Duration = Duration::from_secs(1);
/// H.264 encoders take no more in either direction.
const LARGEST: f64 = 4096.0;
const SMALLEST: f64 = 320.0;

/// Finds out which workspace to show on the next screen. A lock screen may show an empty one meanwhile, and not know that
/// it should go back on another screen. The one with the window used last is right then.
const WORKSPACE: &str = r#"
locked() { hyprctl locked | grep -q true; }
workspace=$(hyprctl activeworkspace | sed -n '1s/^workspace \([0-9]*\) (.*/\1/p')
if locked && hyprctl activeworkspace | grep -q 'windows: 0$'; then
  last=$(hyprctl clients | awk '$1 == "workspace:" { on = $2 } $1 == "focusHistoryID:" && $2 == 0 && on > 0 { print on }')
  workspace=${last:-$workspace}
fi
"#;

/// Locks the computer, unless its settings say otherwise, and brings the other screens back. It runs after WORKSPACE, once its input is closed, which also
/// happens when skylight crashes.
const RESTORE: &str = r#"
asleep=$(hyprctl monitors | grep 'dpmsStatus: 0$')
wait_locked() {
  for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30; do
    locked && return
    sleep 0.1
  done
  false
}
# First, so that nobody sees anything on the other screens.
if ! locked && ! grep -q '"lock": false' "$4"; then
  # A service is in no session itself.
  loginctl lock-session "${XDG_SESSION_ID:-$(loginctl show-user "$(id -u)" -p Display --value)}"
  if ! wait_locked; then
    setsid hyprlock >/dev/null 2>&1 &
    wait_locked || echo "the computer could not be locked, so its screens show everything" >&2
  fi
fi
[ "$2" ] && hyprctl setcursor "$2" "$3"
hyprctl reload # the only way back to what the configuration says about each screen
for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15; do
  sleep 0.2
  hyprctl monitors | grep '^Monitor' | grep -qv "^Monitor $1 " && break
done
sleep 0.3
hyprctl output remove "$1"
[ "$workspace" ] && hyprctl eval "hl.dispatch(hl.dsp.focus({ workspace = \"$workspace\" }))"
# Nothing else would put them back to sleep before somebody uses the computer.
[ "$asleep" ] && hyprctl eval 'hl.dispatch(hl.dsp.dpms({ action = "off" }))'
"#;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mode {
    width: u32,
    height: u32,
    /// How many quarters of a pixel a unit of the desktop has on each side.
    pub quarters: u32,
}

impl Mode {
    /// The largest that fits into a window. Hyprland wants whole units and the encoder wants even numbers, so it may be a few
    /// pixels smaller.
    pub fn fitting(width: f64, height: f64, scale: f64) -> Result<Self> {
        ensure!(
            [width, height, scale].iter().all(|n| n.is_finite() && *n > 0.0),
            "sent an impossible window size"
        );
        let shrink = (LARGEST / width.max(height)).min(1.0);
        let quarters = (scale * shrink * 4.0).round().clamp(4.0, 16.0) as u32;
        // A multiple of this many pixels is a whole number of units, and even.
        let step = match quarters % 4 {
            0 => quarters / 4,
            2 => quarters / 2,
            _ => quarters,
        };
        let step = if step % 2 == 0 { step } else { step * 2 };
        let fit = |size: f64| ((size * shrink).max(SMALLEST) + 0.01) as u32 / step * step;
        Ok(Self {
            width: fit(width),
            height: fit(height),
            quarters,
        })
    }

    fn scale(&self) -> f64 {
        self.quarters as f64 / 4.0
    }
}

pub struct Request {
    pub mode: Mode,
    pub done: oneshot::Sender<Result<()>>,
}

/// Never ends. `viewers` is how many there are. The screen stays for some time after the last one, so that reloading the page
/// does not rearrange everything twice.
pub async fn run(mut viewers: watch::Receiver<usize>, mut requests: mpsc::UnboundedReceiver<Request>, settings: &Store) {
    while viewers.wait_for(|count| *count > 0).await.is_ok() {
        let mut restorer = None;
        tokio::select! {
            () = unwatched(&mut viewers, || settings.get().wait()) => {}
            () = hold(&mut requests, &mut restorer, &settings.path) => {}
        }
        if let Some(mut restorer) = restorer {
            drop(restorer.stdin.take());
            let _ = restorer.wait().await;
        }
    }
}

/// Keep the screens as requested. Never ends.
async fn hold(requests: &mut mpsc::UnboundedReceiver<Request>, restorer: &mut Option<Child>, settings: &Path) {
    let mut held = None;
    loop {
        tokio::select! {
            Some(Request { mode, done }) = requests.recv() => {
                let result = apply(mode, restorer, settings).await;
                held = result.is_ok().then_some(mode);
                let _ = done.send(result);
            }
            () = sleep(CHECK), if held.is_some() => {
                if let Some(mode) = held
                    && let Ok(screens) = screens().await
                    && !(is_ready(&screens, mode) && is_alone(&screens))
                    && let Err(error) = apply(mode, restorer, settings).await
                {
                    eprintln!("cannot keep the virtual screen: {error:#}");
                    held = None;
                }
            }
        }
    }
}

async fn apply(mode: Mode, restorer: &mut Option<Child>, settings: &Path) -> Result<()> {
    let exists = |screens: &[Screen]| screens.iter().any(|s| s.name == NAME);
    let is_new = !exists(&screens().await?);
    let find = crate::helper(&["sh", "-c", &format!("{WORKSPACE} echo $workspace")]).output().await?;
    let workspace = String::from_utf8_lossy(&find.stdout).trim().to_owned();
    if restorer.is_none() {
        let (cursors, size) = theme::hide().await.unwrap_or_else(|error| {
            eprintln!("the cursor stays in the picture: {error:#}");
            Default::default()
        });
        let started = Command::new("sh")
            .args(["-c", &format!("trap '' INT TERM HUP\ncat >/dev/null\n{WORKSPACE}{RESTORE}")])
            .args(["sh", NAME, &cursors, &size])
            .arg(settings)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .process_group(0) // or Ctrl+C would reach its programs as well
            .spawn();
        *restorer = Some(started.context("cannot start sh")?);
    }
    let Mode { width, height, .. } = mode;
    let scale = mode.scale();
    // The rule comes first, so that a new screen starts with it.
    evaluate(&format!(
        r#"hl.monitor({{ output = "{NAME}", mode = "{width}x{height}@{REFRESH}", position = "auto", scale = {scale} }})"#
    ))
    .await?;
    if is_new {
        hyprctl(&["output", "create", "headless", NAME]).await?;
    }
    settle(|screens| is_ready(screens, mode))
        .await
        .context("Hyprland did not make the virtual screen")?;
    if is_new {
        sleep(SHELLS).await;
    }
    if is_alone(&screens().await?) {
        return Ok(());
    }
    for screen in screens().await?.iter().filter(|s| s.is_on && s.name != NAME) {
        evaluate(&format!(r#"hl.monitor({{ output = "{}", disabled = true }})"#, screen.name)).await?;
    }
    settle(is_alone).await.context("another screen stayed on")?;
    sleep(SHELLS).await;
    evaluate(&format!(r#"hl.dispatch(hl.dsp.focus({{ monitor = "{NAME}" }}))"#)).await?;
    // A new screen starts with an empty workspace.
    if !workspace.is_empty() {
        evaluate(&format!(r#"hl.dispatch(hl.dsp.focus({{ workspace = "{workspace}" }}))"#)).await?;
    }
    Ok(())
}

#[derive(PartialEq, Debug)]
struct Screen {
    name: String,
    size: (u32, u32),
    scale: f64,
    is_on: bool,
}

fn is_ready(screens: &[Screen], mode: Mode) -> bool {
    let fits = |s: &Screen| s.name == NAME && s.is_on && s.size == (mode.width, mode.height) && s.scale == mode.scale();
    screens.iter().any(fits)
}

fn is_alone(screens: &[Screen]) -> bool {
    screens.iter().all(|s| s.name == NAME || !s.is_on)
}

/// Whether somebody may be using the computer itself: its own screens are on, and it is not locked.
pub async fn is_used() -> Result<bool> {
    let is_watched = screens().await?.iter().any(|s| s.name == NAME && s.is_on);
    Ok(!is_watched && !is_locked().await?)
}

pub async fn is_locked() -> Result<bool> {
    Ok(hyprctl(&["locked"]).await?.trim() == "true")
}

async fn settle(done: impl Fn(&[Screen]) -> bool) -> Result<()> {
    let end = Instant::now() + SETTLE;
    while !done(&screens().await?) {
        ensure!(Instant::now() < end, "it took too long");
        sleep(Duration::from_millis(30)).await;
    }
    Ok(())
}

async fn screens() -> Result<Vec<Screen>> {
    Ok(parse(&hyprctl(&["monitors", "all"]).await?))
}

fn parse(text: &str) -> Vec<Screen> {
    let one = |text: &str| {
        let (name, rest) = text.split_once(" (ID ")?;
        let value = |key: &str| rest.lines().find_map(|l| l.trim_start().strip_prefix(key)?.strip_prefix(": "));
        let (width, height) = rest.lines().nth(1)?.trim().split_once('@')?.0.split_once('x')?;
        Some(Screen {
            name: name.to_owned(),
            size: (width.parse().ok()?, height.parse().ok()?),
            scale: value("scale")?.parse().ok()?,
            is_on: value("disabled")? == "false",
        })
    };
    format!("\n{text}").split("\nMonitor ").filter_map(one).collect()
}

pub async fn evaluate(lua: &str) -> Result<()> {
    let answer = hyprctl(&["eval", lua]).await?;
    ensure!(answer.trim() == "ok", "Hyprland answered {:?} to {lua}", answer.trim());
    Ok(())
}

pub async fn hyprctl(arguments: &[&str]) -> Result<String> {
    let run = crate::helper(&["hyprctl"]).args(arguments).output();
    let output = tokio::time::timeout(SETTLE, run).await.context("Hyprland does not answer")??;
    let answer = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.status.success() {
        bail!("hyprctl {} failed: {}", arguments.join(" "), answer.trim());
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_the_window() {
        let mode = |w, h, scale| {
            let m = Mode::fitting(w, h, scale).unwrap();
            (m.width, m.height, m.scale())
        };
        assert_eq!(mode(2560.0, 1440.0, 1.0), (2560, 1440, 1.0));
        assert_eq!(mode(2560.0, 1440.0, 1.5), (2556, 1440, 1.5));
        assert_eq!(mode(2940.0, 1846.0, 2.0), (2940, 1846, 2.0));
        assert_eq!(mode(1279.0, 703.0, 1.0), (1278, 702, 1.0));
        assert_eq!(mode(5120.0, 2880.0, 2.0), (4092, 2304, 1.5));
        assert_eq!(mode(10.0, 5000.0, 9.0).2, 4.0);
        for scale in 4..=16 {
            for size in [701.0, 1366.0, 2559.0, 9999.0] {
                let m = Mode::fitting(size, size / 2.0, scale as f64 / 4.0).unwrap();
                for side in [m.width, m.height] {
                    assert!(side % 2 == 0 && side * 4 % m.quarters == 0 && (290..=4096).contains(&side), "{m:?}");
                }
            }
        }
        for wrong in [(0.0, 5.0, 1.0), (5.0, f64::NAN, 1.0), (5.0, 5.0, f64::INFINITY), (5.0, 5.0, -1.0)] {
            assert!(Mode::fitting(wrong.0, wrong.1, wrong.2).is_err());
        }
    }

    #[test]
    fn reads_what_hyprctl_says() {
        let text = "Monitor DP-3 (ID 0):\n\t2560x1440@279.96100 at 0x0\n\tdescription: A Monitor Of Mine\n\tscale: 1.00\n\tdisabled: true\n\n\
                    Monitor SKYLIGHT (ID 1):\n\t2556x1440@120.00000 at 0x0\n\tscale: 1.50\n\tdisabled: false\n\n";
        let screens = parse(text);
        assert_eq!(screens.len(), 2);
        assert!(is_ready(&screens, Mode::fitting(2560.0, 1440.0, 1.5).unwrap()) && is_alone(&screens));
        assert!(!is_ready(&screens, Mode::fitting(2560.0, 1440.0, 1.0).unwrap()));
        assert!(!is_alone(&parse(&text.replace("true", "false"))));
    }
}
