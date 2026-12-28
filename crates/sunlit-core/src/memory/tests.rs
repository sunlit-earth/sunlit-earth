use super::*;
use crate::config::TEXTURE_RESOLUTIONS;
use crate::test_support::ScratchDir;

const MIB: u64 = 1024 * 1024;

/// The highest startup peak measured on the cube surface: 1140 MiB of
/// private bytes, at 8192, in a release build on WARP with a cloud image.
/// Every resolution is held to this figure rather than to a smaller one
/// derived from it; the reasoning and the other measurements are in
/// `docs/testing.md`.
const MEASURED_COLD_START_PEAK: u64 = 1140 * MIB;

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
    let _guard = crate::user_state::scratch_for_this_thread(dir.path());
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

// --- the private-bytes budget ---

#[test]
fn the_budget_grows_with_the_resolution() {
    let mut widths = TEXTURE_RESOLUTIONS;
    widths.sort_unstable();
    for pair in widths.windows(2) {
        assert!(
            private_bytes_budget(pair[0]) < private_bytes_budget(pair[1]),
            "the budget at {} should be below the one at {}",
            pair[0],
            pair[1]
        );
    }
}

/// A cold-cache launch is the worst normal operation gets, and the budget
/// has to clear it at every resolution. The narrow end is the binding case
/// rather than a restatement of the wide one: it gets the smallest resident
/// allowance. The measured clearances are in `docs/testing.md`.
#[test]
fn the_budget_stays_above_a_cold_cache_first_run_at_every_resolution() {
    for width in TEXTURE_RESOLUTIONS {
        let budget = private_bytes_budget(width);
        assert!(
            budget > MEASURED_COLD_START_PEAK,
            "at {width} the budget is {} MiB and a cold start was measured at {} MiB",
            budget / MIB,
            MEASURED_COLD_START_PEAK / MIB
        );
    }
}

/// A budget nothing can reach reports nothing: at every resolution it stays
/// under twice a cold start, so a process that has doubled its startup
/// footprint is named.
#[test]
fn the_budget_is_low_enough_to_catch_a_runaway() {
    for width in TEXTURE_RESOLUTIONS {
        let budget = private_bytes_budget(width);
        assert!(
            budget < MEASURED_COLD_START_PEAK * 2,
            "at {width} the budget is {} MiB, twice a cold start is {} MiB",
            budget / MIB,
            MEASURED_COLD_START_PEAK * 2 / MIB
        );
    }
}

/// The figures are summed level by level from the texture sizes, where the
/// function takes four thirds of the base level, so a term it drops or
/// miscounts moves the total by far more than the difference between the
/// two ways of counting a mip chain.
#[test]
#[allow(clippy::cast_precision_loss)]
fn the_resident_half_is_the_textures_the_renderer_keeps() {
    use crate::assets::tiles::GEOMETRY;

    let chain = |width: u32, height: u32, bytes_per_pixel: f64| -> f64 {
        (0..32)
            .map(|level| (width >> level, height >> level))
            .take_while(|&(w, h)| w > 0 && h > 0)
            .map(|(w, h)| f64::from(w) * f64::from(h) * bytes_per_pixel)
            .sum()
    };
    // The month in force's and the month ahead's day floors, and the
    // night's.
    let floors = 3.0 * 6.0 * chain(GEOMETRY.floor, GEOMETRY.floor, 4.0);
    let mask = 6.0 * chain(GEOMETRY.mask, GEOMETRY.mask, 0.5);
    let layer = GEOMETRY.tile + 2 * GEOMETRY.gutter;
    let array = f64::from(crate::renderer::tiles::CPU_TILE_LAYER_BUDGET)
        * (f64::from(layer * layer) + f64::from(layer / 2 * (layer / 2)))
        * 4.0;
    for width in TEXTURE_RESOLUTIONS {
        let expected = floors
            + mask
            + if width >= 4096 { array } else { 0.0 }
            + chain(width, width / 2, 1.0)
            + MOON_TEXTURE_BYTES as f64
            + chain(width.min(4096), width.min(4096) / 2, 4.0);
        approx::assert_relative_eq!(
            resident_texture_bytes(width) as f64,
            expected,
            max_relative = 1e-3
        );
    }
}

/// The setting caps the finest tile level, so the tile array is there at
/// every width that allows a tile and at the same size, and the floors and
/// the mask are there at all of them.
#[test]
fn the_surfaces_term_moves_only_with_the_tile_array() {
    let tile = u64::from(crate::assets::tiles::GEOMETRY.tile);
    assert_eq!(surface_texture_bytes(8192), surface_texture_bytes(4096));
    let array = surface_texture_bytes(4096) - surface_texture_bytes(2048);
    assert!(
        array > u64::from(crate::renderer::tiles::CPU_TILE_LAYER_BUDGET) * tile * tile * 4,
        "the array's {array} bytes hold fewer than its layers' tiles"
    );
    assert!(
        surface_texture_bytes(2048) > 0,
        "the floors are always there"
    );
}

#[test]
fn the_panoramas_term_is_capped_at_the_width_of_the_file() {
    assert_eq!(milky_way_texture_bytes(4096), 4096 * 2048 * 4 * 4 / 3);
    assert_eq!(milky_way_texture_bytes(8192), milky_way_texture_bytes(4096));
    assert_eq!(
        milky_way_texture_bytes(2048),
        milky_way_texture_bytes(4096) / 4
    );
}

#[test]
fn an_absurd_resolution_still_yields_a_budget() {
    assert!(private_bytes_budget(0) >= COLD_START_BYTES);
    assert!(private_bytes_budget(u32::MAX) >= COLD_START_BYTES);
}
