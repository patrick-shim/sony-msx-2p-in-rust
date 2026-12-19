//! Only the Library scanner and installer populate these indexes. No directory
//! walks, filename guesses, or disk access run during a workbench redraw.
use msx_media_library::{CatalogRelease, InstalledSet, MachineGeneration, MediaKind};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

type ReleaseKey = (MachineGeneration, MediaKind, Vec<String>);
fn release_key(release: &CatalogRelease) -> Option<ReleaseKey> {
    let first = release.entries.first()?;
    let mut urls = release
        .entries
        .iter()
        .map(|entry| entry.download_url())
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    urls.sort();
    Some((first.source.machine, first.source.kind, urls))
}
pub(super) fn same_release(left: &CatalogRelease, right: &CatalogRelease) -> bool {
    release_key(left).is_some_and(|key| Some(key) == release_key(right))
}

#[derive(Default)]
pub(super) struct LocalIndex {
    releases: BTreeMap<ReleaseKey, usize>,
    paths: BTreeMap<PathBuf, usize>,
}

impl LocalIndex {
    pub fn new(installed: &[InstalledSet]) -> Self {
        let mut index = Self::default();
        for (position, set) in installed.iter().enumerate() {
            for path in &set.paths {
                index.paths.insert(path.clone(), position);
            }
            if !set.source_urls.is_empty() {
                let mut urls = set.source_urls.clone();
                urls.sort();
                index
                    .releases
                    .insert((set.generation, set.kind, urls), position);
            }
        }
        index
    }

    pub fn find(&self, release: &CatalogRelease) -> Option<usize> {
        self.releases.get(&release_key(release)?).copied()
    }

    pub fn find_path(&self, path: &Path) -> Option<usize> {
        self.paths.get(path).copied()
    }
}
