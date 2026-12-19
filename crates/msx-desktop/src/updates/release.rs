//! Only a complete, stable release for this exact build target may be installed.
use semver::Version;
use serde::Deserialize;
use std::num::NonZeroU64;

pub(super) const REPOSITORY: &str = "patrick-shim/sony-msx-2p-in-rust";
pub(super) const CURRENT: &str = env!("CARGO_PKG_VERSION");
const MAX_INSTALLER: u64 = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Platform {
    WindowsX64,
    WindowsArm,
    MacUniversal,
}

impl Platform {
    pub fn current() -> Option<Self> {
        match (std::env::consts::OS, std::env::consts::ARCH) {
            ("windows", "x86_64") => Some(Self::WindowsX64),
            ("windows", "aarch64") => Some(Self::WindowsArm),
            ("macos", "x86_64" | "aarch64") => Some(Self::MacUniversal),
            _ => None,
        }
    }

    pub fn filename(self, version: &Version) -> String {
        let suffix = match self {
            Self::WindowsX64 => "windows-x64-Setup.exe",
            Self::WindowsArm => "windows-arm64-Setup.exe",
            Self::MacUniversal => "macos-universal.pkg",
        };
        format!("MSX-Studio-{version}-{suffix}")
    }
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    id: NonZeroU64,
    name: String,
    state: String,
    browser_download_url: String,
    digest: Option<String>,
    size: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Release {
    pub version: Version,
    pub filename: String,
    pub id: NonZeroU64,
    pub size: u64,
    pub sha256: [u8; 32],
}

pub(super) fn select(
    bytes: &[u8],
    platform: Platform,
    current: &str,
) -> Result<Option<Release>, &'static str> {
    let candidate: GithubRelease =
        serde_json::from_slice(bytes).map_err(|_| "Invalid GitHub release data.")?;
    if candidate.draft || candidate.prerelease {
        return Ok(None);
    }
    let tag = candidate.tag_name;
    let version = Version::parse(tag.strip_prefix('v').unwrap_or(&tag))
        .map_err(|_| "Unrecognized GitHub release tag.")?;
    if !version.pre.is_empty()
        || !version.build.is_empty()
        || version <= Version::parse(current).map_err(|_| "Invalid installed version.")?
    {
        return Ok(None);
    }
    let filename = platform.filename(&version);
    let mut matches = candidate.assets.into_iter().filter(|a| a.name == filename);
    let asset = matches
        .next()
        .ok_or("Installer unavailable for this system.")?;
    let url = format!("https://github.com/{REPOSITORY}/releases/download/{tag}/{filename}");
    if matches.next().is_some()
        || asset.state != "uploaded"
        || !(1..=MAX_INSTALLER).contains(&asset.size)
        || asset.browser_download_url != url
    {
        return Err("Installer metadata could not be verified.");
    }
    let hex = asset
        .digest
        .as_deref()
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .filter(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("No SHA-256 digest is available for this installer.")?;
    let mut sha256 = [0; 32];
    for (index, byte) in sha256.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[2 * index..2 * index + 2], 16)
            .map_err(|_| "Invalid installer digest.")?;
    }
    Ok(Some(Release {
        version,
        filename,
        id: asset.id,
        size: asset.size,
        sha256,
    }))
}
