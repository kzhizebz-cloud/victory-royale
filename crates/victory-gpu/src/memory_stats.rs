//! Diagnostics for host allocations reproducing console resource memory.
//! Owners hold a byte-count guard so queued work and retired resources stay
//! counted until their last owner actually drops. These are selected logical
//! allocations, not process commit or the driver's total memory consumption.

use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) static RESOURCE_BACKING: Counter = Counter::new();
pub(crate) static BUFFER_SHADOWS: Counter = Counter::new();
pub(crate) static TEXTURE_STAGING: Counter = Counter::new();

pub(crate) struct Counter {
    bytes: AtomicU64,
    peak: AtomicU64,
    count: AtomicU64,
}

impl Counter {
    const fn new() -> Self {
        Self {
            bytes: AtomicU64::new(0),
            peak: AtomicU64::new(0),
            count: AtomicU64::new(0),
        }
    }

    pub(crate) fn track(&self, bytes: u64) -> Allocation<'_> {
        let total = self.bytes.fetch_add(bytes, Ordering::Relaxed) + bytes;
        self.peak.fetch_max(total, Ordering::Relaxed);
        self.count.fetch_add(1, Ordering::Relaxed);
        Allocation {
            counter: self,
            bytes,
        }
    }
}

pub(crate) struct Allocation<'a> {
    counter: &'a Counter,
    bytes: u64,
}

impl Drop for Allocation<'_> {
    fn drop(&mut self) {
        self.counter.bytes.fetch_sub(self.bytes, Ordering::Relaxed);
        self.counter.count.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Fields are individual relaxed samples; they need not describe the same
/// instant while other threads allocate or release memory.
pub(crate) fn log() {
    for (category, counter) in [
        ("resource_backing", &RESOURCE_BACKING),
        ("buffer_shadows", &BUFFER_SHADOWS),
        ("texture_staging", &TEXTURE_STAGING),
    ] {
        tracing::info!(
            category,
            live_bytes = counter.bytes.load(Ordering::Relaxed),
            peak_bytes = counter.peak.load(Ordering::Relaxed),
            live_allocations = counter.count.load(Ordering::Relaxed),
            "tracked resource memory"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allocations_remain_counted_until_the_last_owner_drops() {
        let counter = Counter::new();
        let allocation = std::sync::Arc::new(counter.track(4096));
        let queued = allocation.clone();
        drop(allocation);
        assert_eq!(counter.bytes.load(Ordering::Relaxed), 4096);
        assert_eq!(counter.count.load(Ordering::Relaxed), 1);
        drop(queued);
        assert_eq!(counter.bytes.load(Ordering::Relaxed), 0);
        assert_eq!(counter.count.load(Ordering::Relaxed), 0);
        assert_eq!(counter.peak.load(Ordering::Relaxed), 4096);
    }

    #[test]
    fn concurrent_allocations_preserve_totals_and_peak_after_release() {
        let counter = Counter::new();
        let held = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                let counter = &counter;
                let held = &held;
                scope.spawn(move || {
                    let allocation = counter.track(1024);
                    held.wait();
                    drop(allocation);
                });
            }
        });
        assert_eq!(counter.bytes.load(Ordering::Relaxed), 0);
        assert_eq!(counter.count.load(Ordering::Relaxed), 0);
        assert_eq!(counter.peak.load(Ordering::Relaxed), 8192);
    }
}
