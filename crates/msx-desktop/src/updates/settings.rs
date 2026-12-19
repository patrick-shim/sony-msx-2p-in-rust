//! Separate from the desktop preferences so a background check cannot overwrite them.
use msx_disk_storage::WritePolicy;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Settings {
    pub automatic: bool,
    #[serde(default)]
    pub download: bool,
    #[serde(default)]
    pub install_on_exit: bool,
    pub last_attempt: u64,
}

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl Settings {
    pub fn background_download(self) -> bool {
        self.automatic && self.download
    }

    pub fn due(self, now: u64) -> bool {
        self.automatic
            && (self.last_attempt == 0
                || self.last_attempt > now
                || now - self.last_attempt >= 24 * 60 * 60)
    }
}

pub(super) struct Store {
    policy: WritePolicy,
    path: PathBuf,
    baseline: Option<Vec<u8>>,
    pub settings: Settings,
}

impl Store {
    pub fn open(workspace: &Path) -> io::Result<Self> {
        let policy = WritePolicy::settings(workspace)?;
        let path = policy.validate(Path::new("local/settings/updates.json"))?;
        let baseline = match File::open(&path) {
            Ok(file) => {
                let mut bytes = Vec::new();
                file.take(1025).read_to_end(&mut bytes)?;
                if bytes.len() > 1024 {
                    return Err(io::Error::other("Update settings too large."));
                }
                Some(bytes)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        let settings = match &baseline {
            Some(bytes) => serde_json::from_slice(bytes)?,
            None => Settings {
                automatic: true,
                download: true,
                install_on_exit: true,
                last_attempt: 0,
            },
        };
        Ok(Self {
            policy,
            path,
            baseline,
            settings,
        })
    }

    pub fn save(&mut self, settings: Settings) -> io::Result<()> {
        let bytes = serde_json::to_vec(&settings)?;
        match &self.baseline {
            Some(previous) => self
                .policy
                .replace_if_unchanged(&self.path, previous, &bytes)?,
            None => self.policy.create_atomic_bytes(&self.path, &bytes)?,
        }
        self.baseline = Some(bytes);
        self.settings = settings;
        Ok(())
    }
}
