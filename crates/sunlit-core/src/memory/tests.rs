use super::*;
use crate::test_support::ScratchDir;

const MIB: u64 = 1024 * 1024;

/// Build a snapshot with known values for format and rotation tests.
fn sample_snapshot() -> MemorySnapshot {
    MemorySnapshot {
        rss_bytes: 111,
        peak_rss_bytes: 222,
        private_bytes: 333,
    }
}

/// A unique scratch directory for one metrics test.
fn metrics_test_dir(name: &str) -> ScratchDir {
    ScratchDir::new(&format!("metrics_{name}"))
}

#[test]
fn the_metrics_file_is_in_the_metrics_folder() {
    let dir = metrics_test_dir("resolution");
    let _guard = sunlit_platform::user_state::scratch_for_this_thread(dir.path());
    assert_eq!(metrics_path(), Some(dir.join(METRICS_FILE_NAME)));
}

#[test]
fn format_metrics_line_has_four_columns() {
    let line = format_metrics_line(1_700_000_000, &sample_snapshot());
    assert_eq!(line, "1700000000,111,222,333\n");
    assert_eq!(line.trim_end().split(',').count(), 4);
}

#[test]
fn append_writes_header_once_then_data_lines() {
    let dir = metrics_test_dir("append");
    let path = dir.join("memory-metrics.csv");

    append_sample_to(&path, &sample_snapshot(), METRICS_MAX_BYTES);
    append_sample_to(&path, &sample_snapshot(), METRICS_MAX_BYTES);

    let contents = fs::read_to_string(&path).expect("metrics file should exist");
    let lines: Vec<&str> = contents.lines().collect();
    assert_eq!(
        lines.len(),
        3,
        "expected header + 2 samples, got {contents:?}"
    );
    assert_eq!(lines[0], METRICS_HEADER.trim_end());
    for line in &lines[1..] {
        assert_eq!(line.split(',').count(), 4);
        assert!(
            line.ends_with(",111,222,333"),
            "unexpected data line: {line}"
        );
    }
}

#[test]
fn append_creates_missing_parent_directory() {
    let dir = metrics_test_dir("mkdir");
    let path = dir.join("nested").join("memory-metrics.csv");

    append_sample_to(&path, &sample_snapshot(), METRICS_MAX_BYTES);
    assert!(path.exists());
}

#[test]
fn append_rotates_when_file_exceeds_limit() {
    let dir = metrics_test_dir("rotate");
    let path = dir.join("memory-metrics.csv");
    let rotated = dir.join("memory-metrics.csv.old");

    // Two samples with a tiny limit: the second rotates the first away.
    append_sample_to(&path, &sample_snapshot(), 8);
    let first = fs::read_to_string(&path).expect("first metrics file should exist");
    append_sample_to(&path, &sample_snapshot(), 8);

    assert!(rotated.exists(), "rotated file was not created");
    assert_eq!(
        fs::read_to_string(&rotated).expect("rotated file should be readable"),
        first
    );

    let contents = fs::read_to_string(&path).expect("fresh metrics file should exist");
    assert_eq!(
        contents.lines().count(),
        2,
        "fresh file should have header + 1 sample"
    );
    assert_eq!(contents.lines().next(), Some(METRICS_HEADER.trim_end()));
}

#[test]
fn append_replaces_a_previous_rotation() {
    let dir = metrics_test_dir("rotate_twice");
    let path = dir.join("memory-metrics.csv");
    let rotated = dir.join("memory-metrics.csv.old");

    for _ in 0..3 {
        append_sample_to(&path, &sample_snapshot(), 8);
    }

    assert!(rotated.exists());
    assert_eq!(
        fs::read_dir(&dir)
            .expect("metrics dir should exist")
            .count(),
        2,
        "rotation should keep exactly one .old file"
    );
}

#[test]
fn snapshot_returns_plausible_figures_on_every_supported_platform() {
    let snap = snapshot();
    if cfg!(any(windows, target_os = "linux", target_os = "macos")) {
        let snap = snap.expect("expected Some on Windows, Linux and macOS");
        let ten_gb = 10 * 1024 * MIB;
        assert!(snap.rss_bytes > 0, "RSS should be > 0");
        assert!(
            snap.rss_bytes < ten_gb,
            "RSS {} exceeds 10 GB",
            snap.rss_bytes
        );
        assert!(
            snap.peak_rss_bytes >= snap.rss_bytes,
            "peak RSS {} should be >= current RSS {}",
            snap.peak_rss_bytes,
            snap.rss_bytes
        );
        assert!(
            snap.peak_rss_bytes < ten_gb,
            "peak RSS {} exceeds 10 GB",
            snap.peak_rss_bytes
        );
        assert!(snap.private_bytes > 0, "private bytes should be > 0");
        assert!(
            snap.private_bytes < ten_gb,
            "private bytes {} exceeds 10 GB",
            snap.private_bytes
        );
    }
}
