//! Ordered host media choices. Hardware and filesystem transactions stay outside.
use std::path::{Path, PathBuf};

pub const MAX_DISK_QUEUE: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskQueueEntry {
    pub path: PathBuf,
    /// Accepted host intent: copies can remain writable when cycled back to.
    pub writable: bool,
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiskQueueSnapshot {
    pub entries: Vec<DiskQueueEntry>,
    /// None means the mounted disk is outside the queue, or no disk is mounted.
    pub active_index: Option<usize>,
}
#[derive(Default)]
pub(crate) struct DiskQueue {
    state: DiskQueueSnapshot,
}
pub(crate) fn same_path(left: &Path, right: &Path) -> bool {
    if cfg!(windows) {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    } else {
        left == right
    }
}
impl DiskQueue {
    pub fn snapshot(&self) -> DiskQueueSnapshot {
        self.state.clone()
    }
    pub fn entries(&self) -> &[DiskQueueEntry] {
        &self.state.entries
    }
    pub fn replace(
        &mut self,
        entries: Vec<DiskQueueEntry>,
        mounted: Option<&Path>,
        writable: bool,
    ) {
        self.state.entries = entries;
        self.observe(mounted, writable);
    }
    pub fn observe(&mut self, mounted: Option<&Path>, writable: bool) {
        self.state.active_index = mounted.and_then(|path| {
            self.state
                .entries
                .iter()
                .position(|entry| same_path(&entry.path, path))
        });
        if let Some(index) = self.state.active_index {
            self.state.entries[index].writable = writable;
        }
    }
    pub fn imported(&mut self, source: &Path, target: DiskQueueEntry) {
        if let Some(index) = self
            .state
            .entries
            .iter()
            .position(|entry| same_path(&entry.path, source))
        {
            self.state.entries[index] = target;
            self.state.active_index = Some(index);
        }
    }
    pub fn candidate(&self, delta: i8) -> Result<DiskQueueEntry, String> {
        if ![-1, 1].contains(&delta) {
            return Err("Disk cycling direction must be -1 or +1".into());
        }
        let count = self.state.entries.len();
        if count == 0 {
            return Err("Add disks to the disk queue before cycling".into());
        }
        let index = match (self.state.active_index, delta) {
            (Some(index), 1) => (index + 1) % count,
            (Some(index), _) => (index + count - 1) % count,
            (None, 1) => 0,
            (None, _) => count - 1,
        };
        Ok(self.state.entries[index].clone())
    }
}
