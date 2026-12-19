//! Disable automatic redirects. Only a new, anonymous request may follow a signed URL.
use super::{
    endpoint::Endpoint,
    installer::{Installer, Transfer},
    release::{self, CURRENT, Platform, Release},
};
use std::{
    io::Read,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use ureq::{Agent, Body, http::Response};

const MAX_METADATA: u64 = 1024 * 1024;

fn client(timeout: Duration) -> Agent {
    #[allow(deprecated)]
    let crypto = Arc::new(rustls::crypto::ring::default_provider());
    let tls = ureq::tls::TlsConfig::builder()
        .unversioned_rustls_crypto_provider(crypto)
        .build();
    Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(timeout))
        .timeout_resolve(Some(Duration::from_secs(5)))
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_recv_response(Some(Duration::from_secs(8)))
        .timeout_per_read(Some(Duration::from_secs(4)))
        .user_agent(concat!("MSX-Studio/", env!("CARGO_PKG_VERSION")))
        .build()
        .new_agent()
}

fn request(client: &Agent, endpoint: Endpoint<'_>) -> Result<Response<Body>, &'static str> {
    endpoint
        .prepare(client, || std::env::var(super::endpoint::TOKEN))?
        .call()
        .map_err(|_| "GitHub is unreachable. Try again later.")
}

pub(super) fn check(platform: Platform) -> Result<Option<Release>, &'static str> {
    release::select(&latest()?, platform, CURRENT)
}

fn latest() -> Result<Vec<u8>, &'static str> {
    let mut response = request(&client(Duration::from_secs(10)), Endpoint::Latest)?;
    match response.status().as_u16() {
        200 => {}
        401 => return Err("GitHub rejected the update token."),
        404 => return Err("No stable release is available."),
        403 | 429 => return Err("GitHub denied access or is limiting requests."),
        _ => return Err("Cannot retrieve releases from GitHub."),
    }
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(MAX_METADATA + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Could not read release information.")?;
    if bytes.len() as u64 > MAX_METADATA {
        return Err("Release metadata too large.");
    }
    Ok(bytes)
}

pub(super) fn allowed_redirect(location: &str) -> bool {
    // Check the raw authority too. Normalization by a URL parser must not change
    // what is subsequently sent to an independent HTTP client.
    let hosts = [
        "release-assets.githubusercontent.com",
        "objects.githubusercontent.com",
    ];
    hosts
        .iter()
        .any(|host| location.starts_with(&format!("https://{host}/")))
        && !location.contains(['\\', '#'])
        && !location
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
        && url::Url::parse(location)
            .is_ok_and(|url| url.host_str().is_some_and(|h| hosts.contains(&h)))
}

pub(super) fn download(release: Release, transfer: &Transfer) -> Result<Installer, &'static str> {
    download_into(release, transfer, &std::env::temp_dir())
}

fn download_into(
    release: Release,
    transfer: &Transfer,
    parent: &std::path::Path,
) -> Result<Installer, &'static str> {
    if transfer.cancelled.load(Ordering::Relaxed) {
        return Err("Download cancelled.");
    }
    let client = client(Duration::from_secs(120));
    let mut response = request(&client, Endpoint::Asset(release.id))?;
    if matches!(response.status().as_u16(), 302 | 303 | 307) {
        if transfer.cancelled.load(Ordering::Relaxed) {
            return Err("Download cancelled.");
        }
        let location = response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .ok_or("Untrusted installer redirect.")?;
        response = request(&client, Endpoint::Redirect(location))?;
        #[cfg(test)]
        println!("Followed a GitHub asset redirect without credentials");
    }
    if response.status().as_u16() != 200 {
        return Err("Installer unavailable. Please try later.");
    }
    Installer::receive(parent, release, response.body_mut().as_reader(), transfer)
}

#[cfg(test)]
#[path = "live_release.rs"]
mod live_release;
