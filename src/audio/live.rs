//! Optional bounded delivery of already mixed PCM. This nondeterministic host
//! sink cannot modify chip timing, mixer state, diagnostic capture or hashes.
//! Both producer and consumer use try_lock. Storage is allocated once; callbacks
//! never allocate, wait for a mutex, access the machine, or perform filesystem I/O.
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueueError;
impl std::fmt::Display for QueueError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("live PCM capacity must be 1..1048576 samples")
    }
}
impl std::error::Error for QueueError {}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueueMetrics {
    pub capacity: usize,
    pub queued: usize,
    pub produced: u64,
    pub consumed: u64,
    pub dropped: u64,
    pub underrun: u64,
    pub contention: u64,
    pub flushes: u64,
}
#[derive(Debug)]
struct Buffer {
    samples: VecDeque<i16>,
    generation: u64,
}
#[derive(Debug)]
struct Shared {
    buffer: Mutex<Buffer>,
    capacity: usize,
    generation: AtomicU64,
    queued: AtomicUsize,
    produced: AtomicU64,
    consumed: AtomicU64,
    dropped: AtomicU64,
    underrun: AtomicU64,
    contention: AtomicU64,
    flushes: AtomicU64,
}
#[derive(Debug, Clone)]
pub struct PcmQueue {
    shared: Arc<Shared>,
}
impl PcmQueue {
    pub fn new(capacity: usize) -> Result<Self, QueueError> {
        if !(1..=1_048_576).contains(&capacity) {
            return Err(QueueError);
        }
        Ok(Self {
            shared: Arc::new(Shared {
                buffer: Mutex::new(Buffer {
                    samples: VecDeque::with_capacity(capacity),
                    generation: 0,
                }),
                capacity,
                generation: AtomicU64::new(0),
                queued: AtomicUsize::new(0),
                produced: AtomicU64::new(0),
                consumed: AtomicU64::new(0),
                dropped: AtomicU64::new(0),
                underrun: AtomicU64::new(0),
                contention: AtomicU64::new(0),
                flushes: AtomicU64::new(0),
            }),
        })
    }
    fn synchronize(&self, buffer: &mut Buffer) {
        let generation = self.shared.generation.load(Ordering::Acquire);
        if buffer.generation != generation {
            buffer.samples.clear();
            buffer.generation = generation;
            self.shared.queued.store(0, Ordering::Relaxed);
        }
    }
    /// Overflow drops the oldest queued sample, keeping live latency bounded.
    /// A contended producer drops its incoming sample. Neither case blocks.
    pub fn push(&self, sample: i16) -> bool {
        self.shared.produced.fetch_add(1, Ordering::Relaxed);
        let Ok(mut buffer) = self.shared.buffer.try_lock() else {
            self.shared.dropped.fetch_add(1, Ordering::Relaxed);
            self.shared.contention.fetch_add(1, Ordering::Relaxed);
            return false;
        };
        self.synchronize(&mut buffer);
        if buffer.samples.len() == self.shared.capacity {
            buffer.samples.pop_front();
            self.shared.dropped.fetch_add(1, Ordering::Relaxed);
        }
        buffer.samples.push_back(sample);
        self.shared
            .queued
            .store(buffer.samples.len(), Ordering::Relaxed);
        true
    }
    /// Calls the closure exactly once per mono frame, using zero for underruns.
    /// The closure must not call back into this queue or block the audio thread.
    pub fn consume(&self, frames: usize, mut output: impl FnMut(usize, i16)) -> usize {
        let mut consumed = 0;
        if let Ok(mut buffer) = self.shared.buffer.try_lock() {
            self.synchronize(&mut buffer);
            for index in 0..frames {
                let sample = buffer.samples.pop_front();
                consumed += usize::from(sample.is_some());
                output(index, sample.unwrap_or(0));
            }
            self.shared
                .queued
                .store(buffer.samples.len(), Ordering::Relaxed);
        } else {
            self.shared.contention.fetch_add(1, Ordering::Relaxed);
            for index in 0..frames {
                output(index, 0);
            }
        }
        self.shared
            .consumed
            .fetch_add(consumed as u64, Ordering::Relaxed);
        self.shared
            .underrun
            .fetch_add((frames - consumed) as u64, Ordering::Relaxed);
        consumed
    }
    pub fn pull(&self, output: &mut [i16]) -> usize {
        self.consume(output.len(), |index, sample| output[index] = sample)
    }
    /// A generation change invalidates old data even when a callback currently
    /// owns the buffer. Its next producer/consumer access discards that epoch.
    pub fn clear(&self) {
        self.shared.generation.fetch_add(1, Ordering::AcqRel);
        self.shared.flushes.fetch_add(1, Ordering::Relaxed);
        self.shared.queued.store(0, Ordering::Relaxed);
        if let Ok(mut buffer) = self.shared.buffer.try_lock() {
            self.synchronize(&mut buffer);
        }
    }
    pub fn metrics(&self) -> QueueMetrics {
        let shared = &self.shared;
        QueueMetrics {
            capacity: shared.capacity,
            queued: shared.queued.load(Ordering::Relaxed),
            produced: shared.produced.load(Ordering::Relaxed),
            consumed: shared.consumed.load(Ordering::Relaxed),
            dropped: shared.dropped.load(Ordering::Relaxed),
            underrun: shared.underrun.load(Ordering::Relaxed),
            contention: shared.contention.load(Ordering::Relaxed),
            flushes: shared.flushes.load(Ordering::Relaxed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capacity_drop_oldest_underrun_and_shared_flush() {
        assert!(PcmQueue::new(0).is_err());
        let queue = PcmQueue::new(3).unwrap();
        let other = queue.clone();
        for sample in [1, 2, 3, 4] {
            assert!(queue.push(sample));
        }
        let mut out = [-1; 5];
        assert_eq!(other.pull(&mut out), 3);
        assert_eq!(out, [2, 3, 4, 0, 0]);
        let metrics = queue.metrics();
        assert_eq!(
            (
                metrics.produced,
                metrics.consumed,
                metrics.dropped,
                metrics.underrun
            ),
            (4, 3, 1, 2)
        );
        queue.push(9);
        other.clear();
        assert_eq!(queue.pull(&mut out), 0);
        assert_eq!(out, [0; 5]);
    }
    #[test]
    fn contention_never_waits_and_generation_flush_survives_lock_contention() {
        let queue = PcmQueue::new(2).unwrap();
        queue.push(7);
        {
            let _guard = queue.shared.buffer.lock().unwrap();
            assert!(!queue.push(8));
            let mut out = [9; 2];
            assert_eq!(queue.pull(&mut out), 0);
            assert_eq!(out, [0, 0]);
            queue.clear();
        }
        queue.push(10);
        let mut out = [0; 2];
        assert_eq!(queue.pull(&mut out), 1);
        assert_eq!(out, [10, 0]);
        assert_eq!(queue.metrics().contention, 2);
    }
}
