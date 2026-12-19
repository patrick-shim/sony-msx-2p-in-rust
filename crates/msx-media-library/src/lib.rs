//! Host-only catalog browsing and selected-media installation.
//!
//! The emulator core has no dependency on networking or archive handling.
#![forbid(unsafe_code)]

pub mod archive;
pub mod catalog;
pub mod catalog_cache;
pub mod install;
mod naming;
pub mod network;
pub mod source;
mod types;

pub use archive::{InstallContext, PreparedInstall, prepare_install};
pub use catalog::{Catalog, CatalogEntry, CatalogRelease, DiskNumber, GameGroup, Language};
pub use catalog_cache::{CatalogLoadMode, CatalogOrigin, CatalogSnapshot, load_catalog};
pub use install::{
    InstalledScan, InstalledSet, install_project, list_installed, scan_installed,
    scan_installed_with_cancel, verify_installed,
};
pub use network::{DownloadedArchive, LibraryClient, NetworkPhase, NetworkProgress};
pub use source::CatalogSource;
pub use types::{CancellationToken, ErrorKind, LibraryError, MachineGeneration, MediaKind, Result};
