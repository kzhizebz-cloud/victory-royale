//! Diagnostics for host allocations reproducing console resource memory.
//! Owners hold a byte-count guard so queued work and retired resources stay
//! counted until their last owner actually drops. These are selected logical
//! allocations, not process commit or the driver's total memory consumption.

use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) static RESOURCE_BACKING: Counter = Counter::new();
pub(crate) static BUFFER_SHADOWS: Counter = Counter::new();
pub(crate) static TEXTURE_STAGING: Counter = Counter::new();
static TEXTURE_TARGETS: Counter = Counter::new();
static TEXTURE_SAMPLED: Counter = Counter::new();
pub(crate) static PLACED_TEXTURES: Counter = Counter::new();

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

impl Allocation<'_> {
    pub(crate) fn bytes(&self) -> u64 {
        self.bytes
    }
}

impl Drop for Allocation<'_> {
    fn drop(&mut self) {
        self.counter.bytes.fetch_sub(self.bytes, Ordering::Relaxed);
        self.counter.count.fetch_sub(1, Ordering::Relaxed);
    }
}

/// The allocation size is adapter-specific and includes its alignment and
/// texture overhead. It is not the resource's current residency.
pub(crate) fn track_texture(
    device: &windows::Win32::Graphics::Direct3D12::ID3D12Device,
    texture: &windows::Win32::Graphics::Direct3D12::ID3D12Resource,
) -> Option<Allocation<'static>> {
    // SAFETY: the resource is live and the one-element description is valid
    // for the device that created it. Node mask 0 queries its default node.
    let (desc, size) = unsafe {
        let desc = texture.GetDesc();
        let size = device.GetResourceAllocationInfo(0, &[desc]).SizeInBytes;
        (desc, size)
    };
    if size == u64::MAX {
        static FAILED: std::sync::Once = std::sync::Once::new();
        FAILED.call_once(|| tracing::warn!("texture allocation size unavailable; not counted"));
        return None;
    }
    let counter = if gpu_writable(desc.Flags) {
        &TEXTURE_TARGETS
    } else {
        &TEXTURE_SAMPLED
    };
    Some(counter.track(size))
}

fn gpu_writable(flags: windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_FLAGS) -> bool {
    use windows::Win32::Graphics::Direct3D12::*;
    (flags
        & (D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET
            | D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL
            | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS))
        .0
        != 0
}

/// Query the adapter actually used by the host. Unsupported telemetry is
/// omitted; it must not be presented as a zero-byte reading.
fn log_video_memory() {
    use windows::Win32::Graphics::Dxgi::*;
    let Some(host) = crate::host::host() else {
        return;
    };
    // SAFETY: read-only DXGI queries on the live host adapter and device.
    let adapter = unsafe {
        CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)).and_then(|factory| {
            factory.EnumAdapterByLuid::<IDXGIAdapter3>(host.device.GetAdapterLuid())
        })
    };
    let Ok(adapter) = adapter else { return };
    // SAFETY: a plain query on a live device.
    let nodes = unsafe { host.device.GetNodeCount() };
    for node in 0..nodes {
        for (segment, group) in [
            ("local", DXGI_MEMORY_SEGMENT_GROUP_LOCAL),
            ("non_local", DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL),
        ] {
            let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            // SAFETY: writable output for this live adapter/node query.
            if unsafe { adapter.QueryVideoMemoryInfo(node, group, &mut info) }.is_ok() {
                tracing::info!(
                    node,
                    segment,
                    current_usage = info.CurrentUsage,
                    budget = info.Budget,
                    current_reservation = info.CurrentReservation,
                    available_for_reservation = info.AvailableForReservation,
                    "host video memory"
                );
            }
        }
    }
}

/// Fields are individual relaxed samples; they need not describe the same
/// instant while other threads allocate or release memory.
pub(crate) fn log() {
    for (category, counter) in [
        ("resource_backing", &RESOURCE_BACKING),
        ("buffer_shadows", &BUFFER_SHADOWS),
        ("texture_staging", &TEXTURE_STAGING),
        ("texture_targets", &TEXTURE_TARGETS),
        ("texture_sampled", &TEXTURE_SAMPLED),
        // A subset of the texture categories above, not an additional cost.
        ("texture_placed_views", &PLACED_TEXTURES),
    ] {
        tracing::info!(
            category,
            live_bytes = counter.bytes.load(Ordering::Relaxed),
            peak_bytes = counter.peak.load(Ordering::Relaxed),
            live_allocations = counter.count.load(Ordering::Relaxed),
            "tracked resource memory"
        );
    }
    log_video_memory();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampled_and_writable_texture_allocations_are_measured_on_the_host() {
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::Win32::Graphics::Dxgi::Common::*;
        let Some(host) = crate::host::host() else {
            eprintln!("skipped texture allocation measurement: no D3D12 device");
            return;
        };
        for flag in [
            D3D12_RESOURCE_FLAG_NONE,
            D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ] {
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: 4,
                Height: 4,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: if flag == D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL {
                    DXGI_FORMAT_D32_FLOAT
                } else {
                    DXGI_FORMAT_R8G8B8A8_UNORM
                },
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Flags: flag,
                ..Default::default()
            };
            let heap = D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_DEFAULT,
                ..Default::default()
            };
            let mut texture = None;
            // SAFETY: plain creation from a live description and output slot.
            unsafe {
                host.device.CreateCommittedResource(
                    &heap,
                    D3D12_HEAP_FLAG_NONE,
                    &desc,
                    D3D12_RESOURCE_STATE_COMMON,
                    None,
                    &mut texture,
                )
            }
            .expect("synthetic texture");
            let texture = texture.expect("created texture");
            let allocation = track_texture(&host.device, &texture).expect("allocation size");
            assert!(allocation.bytes >= 4 * 4 * 4);
            assert_ne!(allocation.bytes, u64::MAX);
            let category = if flag == D3D12_RESOURCE_FLAG_NONE {
                &TEXTURE_SAMPLED
            } else {
                &TEXTURE_TARGETS
            };
            assert!(std::ptr::eq(allocation.counter, category));
        }
    }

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
