//! Process-level memory tracking.
//!
//! Provides memory measurement on Windows, Linux, and macOS, a convenience
//! function that logs values as structured events, and a CSV metrics file
//! written by the watchdog timer.
//!
//! The three implementations answer the same three questions with whatever the
//! platform calls them, so `MemorySnapshot` and the CSV format are identical
//! everywhere and the soak test's assertions hold on all three:
//!
//! | | Windows | Linux | macOS |
//! |---|---|---|---|
//! | `rss_bytes` | `WorkingSetSize` | `VmRSS` | `resident_size` |
//! | `peak_rss_bytes` | `PeakWorkingSetSize` | `VmHWM` | `resident_size_peak` |
//! | `private_bytes` | `PrivateUsage` | `Private_Clean` + `Private_Dirty` | `phys_footprint` |
//!
//! The numbers are close cousins rather than the same quantity, so compare
//! them within one OS and not across. What every column does share is the
//! property the tests depend on: parking a decoded frame makes it go up.
//!
//! The metrics file exists because release builds compile out `debug!` and
//! `info!` (`release_max_level_warn`); the CSV and the budget `warn!` both
//! survive that filter.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use tracing::warn;

#[cfg(any(target_os = "linux", test))]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use self::linux::snapshot;
#[cfg(target_os = "macos")]
pub use self::macos::snapshot;
#[cfg(windows)]
pub use self::windows::snapshot;

/// Size at which the metrics file is rotated, roughly 145 days of samples at
/// the watchdog cadence.
const METRICS_MAX_BYTES: u64 = 1024 * 1024;

/// Column header written when a metrics file is created.
const METRICS_HEADER: &str = "unix_ts,rss_bytes,peak_rss_bytes,private_bytes\n";

/// File name of the metrics CSV inside the metrics directory.
const METRICS_FILE_NAME: &str = "memory-metrics.csv";

/// Snapshot of process memory counters.
pub struct MemorySnapshot {
    /// Current resident set size (working set) in bytes.
    pub rss_bytes: u64,
    /// Peak RSS observed since process start, in bytes.
    pub peak_rss_bytes: u64,
    /// Memory this process does not share with any other, in bytes.
    ///
    /// Windows "Private Bytes", the sum of the private mappings on Linux, and
    /// the phys-footprint ledger on macOS. See the module docs for the exact
    /// counter per platform.
    pub private_bytes: u64,
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn snapshot() -> Option<MemorySnapshot> {
    None
}

/// Bytes as mebibytes, which is the only unit this crate reports memory in.
#[expect(
    clippy::cast_precision_loss,
    reason = "the one place a byte count becomes a float"
)]
pub(crate) fn mib(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

/// The same for a counter that can be negative.
#[expect(
    clippy::cast_precision_loss,
    reason = "the one place a signed byte count becomes a float"
)]
pub(crate) fn mib_signed(bytes: i64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

/// Log the current process memory at `debug` level with structured fields.
///
/// The `context` parameter describes the checkpoint (e.g. "after wgpu init").
///
/// The level check comes first because `debug!` compiling out does not compile
/// out the measurement behind it, and on Linux each call walks the page tables
/// through `/proc/self/smaps_rollup`. `enabled!` folds to a constant when the
/// level is compiled out (`release_max_level_warn`), so release builds drop the
/// whole body.
pub fn log_memory_usage(context: &str) {
    if !tracing::enabled!(tracing::Level::DEBUG) {
        return;
    }
    if let Some(snap) = snapshot() {
        let rss_mb = mib(snap.rss_bytes);
        let peak_rss_mb = mib(snap.peak_rss_bytes);
        let private_mb = mib(snap.private_bytes);
        tracing::debug!(
            context,
            rss_mb = format_args!("{rss_mb:.1}"),
            peak_rss_mb = format_args!("{peak_rss_mb:.1}"),
            private_mb = format_args!("{private_mb:.1}"),
            "memory usage"
        );
    }
}

/// The memory metrics CSV, in the folder [`sunlit_platform::user_state::metrics_dir`]
/// resolves.
fn metrics_path() -> Option<PathBuf> {
    Some(sunlit_platform::user_state::metrics_dir()?.join(METRICS_FILE_NAME))
}

/// Seconds since the Unix epoch, or 0 if the clock is before it.
fn unix_timestamp() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Format one CSV data line for a snapshot, including the trailing newline.
fn format_metrics_line(unix_ts: u64, snap: &MemorySnapshot) -> String {
    format!(
        "{unix_ts},{},{},{}\n",
        snap.rss_bytes, snap.peak_rss_bytes, snap.private_bytes
    )
}

/// Append one sample to the metrics CSV at `path`, rotating to `.csv.old`
/// first if the file has grown past `max_bytes`.
///
/// Errors are logged and never propagated: telemetry must not take the app
/// down.
fn append_sample_to(path: &Path, snap: &MemorySnapshot, max_bytes: u64) {
    if let Some(parent) = path.parent()
        && let Err(e) = fs::create_dir_all(parent)
    {
        warn!(path = %parent.display(), error = %e, "could not create metrics directory");
        return;
    }

    if file_len(path) > max_bytes {
        let rotated = path.with_extension("csv.old");
        if let Err(e) = fs::rename(path, &rotated) {
            warn!(path = %path.display(), error = %e, "could not rotate metrics file");
        }
    }

    let needs_header = file_len(path) == 0;
    let mut file = match fs::OpenOptions::new().create(true).append(true).open(path) {
        Ok(f) => f,
        Err(e) => {
            warn!(path = %path.display(), error = %e, "could not open metrics file");
            return;
        }
    };

    let mut contents = String::new();
    if needs_header {
        contents.push_str(METRICS_HEADER);
    }
    contents.push_str(&format_metrics_line(unix_timestamp(), snap));

    if let Err(e) = file.write_all(contents.as_bytes()) {
        warn!(path = %path.display(), error = %e, "could not write metrics sample");
    }
}

/// Size of `path` in bytes, or 0 if it cannot be read.
fn file_len(path: &Path) -> u64 {
    fs::metadata(path).map_or(0, |m| m.len())
}

/// Append one sample to the metrics CSV at `path`.
fn append_metrics_sample(path: &Path, snap: &MemorySnapshot) {
    append_sample_to(path, snap, METRICS_MAX_BYTES);
}

/// Take a sample, write it to the metrics file, and warn when private memory
/// exceeds `budget` bytes, which is the one for `texture_resolution`.
///
/// Called from the engine's metrics schedule (once at startup, then every ten
/// minutes). Does nothing on platforms without a memory snapshot
/// implementation.
pub(crate) fn record_metrics_sample(texture_resolution: u32, budget: u64) {
    let Some(snap) = snapshot() else {
        return;
    };

    if let Some(path) = metrics_path() {
        append_metrics_sample(&path, &snap);
    }

    if snap.private_bytes > budget {
        warn!(
            private_bytes = snap.private_bytes,
            budget_bytes = budget,
            texture_resolution,
            rss_bytes = snap.rss_bytes,
            "memory budget exceeded"
        );
    }
}

#[cfg(test)]
mod tests;
