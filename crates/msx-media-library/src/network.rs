//! Bounded, sequential HTTPS requests. Archives remain in memory until installation.
use std::io::Read;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::catalog::parse_listing;
use crate::{
    CancellationToken, Catalog, CatalogEntry, CatalogSource, ErrorKind, LibraryError, Result,
};

pub const MAX_DOWNLOAD_BYTES: usize = 32 * 1024 * 1024;
const MAX_LISTING_BYTES: usize = 8 * 1024 * 1024;
const REQUEST_GAP: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DownloadedArchive {
    pub filename: String,
    pub source_url: String,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetworkPhase {
    Catalog,
    Download,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NetworkProgress {
    pub phase: NetworkPhase,
    pub filename: String,
    pub received: u64,
    pub total: Option<u64>,
    pub completed: usize,
    pub total_items: usize,
}

/// One worker owns one client. `&mut self` prevents simultaneous requests;
/// the start interval also applies when a request fails or is cancelled.
pub struct LibraryClient {
    agent: ureq::Agent,
    last_request: Option<Instant>,
}

impl LibraryClient {
    pub fn new() -> Result<Self> {
        // This explicit ring provider supports conventional TLS 1.2/1.3 with
        // certificate verification. Rustls marks it deprecated only for its
        // lack of post-quantum algorithms; avoid the aws-lc C/C++ build here.
        #[allow(deprecated)]
        let crypto = Arc::new(rustls::crypto::ring::default_provider());
        let tls = ureq::tls::TlsConfig::builder()
            .unversioned_rustls_crypto_provider(crypto)
            .build();
        let agent = ureq::Agent::config_builder()
            .tls_config(tls)
            .https_only(true)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(90)))
            .timeout_resolve(Some(Duration::from_secs(8)))
            .timeout_connect(Some(Duration::from_secs(8)))
            .timeout_recv_response(Some(Duration::from_secs(15)))
            .timeout_per_read(Some(Duration::from_secs(2)))
            .user_agent(concat!(
                "MSX-Studio-MediaLibrary/",
                env!("CARGO_PKG_VERSION")
            ))
            .build()
            .new_agent();
        Ok(Self {
            agent,
            last_request: None,
        })
    }

    /// Fetches exactly six directory listings; does not recurse or fetch media.
    pub fn fetch_catalog(
        &mut self,
        cancel: &CancellationToken,
        mut progress: impl FnMut(NetworkProgress),
    ) -> Result<Catalog> {
        let mut catalog = Catalog::default();
        for (index, source) in CatalogSource::ALL.into_iter().enumerate() {
            let mut event = NetworkProgress {
                phase: NetworkPhase::Catalog,
                filename: source.directory_url().into(),
                received: 0,
                total: None,
                completed: index,
                total_items: CatalogSource::ALL.len(),
            };
            progress(event.clone());
            let bytes = self.get(
                source.directory_url(),
                MAX_LISTING_BYTES,
                cancel,
                |received, total| {
                    event.received = received;
                    event.total = total;
                    progress(event.clone());
                },
            )?;
            cancel.check()?;
            let text = std::str::from_utf8(&bytes).map_err(|_| {
                LibraryError::new(ErrorKind::InvalidSource, "Catalog response is not UTF-8")
            })?;
            catalog.entries.extend(parse_listing(source, text)?);
            event.completed = index + 1;
            progress(event);
        }
        Ok(catalog)
    }

    /// Downloads this entry only. URLs are regenerated from a fixed source and
    /// one validated filename, rather than trusting mutable listing metadata.
    pub fn download(
        &mut self,
        entry: &CatalogEntry,
        cancel: &CancellationToken,
        mut progress: impl FnMut(NetworkProgress),
    ) -> Result<DownloadedArchive> {
        cancel.check()?;
        let url = entry.download_url()?;
        let mut event = NetworkProgress {
            phase: NetworkPhase::Download,
            filename: entry.filename.clone(),
            received: 0,
            total: None,
            completed: 0,
            total_items: 1,
        };
        progress(event.clone());
        let bytes = self.get(&url, MAX_DOWNLOAD_BYTES, cancel, |received, total| {
            event.received = received;
            event.total = total;
            progress(event.clone());
        })?;
        cancel.check()?;
        if bytes.is_empty() {
            return Err(LibraryError::new(
                ErrorKind::InvalidMedia,
                "Downloaded media is empty",
            ));
        }
        event.completed = 1;
        progress(event);
        Ok(DownloadedArchive {
            filename: entry.filename.clone(),
            source_url: url,
            bytes,
        })
    }

    fn get(
        &mut self,
        url: &str,
        limit: usize,
        cancel: &CancellationToken,
        mut progress: impl FnMut(u64, Option<u64>),
    ) -> Result<Vec<u8>> {
        self.wait_turn(cancel)?;
        self.last_request = Some(Instant::now());
        let response = self
            .agent
            .get(url)
            .header("Accept-Encoding", "identity")
            .call();
        cancel.check()?;
        let mut response = response.map_err(|error| {
            LibraryError::new(
                ErrorKind::Network,
                format!("Request failed for {url}: {error}"),
            )
        })?;
        // A redirect is an error even when its destination is on the same host.
        // The next request may only originate in the fixed source allowlist.
        if response.status().as_u16() != 200 {
            return Err(LibraryError::new(
                ErrorKind::Network,
                format!(
                    "Server returned HTTP {} for {url}",
                    response.status().as_u16()
                ),
            ));
        }
        if response
            .headers()
            .get("content-encoding")
            .is_some_and(|value| value.as_bytes() != b"identity")
        {
            return Err(LibraryError::new(
                ErrorKind::InvalidSource,
                "Unexpected compressed HTTP response",
            ));
        }
        let length = response
            .headers()
            .get("content-length")
            .map(|header| {
                header
                    .to_str()
                    .ok()
                    .and_then(|s| s.parse::<u64>().ok())
                    .ok_or_else(|| {
                        LibraryError::new(ErrorKind::Network, "Invalid HTTP Content-Length")
                    })
            })
            .transpose()?;
        progress(0, length);
        read_bounded(
            response.body_mut().as_reader(),
            limit,
            length,
            cancel,
            &mut progress,
        )
    }

    fn wait_turn(&self, cancel: &CancellationToken) -> Result<()> {
        loop {
            cancel.check()?;
            let remaining = self
                .last_request
                .and_then(|at| REQUEST_GAP.checked_sub(at.elapsed()));
            let Some(remaining) = remaining else {
                return Ok(());
            };
            std::thread::sleep(remaining.min(Duration::from_millis(25)));
        }
    }
}

fn read_bounded(
    mut reader: impl Read,
    limit: usize,
    expected: Option<u64>,
    cancel: &CancellationToken,
    mut progress: impl FnMut(u64, Option<u64>),
) -> Result<Vec<u8>> {
    if expected.is_some_and(|length| length > limit as u64) {
        return Err(LibraryError::new(
            ErrorKind::LimitExceeded,
            format!(
                "Response exceeds {} MiB download limit",
                limit / (1024 * 1024)
            ),
        ));
    }
    let mut bytes = Vec::with_capacity(expected.unwrap_or(0).min(limit as u64) as usize);
    let mut chunk = [0_u8; 16 * 1024];
    loop {
        cancel.check()?;
        let read = reader.read(&mut chunk);
        cancel.check()?;
        let size = read.map_err(|error| {
            LibraryError::new(ErrorKind::Network, format!("Reading download: {error}"))
        })?;
        if size == 0 {
            break;
        }
        if size > limit - bytes.len() {
            return Err(LibraryError::new(
                ErrorKind::LimitExceeded,
                "Response body exceeds the download limit",
            ));
        }
        bytes.extend_from_slice(&chunk[..size]);
        progress(bytes.len() as u64, expected);
    }
    if expected.is_some_and(|length| length != bytes.len() as u64) {
        return Err(LibraryError::new(
            ErrorKind::Network,
            "Response body length does not match Content-Length",
        ));
    }
    cancel.check()?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    #[test]
    fn body_limits_apply_with_or_without_content_length() {
        let cancel = CancellationToken::new();
        for length in [None, Some(8)] {
            assert_eq!(
                read_bounded(Cursor::new([1; 8]), 8, length, &cancel, |_, _| {}).unwrap(),
                [1; 8]
            );
        }
        assert_eq!(
            read_bounded(Cursor::new([1; 9]), 8, None, &cancel, |_, _| {})
                .unwrap_err()
                .kind,
            ErrorKind::LimitExceeded
        );
        assert_eq!(
            read_bounded(Cursor::new([]), 8, Some(9), &cancel, |_, _| {})
                .unwrap_err()
                .kind,
            ErrorKind::LimitExceeded
        );
        assert_eq!(
            read_bounded(Cursor::new([1; 7]), 8, Some(8), &cancel, |_, _| {})
                .unwrap_err()
                .kind,
            ErrorKind::Network
        );
    }
    #[test]
    fn cancellation_between_chunks_discards_partial_download() {
        let cancel = CancellationToken::new();
        let result = read_bounded(
            Cursor::new(vec![0; 32 * 1024]),
            64 * 1024,
            None,
            &cancel,
            |received, _| {
                if received > 0 {
                    cancel.cancel();
                }
            },
        );
        assert!(result.unwrap_err().is_cancelled());
        assert!(cancel.clone().is_cancelled());
    }
    #[test]
    fn rate_limit_wait_is_cancelled_without_starting_another_request() {
        let client = LibraryClient::new().unwrap();
        let cancel = CancellationToken::new();
        cancel.cancel();
        assert!(client.wait_turn(&cancel).unwrap_err().is_cancelled());
    }
    #[test]
    #[ignore = "Explicit live HTTPS catalog check; fetches six listings only, no games or files"]
    fn live_catalog_contains_all_six_sources() {
        let catalog = LibraryClient::new()
            .unwrap()
            .fetch_catalog(&CancellationToken::new(), |_| {})
            .unwrap();
        for source in CatalogSource::ALL {
            let count = catalog
                .entries
                .iter()
                .filter(|entry| entry.source == source)
                .count();
            println!("{}: {count} entries", source.directory_url());
            assert!(count > 0, "Source unexpectedly has no media links");
        }
    }
}
