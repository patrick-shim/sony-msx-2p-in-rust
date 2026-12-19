//! Versioned desktop preferences; no GUI, emulator, or host-audio dependency.
//! Capture is a session action and is deliberately never restored from disk.
use msx_disk_storage::WritePolicy;
use std::{
    collections::HashSet,
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
};

pub const MAX_RECENTS: usize = 10;
const MAX_FILE_BYTES: usize = 256 * 1024;
const MAX_PATH_BYTES: usize = 4096;
const HEADER: &str = "SONY_MSX_DESKTOP_PREFERENCES_V3";
const V2_HEADER: &str = "SONY_MSX_DESKTOP_PREFERENCES_V2";
const LEGACY_HEADER: &str = "SONY_MSX_DESKTOP_PREFERENCES_V1";

#[derive(Debug, Clone, PartialEq)]
pub struct Preferences {
    pub volume: f32,
    pub boost_db: f32,
    pub ram_bytes: usize,
    pub fdd_turbo: bool,
    pub mute: bool,
    pub integer_scale: bool,
    pub scanlines: bool,
    pub smooth_scaling: bool,
    pub pause_on_focus_loss: bool,
    pub show_inspector: bool,
    /// Session-only input capture, always false after loading preferences.
    pub keyboard_capture: bool,
    pub recents: Vec<PathBuf>,
    pub bios_dir: PathBuf,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            volume: 0.7,
            boost_db: 18.0,
            ram_bytes: 65536,
            fdd_turbo: false,
            mute: false,
            integer_scale: false,
            scanlines: false,
            smooth_scaling: false,
            pause_on_focus_loss: false,
            show_inspector: false,
            keyboard_capture: false,
            recents: Vec::new(),
            bios_dir: PathBuf::from("local/bios"),
        }
    }
}
impl Preferences {
    pub fn remember(&mut self, path: impl Into<PathBuf>) {
        let path = path.into();
        self.recents.retain(|recent| *recent != path);
        self.recents.insert(0, path);
        self.recents.truncate(MAX_RECENTS);
    }
    fn validate(&self) -> io::Result<()> {
        if !self.volume.is_finite() || !(0.0..=1.0).contains(&self.volume) {
            return Err(invalid(
                "preference volume must be finite and between zero and one",
            ));
        }
        if !self.boost_db.is_finite() || !(0.0..=30.0).contains(&self.boost_db) {
            return Err(invalid(
                "playback boost must be finite and between 0 and 30 dB",
            ));
        }
        if ![65536, 131072, 262144, 524288].contains(&self.ram_bytes) {
            return Err(invalid("unsupported mapper RAM size"));
        }
        if self.recents.len() > MAX_RECENTS {
            return Err(invalid("too many recent paths"));
        }
        validate_path(&self.bios_dir)?;
        let mut seen = HashSet::new();
        for path in &self.recents {
            validate_path(path)?;
            if !seen.insert(path) {
                return Err(invalid("duplicate recent path"));
            }
        }
        Ok(())
    }
    pub fn encode(&self) -> io::Result<Vec<u8>> {
        self.validate()?;
        let mut text = format!(
            "{HEADER}\nvolume={}\nboost_db={}\nram_bytes={}\nfdd_turbo={}\nmute={}\ninteger_scale={}\nscanlines={}\nsmooth_scaling={}\npause_on_focus_loss={}\nshow_inspector={}\nbios_dir={}\n",
            self.volume,
            self.boost_db,
            self.ram_bytes,
            self.fdd_turbo,
            self.mute,
            self.integer_scale,
            self.scanlines,
            self.smooth_scaling,
            self.pause_on_focus_loss,
            self.show_inspector,
            escape_path(&self.bios_dir)?
        );
        for path in &self.recents {
            text.push_str("recent=");
            text.push_str(&escape_path(path)?);
            text.push('\n');
        }
        if text.len() > MAX_FILE_BYTES {
            return Err(invalid("preferences exceed the file size limit"));
        }
        Ok(text.into_bytes())
    }
    pub fn decode(bytes: &[u8]) -> io::Result<Self> {
        if bytes.len() > MAX_FILE_BYTES {
            return Err(invalid("preferences exceed the file size limit"));
        }
        let text = std::str::from_utf8(bytes).map_err(|_| invalid("preferences are not UTF-8"))?;
        let mut lines = text.lines();
        let legacy = match lines.next() {
            Some(HEADER | V2_HEADER) => false,
            Some(LEGACY_HEADER) => true,
            _ => return Err(invalid("unsupported desktop preferences version")),
        };
        let mut prefs = Self::default();
        let mut seen = HashSet::new();
        for line in lines {
            if line.is_empty() {
                continue;
            }
            let (key, value) = line
                .split_once('=')
                .ok_or_else(|| invalid("malformed preference line"))?;
            if key != "recent" && !seen.insert(key) {
                return Err(invalid("duplicate preference key"));
            }
            match key {
                "volume" => {
                    prefs.volume = value
                        .parse()
                        .map_err(|_| invalid("invalid preference volume"))?
                }
                "mute" => prefs.mute = parse_bool(value)?,
                "fdd_turbo" => prefs.fdd_turbo = parse_bool(value)?,
                "ram_bytes" => {
                    prefs.ram_bytes = value
                        .parse()
                        .map_err(|_| invalid("invalid mapper RAM size"))?
                }
                "boost_db" => {
                    prefs.boost_db = value
                        .parse()
                        .map_err(|_| invalid("invalid playback boost"))?
                }
                "integer_scale" => prefs.integer_scale = parse_bool(value)?,
                "scanlines" => prefs.scanlines = parse_bool(value)?,
                "smooth_scaling" => prefs.smooth_scaling = parse_bool(value)?,
                "pause_on_focus_loss" => prefs.pause_on_focus_loss = parse_bool(value)?,
                "show_inspector" => prefs.show_inspector = parse_bool(value)?,
                "bios_dir" => prefs.bios_dir = decode_path(value)?,
                "recent" => {
                    if prefs.recents.len() >= MAX_RECENTS {
                        return Err(invalid("too many recent paths"));
                    }
                    prefs.recents.push(decode_path(value)?);
                }
                // Older experimental files may have stored this setting. Never
                // restore it: starting the app cannot capture the keyboard.
                "keyboard_capture" => {
                    parse_bool(value)?;
                }
                _ => return Err(invalid("unknown preference key")),
            }
        }
        // Version 1 enabled inactive-window pausing by default. Adopt the
        // requested background-running behavior on this one-time upgrade.
        // Version 2 persists an explicit opt-in to inactive-window pausing.
        if legacy {
            prefs.pause_on_focus_loss = false;
        }
        prefs.validate()?;
        Ok(prefs)
    }
}
fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn parse_bool(value: &str) -> io::Result<bool> {
    match value {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(invalid("invalid boolean preference")),
    }
}
fn validate_path(path: &Path) -> io::Result<&str> {
    let text = path
        .to_str()
        .ok_or_else(|| invalid("preference paths must be valid UTF-8"))?;
    if text.is_empty() || text.len() > MAX_PATH_BYTES || text.contains('\0') {
        return Err(invalid("invalid preference path length or NUL byte"));
    }
    Ok(text)
}
fn escape_path(path: &Path) -> io::Result<String> {
    use std::fmt::Write;
    let mut escaped = String::new();
    for byte in validate_path(path)?.bytes() {
        if byte.is_ascii_alphanumeric() || b"/\\:._- ".contains(&byte) {
            escaped.push(char::from(byte));
        } else {
            write!(escaped, "%{byte:02X}").expect("writing a String cannot fail");
        }
    }
    Ok(escaped)
}
fn decode_path(value: &str) -> io::Result<PathBuf> {
    let mut bytes = Vec::new();
    let mut input = value.bytes();
    while let Some(byte) = input.next() {
        if byte == b'%' {
            let high = input
                .next()
                .and_then(|digit| char::from(digit).to_digit(16))
                .ok_or_else(|| invalid("invalid path escape"))?;
            let low = input
                .next()
                .and_then(|digit| char::from(digit).to_digit(16))
                .ok_or_else(|| invalid("invalid path escape"))?;
            bytes.push((high * 16 + low) as u8);
        } else {
            bytes.push(byte);
        }
        if bytes.len() > MAX_PATH_BYTES {
            return Err(invalid("preference path is too long"));
        }
    }
    let path =
        PathBuf::from(String::from_utf8(bytes).map_err(|_| invalid("path escape is not UTF-8"))?);
    validate_path(&path)?;
    Ok(path)
}

pub struct PreferencesStore {
    path: PathBuf,
    policy: WritePolicy,
    baseline: Option<Vec<u8>>,
    warning: Option<String>,
}
impl PreferencesStore {
    /// Opening is read-only. Malformed settings return defaults and a visible
    /// warning; save refuses to overwrite that malformed original.
    pub fn open(workspace: &Path) -> io::Result<(Self, Preferences)> {
        let policy = WritePolicy::settings(workspace)?;
        let path = policy.validate(Path::new("local/settings/desktop-preferences.txt"))?;
        let baseline = match File::open(&path) {
            Ok(file) => {
                let mut bytes = Vec::new();
                file.take((MAX_FILE_BYTES + 1) as u64)
                    .read_to_end(&mut bytes)?;
                Some(bytes)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        let (prefs, warning) = match &baseline {
            Some(bytes) => match Preferences::decode(bytes) {
                Ok(prefs) => (prefs, None),
                Err(error) => (
                    Preferences::default(),
                    Some(format!(
                        "Cannot load desktop preferences: {error}. Defaults are in use; the original file is preserved."
                    )),
                ),
            },
            None => (Preferences::default(), None),
        };
        Ok((
            Self {
                path,
                policy,
                baseline,
                warning,
            },
            prefs,
        ))
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn warning(&self) -> Option<&str> {
        self.warning.as_deref()
    }
    pub fn save(&mut self, prefs: &Preferences) -> io::Result<bool> {
        if self.warning.is_some() {
            return Err(invalid(
                "malformed original preferences are preserved; resolve or remove that file before saving",
            ));
        }
        let encoded = prefs.encode()?;
        match &self.baseline {
            Some(expected) if *expected == encoded => {
                self.policy.validate(&self.path)?;
                let mut current = Vec::new();
                File::open(&self.path)?
                    .take((expected.len() + 1) as u64)
                    .read_to_end(&mut current)?;
                if current != *expected {
                    return Err(io::Error::other(
                        "desktop preferences changed outside this session; save refused",
                    ));
                }
                return Ok(false);
            }
            Some(expected) => self
                .policy
                .replace_if_unchanged(&self.path, expected, &encoded)?,
            None => self.policy.create_atomic_bytes(&self.path, &encoded)?,
        }
        self.baseline = Some(encoded);
        Ok(true)
    }
}
