//! What can be changed on the dashboard about this computer, for whoever watches. Each device keeps its own settings itself.
use crate::devices::write_private;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::watch;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Lock the computer after the last viewer has left. display.rs also reads this from the file.
    pub lock: bool,
    /// Seconds between that and everything going back to normal.
    pub wait: u64,
    /// Keep the computer's own speakers silent while somebody watches.
    pub silence: bool,
    /// Let new devices pair.
    pub pairing: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            lock: true,
            wait: 10,
            silence: true,
            pairing: true,
        }
    }
}

impl Settings {
    pub fn wait(&self) -> Duration {
        Duration::from_secs(self.wait)
    }
}

pub struct Store {
    pub path: PathBuf,
    current: watch::Sender<Settings>,
}

impl Store {
    pub fn load(folder: &Path) -> Result<Self> {
        let path = folder.join("settings.json");
        let settings = match std::fs::read(&path) {
            Ok(text) => serde_json::from_slice(&text).with_context(|| format!("{} is damaged", path.display()))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Settings::default(),
            Err(error) => return Err(error).with_context(|| format!("cannot read {}", path.display())),
        };
        Ok(Self {
            path,
            current: watch::Sender::new(settings),
        })
    }

    pub fn get(&self) -> Settings {
        self.current.borrow().clone()
    }

    pub fn follow(&self) -> watch::Receiver<Settings> {
        self.current.subscribe()
    }

    /// Nothing changes if it cannot be saved.
    pub fn set(&self, new: Settings) -> Result<()> {
        // Shorter, and reloading the page would lock the computer.
        ensure!((10..=600).contains(&new.wait), "The wait has to be between 10 seconds and 10 minutes.");
        write_private(&self.path, &serde_json::to_vec_pretty(&new)?)?;
        self.current.send_replace(new);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_what_was_set() {
        let folder = std::env::temp_dir().join(format!("skylight-settings-{}", std::process::id()));
        std::fs::create_dir(&folder).unwrap();
        let store = Store::load(&folder).unwrap();
        assert_eq!(store.get(), Settings::default());
        let new = Settings {
            lock: false,
            wait: 60,
            ..Settings::default()
        };
        store.set(new.clone()).unwrap();
        assert!(store.set(Settings { wait: 9, ..new.clone() }).is_err());
        assert_eq!((store.get(), Store::load(&folder).unwrap().get()), (new.clone(), new));
        // What the script in display.rs looks for.
        assert!(std::fs::read_to_string(&store.path).unwrap().contains("\"lock\": false"));
        std::fs::write(&store.path, "{ \"wait\": 30 }").unwrap();
        assert!(Store::load(&folder).unwrap().get().lock, "what is missing gets the usual value");
        std::fs::write(&store.path, "{").unwrap();
        assert!(Store::load(&folder).is_err());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
