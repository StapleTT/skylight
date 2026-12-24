//! The devices that may see and control this computer, and how a new one becomes one of them.
//!
//! A device proves itself with a secret that it got when it was paired. Only the hash of it is kept here. To pair, the computer
//! shows a code that has to be entered on the device, so whoever does that can see the computer's screen.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};
use tokio::sync::watch;

/// How long a code can be used.
const CODE_LIFE: Duration = Duration::from_secs(180);
/// A code with less time than this left is not shown again.
const CODE_REST: Duration = Duration::from_secs(60);
/// Between two times that a code is shown, as anybody in the network can ask for that.
const SHOW_PAUSE: Duration = Duration::from_secs(5);
/// Wrong codes in a row until nobody can pair any more. Guessing has a chance of one in a hundred thousand.
const MOST_WRONG: u32 = 10;
const LONGEST_NAME: usize = 40;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    /// SHA-256 of the secret, which is long and random, so that needs no salt.
    hash: String,
    /// In seconds since 1970, like `used`.
    pub paired: u64,
    pub used: u64,
}

#[derive(Default)]
struct Pairing {
    code: Option<(String, Instant)>,
    shown: Option<Instant>,
    wrong: u32,
}

pub struct Devices {
    path: PathBuf,
    list: Mutex<Vec<Device>>,
    pairing: Mutex<Pairing>,
    changed: watch::Sender<()>,
}

impl Devices {
    pub fn load(folder: &Path) -> Result<Self> {
        let path = folder.join("devices.json");
        let list = match std::fs::read(&path) {
            Ok(text) => serde_json::from_slice(&text).with_context(|| format!("{} is damaged", path.display()))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(error).with_context(|| format!("cannot read {}", path.display())),
        };
        Ok(Self {
            path,
            list: Mutex::new(list),
            pairing: Mutex::default(),
            changed: watch::Sender::new(()),
        })
    }

    pub fn all(&self) -> Vec<Device> {
        self.list.lock().unwrap().clone()
    }

    /// The device with this secret.
    pub fn find(&self, secret: &str) -> Option<Device> {
        let hash = hash(secret);
        self.list.lock().unwrap().iter().find(|d| d.hash == hash).cloned()
    }

    /// Note that a device was used now.
    pub fn touch(&self, id: &str) -> Result<()> {
        self.change(|list| list.iter_mut().filter(|d| d.id == id).for_each(|d| d.used = now()))
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        self.change(|list| list.retain(|d| d.id != id))
    }

    /// Returns once this device is not paired any more.
    pub async fn removed(&self, id: &str) {
        let mut changed = self.changed.subscribe();
        while self.list.lock().unwrap().iter().any(|d| d.id == id) {
            let _ = changed.changed().await;
        }
    }

    /// The code to show on this computer. The error is for whoever asked.
    pub fn code(&self) -> Result<String> {
        let mut pairing = self.pairing.lock().unwrap();
        ensure!(
            pairing.wrong < MOST_WRONG,
            "Pairing is off after too many wrong codes. Restart skylight on the computer to turn it on again."
        );
        ensure!(
            pairing.shown.is_none_or(|at| at.elapsed() >= SHOW_PAUSE),
            "The computer has just shown a code. Look there, or try again in a few seconds."
        );
        // The same one again, or somebody else could keep replacing it.
        let code = match pairing.code.take() {
            Some((code, end)) if end > Instant::now() + CODE_REST => (code, end),
            _ => (random_code()?, Instant::now() + CODE_LIFE),
        };
        pairing.shown = Some(Instant::now());
        Ok(pairing.code.insert(code).0.clone())
    }

    /// Add a device that knows the code. Returns its secret. The error is for whoever entered the code.
    pub fn pair(&self, code: &str, name: &str) -> Result<String> {
        let mut pairing = self.pairing.lock().unwrap();
        let end = pairing.code.as_ref().map(|c| c.1);
        ensure!(end.is_some_and(|end| end > Instant::now()), "This code has run out. Show a new one.");
        if !pairing.code.as_ref().is_some_and(|c| same(c.0.as_bytes(), code.as_bytes())) {
            pairing.wrong += 1;
            if pairing.wrong >= MOST_WRONG {
                pairing.code = None;
            }
            anyhow::bail!("That is not the code. Check it on the computer and try again.");
        }
        let secret = random_hex::<32>()?;
        let device = Device {
            id: random_hex::<8>()?,
            name: tidy(name),
            hash: hash(&secret),
            paired: now(),
            used: now(),
        };
        self.change(|list| list.push(device))?;
        *pairing = Pairing::default();
        Ok(secret)
    }

    /// Nothing changes if it cannot be saved.
    fn change(&self, change: impl FnOnce(&mut Vec<Device>)) -> Result<()> {
        let mut list = self.list.lock().unwrap();
        let mut new = list.clone();
        change(&mut new);
        if new != *list {
            write_private(&self.path, &serde_json::to_vec_pretty(&new)?)?;
            *list = new;
            self.changed.send_replace(());
        }
        Ok(())
    }
}

/// Where skylight keeps its files, which only this user can read.
pub fn folder() -> Result<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
    let base = match base {
        Some(path) => path,
        None => PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?).join(".local/share"),
    };
    let folder = base.join("skylight");
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&folder)?;
    Ok(folder)
}

/// Write a file that only this user can read, all of it or nothing.
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let new = path.with_extension(format!("new-{}", random_hex::<4>()?));
    let write = || {
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&new)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&new, path)
    };
    write().with_context(|| {
        let _ = std::fs::remove_file(&new);
        format!("cannot write {}", path.display())
    })
}

fn now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |t| t.as_secs())
}

/// A name that somebody chose, fit for a list and a terminal.
fn tidy(name: &str) -> String {
    let words: Vec<_> = name
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|w| !w.is_empty())
        .collect();
    let name: String = words.join(" ").chars().take(LONGEST_NAME).collect();
    if name.is_empty() { "Unnamed device".into() } else { name }
}

fn hash(secret: &str) -> String {
    hex(&Sha256::digest(secret))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn random_hex<const N: usize>() -> Result<String> {
    Ok(hex(&random::<N>()?))
}

/// Six digits.
fn random_code() -> Result<String> {
    Ok(format!("{:06}", u64::from_le_bytes(random()?) % 1_000_000))
}

/// Compare without revealing through timing how much was right.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |diff, (x, y)| diff | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With a folder of its own, which goes away with it.
    struct Temporary(PathBuf);

    impl Temporary {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("skylight-test-{}", random_hex::<8>().unwrap()));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Temporary {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn pairs_with_the_right_code_once() {
        let folder = Temporary::new();
        let devices = Devices::load(&folder.0).unwrap();
        assert!(devices.pair("", "x").is_err() && devices.pair("000000", "x").is_err());
        let code = devices.code().unwrap();
        assert!(code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()));
        assert!(devices.code().is_err(), "shown twice at once");
        let secret = devices.pair(&code, "  My\n\u{1b}[31m laptop ").unwrap();
        assert!(devices.pair(&code, "again").is_err());

        let found = devices.find(&secret).unwrap();
        assert_eq!(found.name, "My [31m laptop");
        for wrong in ["", &found.hash, &found.id, &secret[1..]] {
            assert!(devices.find(wrong).is_none());
        }
        let text = std::fs::read_to_string(folder.0.join("devices.json")).unwrap();
        assert!(!text.contains(&secret));
        assert_eq!(Devices::load(&folder.0).unwrap().find(&secret), Some(found.clone()));

        devices.remove(&found.id).unwrap();
        assert!(devices.find(&secret).is_none());
        assert!(Devices::load(&folder.0).unwrap().all().is_empty());
        assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 1);
    }

    #[test]
    fn stops_guessing() {
        let folder = Temporary::new();
        let devices = Devices::load(&folder.0).unwrap();
        let code = devices.code().unwrap();
        for _ in 0..MOST_WRONG {
            assert!(devices.pair("1234567", "x").is_err());
        }
        assert!(devices.pair(&code, "x").is_err());
        devices.pairing.lock().unwrap().shown = None;
        assert!(devices.code().unwrap_err().to_string().contains("Restart"));
        assert!(devices.all().is_empty());
    }

    #[test]
    fn codes_run_out() {
        let folder = Temporary::new();
        let devices = Devices::load(&folder.0).unwrap();
        let code = devices.code().unwrap();
        devices.pairing.lock().unwrap().shown = None;
        assert_eq!(devices.code().unwrap(), code, "a valid code was replaced");
        devices.pairing.lock().unwrap().code.as_mut().unwrap().1 = Instant::now();
        assert!(devices.pair(&code, "x").unwrap_err().to_string().contains("run out"));
    }

    #[test]
    fn does_not_replace_a_damaged_list() {
        let folder = Temporary::new();
        std::fs::write(folder.0.join("devices.json"), "[{").unwrap();
        assert!(Devices::load(&folder.0).is_err());
    }
}
