//! Where the process's memory actually is, expected next to measured.
//!
//! [`MemoryReport`] is six short sections: the process counters, the decoded
//! pixel buffers and the downloaded cloud images alive in the process, wgpu's
//! own internal counters, the backend allocator's live allocations, and the
//! table of what the renderer believes it owns. The point is the last two side
//! by side: the day the columns disagree is the day there is a leak.
//!
//! The report is short on purpose. Everything below `REPORT_FLOOR_BYTES` is
//! rolled into one line, and only the `TOP_N` largest allocation groups are
//! listed, because a report nobody reads is telemetry rather than a tool.
//!
//! Only the section names are a contract. The numbers, their order within a
//! line, and the row layout are free to change; nothing parses this, unlike the
//! single `query-memory` line the e2e suite reads.
//!
//! Two of the six sections can be absent, and say so rather than vanishing.
//! `Device::generate_allocator_report` is implemented for D3D12 and Vulkan and
//! returns `None` everywhere else, so Metal has no allocation section; the
//! process snapshot is absent only on a platform `memory::snapshot` does not
//! cover. The counters read zero on a backend that does not maintain them,
//! which is a number rather than an absence, so that section is always printed:
//! in wgpu 28 the byte counters are kept by D3D12 and Vulkan and not by Metal,
//! the object counts by D3D12 and Metal, the buffer count by Vulkan, whose
//! texture count only ever goes down, and the allocation count by none.

use std::collections::BTreeMap;
use std::fmt;

use crate::assets::cloud_source::{self, DownloadCount};
use crate::assets::texture_loader::{self, DecodedCount};
use crate::memory::{mib, mib_signed};

/// Allocations and textures below this are rolled up rather than listed.
const REPORT_FLOOR_BYTES: u64 = 1024 * 1024;

/// How many allocation groups are listed before the rest are rolled up.
const TOP_N: usize = 10;

/// The three process counters, as [`crate::memory::snapshot`] reports them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessSection {
    pub rss_bytes: u64,
    pub peak_rss_bytes: u64,
    pub private_bytes: u64,
}

/// wgpu's own running totals, in bytes and objects.
///
/// Signed because `wgpu::InternalCounter` is: it counts up on create and down
/// on destroy, and a backend that only implements one half would go negative
/// rather than wrap.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CounterSection {
    pub texture_bytes: i64,
    pub buffer_bytes: i64,
    pub allocations: i64,
    /// Live texture objects.
    pub textures: i64,
    /// Live buffer objects.
    pub buffers: i64,
}

/// Live allocations sharing one label, which is how the report names a texture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AllocationGroup {
    pub label: String,
    pub count: usize,
    pub bytes: u64,
}

/// What the backend allocator holds, reduced to two totals and the top groups.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AllocatorSection {
    pub total_allocated_bytes: u64,
    pub total_reserved_bytes: u64,
    pub blocks: usize,
    /// The `TOP_N` largest groups of at least `REPORT_FLOOR_BYTES`.
    pub top: Vec<AllocationGroup>,
    /// Allocations the two rules above left out.
    pub rolled_up_count: usize,
    pub rolled_up_bytes: u64,
}

/// One texture the renderer knows it owns, and what it should cost.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpectedTexture {
    pub label: String,
    pub width: u32,
    pub height: u32,
    /// Array layers: six for a cube, one for everything else.
    pub layers: u32,
    pub format: wgpu::TextureFormat,
    pub mip_levels: u32,
    pub sample_count: u32,
}

impl ExpectedTexture {
    /// Bytes this texture occupies: every layer, every mip level, every sample.
    pub fn bytes(&self) -> u64 {
        texture_bytes(
            self.width,
            self.height,
            self.format,
            self.mip_levels,
            self.sample_count,
        ) * u64::from(self.layers.max(1))
    }
}

/// Bytes one layer of a texture of this shape occupies, mip chain and samples
/// included.
///
/// A block-compressed format costs its whole blocks, so a level narrower than
/// a block still takes one. A format with no fixed block size contributes
/// nothing rather than a guess; every one this renderer uses has one.
fn texture_bytes(
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    mip_levels: u32,
    sample_count: u32,
) -> u64 {
    let Some(bytes_per_block) = format.block_copy_size(None).map(u64::from) else {
        return 0;
    };
    let (block_width, block_height) = format.block_dimensions();
    let mut total = 0u64;
    for level in 0..mip_levels {
        let w = (width >> level).max(1).div_ceil(block_width);
        let h = (height >> level).max(1).div_ceil(block_height);
        total += u64::from(w) * u64::from(h) * bytes_per_block;
    }
    total * u64::from(sample_count.max(1))
}

/// The whole report.
pub struct MemoryReport {
    /// The adapter slug from `wgpu_init::adapter_key`, which is what says
    /// whether the GPU bytes below overlap the process's private bytes: they do
    /// on a software rasterizer, and mostly do not on a real GPU.
    pub adapter: String,
    pub process: Option<ProcessSection>,
    /// The decoded pixel buffers alive when the report was taken.
    pub decoded: DecodedCount,
    /// The downloaded cloud images alive when the report was taken.
    pub downloads: DownloadCount,
    pub counters: CounterSection,
    pub allocator: Option<AllocatorSection>,
    /// Every texture the renderer owns, including ones under the floor. The
    /// total is over all of them; only the ones at or above the floor are
    /// listed.
    pub expected: Vec<ExpectedTexture>,
}

impl MemoryReport {
    /// Sum of the expected table, including rows too small to be listed.
    pub fn expected_bytes(&self) -> u64 {
        self.expected.iter().map(ExpectedTexture::bytes).sum()
    }
}

/// Assemble a report from a device, the adapter that opened it, and what the
/// caller believes it owns.
///
/// Both wgpu queries are cheap but not free: the allocator report walks every
/// live allocation behind the allocator's own lock. This runs on demand, on the
/// thread that owns the device, between frames.
pub(crate) fn collect(
    device: &wgpu::Device,
    adapter: &str,
    expected: Vec<ExpectedTexture>,
) -> MemoryReport {
    let counters = device.get_internal_counters();
    let counter = |value: isize| i64::try_from(value).unwrap_or(i64::MAX);
    MemoryReport {
        adapter: adapter.to_owned(),
        process: crate::memory::snapshot().map(|snap| ProcessSection {
            rss_bytes: snap.rss_bytes,
            peak_rss_bytes: snap.peak_rss_bytes,
            private_bytes: snap.private_bytes,
        }),
        decoded: texture_loader::decoded_pixels(),
        downloads: cloud_source::downloads(),
        counters: CounterSection {
            texture_bytes: counter(counters.hal.texture_memory.read()),
            buffer_bytes: counter(counters.hal.buffer_memory.read()),
            allocations: counter(counters.hal.memory_allocations.read()),
            textures: counter(counters.hal.textures.read()),
            buffers: counter(counters.hal.buffers.read()),
        },
        allocator: device
            .generate_allocator_report()
            .as_ref()
            .map(summarize_allocator),
        expected,
    }
}

/// Reduce a wgpu allocator report to two totals, the top groups, and a rollup.
///
/// The grouping is [`group_allocations`]; the three figures replaced here are
/// the allocator's own answer rather than a sum of what it happened to list,
/// and the difference between the two totals is the pool slack.
fn summarize_allocator(report: &wgpu::AllocatorReport) -> AllocatorSection {
    let mut section = group_allocations(
        report
            .allocations
            .iter()
            .map(|allocation| (allocation.name.as_str(), allocation.size)),
    );
    section.total_allocated_bytes = report.total_allocated_bytes;
    section.total_reserved_bytes = report.total_reserved_bytes;
    section.blocks = report.blocks.len();
    section
}

/// Group live allocations by label, keep the top few, roll the rest up.
///
/// Aggregation is by label, so the several allocations one mipmapped texture
/// might be split into read as one row naming that texture. An allocation wgpu
/// did not name is grouped under a single placeholder rather than being
/// dropped: unnamed bytes are still bytes, and a report that hid them would
/// understate the total it prints one line above.
///
/// Takes pairs rather than wgpu's own `AllocationReport`, which wgpu does not
/// re-export and a test therefore cannot build. Both totals come out as the sum
/// of what was passed in and `blocks` as zero, since nothing here knows about
/// the pool behind the allocations; [`summarize_allocator`] replaces all three.
fn group_allocations<'a>(
    allocations: impl IntoIterator<Item = (&'a str, u64)>,
) -> AllocatorSection {
    let mut groups: BTreeMap<&str, AllocationGroup> = BTreeMap::new();
    for (name, size) in allocations {
        let label = if name.is_empty() { "(unnamed)" } else { name };
        let entry = groups.entry(label).or_insert_with(|| AllocationGroup {
            label: label.to_owned(),
            count: 0,
            bytes: 0,
        });
        entry.count += 1;
        entry.bytes += size;
    }

    let mut groups: Vec<AllocationGroup> = groups.into_values().collect();
    // Largest first, and by label where two groups tie, so the same set of
    // allocations always produces the same report.
    groups.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.label.cmp(&b.label)));

    let listed = groups
        .iter()
        .take(TOP_N)
        .take_while(|group| group.bytes >= REPORT_FLOOR_BYTES)
        .count();
    let rolled_up = &groups[listed..];
    let total: u64 = groups.iter().map(|group| group.bytes).sum();

    AllocatorSection {
        total_allocated_bytes: total,
        total_reserved_bytes: total,
        blocks: 0,
        rolled_up_count: rolled_up.iter().map(|group| group.count).sum(),
        rolled_up_bytes: rolled_up.iter().map(|group| group.bytes).sum(),
        top: groups.iter().take(listed).cloned().collect(),
    }
}

impl fmt::Display for MemoryReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "memory report (adapter {})", self.adapter)?;

        match &self.process {
            Some(p) => writeln!(
                f,
                "process: rss {:.1} MiB, peak rss {:.1} MiB, private {:.1} MiB",
                mib(p.rss_bytes),
                mib(p.peak_rss_bytes),
                mib(p.private_bytes)
            )?,
            None => writeln!(f, "process: not measurable on this platform")?,
        }

        writeln!(
            f,
            "decoded pixels: {} frames alive, {:.1} MiB, {} decoded since start",
            self.decoded.frames,
            mib(self.decoded.bytes),
            self.decoded.made
        )?;

        writeln!(
            f,
            "cloud downloads: {} alive, {:.1} MiB, {} since start",
            self.downloads.buffers,
            mib(self.downloads.bytes),
            self.downloads.made
        )?;

        writeln!(
            f,
            "wgpu counters: textures {:.1} MiB in {}, buffers {:.1} MiB in {}, {} allocations",
            mib_signed(self.counters.texture_bytes),
            self.counters.textures,
            mib_signed(self.counters.buffer_bytes),
            self.counters.buffers,
            self.counters.allocations
        )?;

        match &self.allocator {
            Some(a) => {
                writeln!(
                    f,
                    "gpu allocations: {:.1} MiB in use, {:.1} MiB reserved, {} blocks",
                    mib(a.total_allocated_bytes),
                    mib(a.total_reserved_bytes),
                    a.blocks
                )?;
                for group in &a.top {
                    writeln!(
                        f,
                        "  {} x{}: {:.1} MiB",
                        group.label,
                        group.count,
                        mib(group.bytes)
                    )?;
                }
                writeln!(
                    f,
                    "  rest x{}: {:.1} MiB",
                    a.rolled_up_count,
                    mib(a.rolled_up_bytes)
                )?;
            }
            None => writeln!(
                f,
                "gpu allocations: no allocator report on this backend ({})",
                self.adapter
            )?,
        }

        // The measured half of the comparison is the point of the section, so
        // it goes on the same line; a backend with no texture counter reports
        // zero, which as a comparison would read as a disagreement rather than
        // an absence, so it is left off instead.
        let against = if self.counters.texture_bytes == 0 {
            String::new()
        } else {
            format!(
                ", against {:.1} MiB measured",
                mib_signed(self.counters.texture_bytes)
            )
        };
        writeln!(
            f,
            "expected: {:.1} MiB in {} textures{against}; \
             rows under {:.0} MiB are omitted",
            mib(self.expected_bytes()),
            self.expected.len(),
            mib(REPORT_FLOOR_BYTES)
        )?;
        for texture in &self.expected {
            let bytes = texture.bytes();
            if bytes < REPORT_FLOOR_BYTES {
                continue;
            }
            writeln!(
                f,
                "  {} {}x{} {:?} mips {} samples {}: {:.1} MiB",
                texture.label,
                texture.width,
                texture.height,
                texture.format,
                texture.mip_levels,
                texture.sample_count,
                mib(bytes)
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
