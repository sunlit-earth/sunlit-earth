use super::*;

const MIB: u64 = REPORT_FLOOR_BYTES;

/// `group_allocations` over owned pairs, which is what a test has.
fn grouped(allocations: &[(String, u64)]) -> AllocatorSection {
    group_allocations(
        allocations
            .iter()
            .map(|(name, size)| (name.as_str(), *size)),
    )
}

fn pairs(allocations: &[(&str, u64)]) -> Vec<(String, u64)> {
    allocations
        .iter()
        .map(|(name, size)| ((*name).to_owned(), *size))
        .collect()
}

#[test]
fn allocations_sharing_a_label_become_one_row() {
    let section = grouped(&pairs(&[
        ("day_texture", 4 * MIB),
        ("day_texture", 2 * MIB),
    ]));
    assert_eq!(section.top.len(), 1);
    assert_eq!(section.top[0].count, 2);
    assert_eq!(section.top[0].bytes, 6 * MIB);
    assert_eq!(section.rolled_up_count, 0);
}

#[test]
fn rows_are_ordered_largest_first() {
    let section = grouped(&pairs(&[
        ("small", 2 * MIB),
        ("large", 9 * MIB),
        ("middle", 5 * MIB),
    ]));
    let labels: Vec<&str> = section.top.iter().map(|g| g.label.as_str()).collect();
    assert_eq!(labels, ["large", "middle", "small"]);
}

#[test]
fn at_most_ten_rows_are_listed_and_the_rest_are_rolled_up() {
    let allocations: Vec<(String, u64)> = (0..40)
        .map(|i| (format!("texture_{i:02}"), (40 - i) * MIB))
        .collect();
    let section = grouped(&allocations);

    assert_eq!(section.top.len(), TOP_N);
    assert_eq!(section.rolled_up_count, 30);
    // The listed rows are the ten largest: 40 down to 31 MiB.
    let listed: u64 = (31..=40).map(|n| n * MIB).sum();
    assert_eq!(section.top.iter().map(|g| g.bytes).sum::<u64>(), listed);
    assert_eq!(
        section.rolled_up_bytes,
        section.total_allocated_bytes - listed
    );
}

#[test]
fn groups_under_the_floor_are_rolled_up_even_with_room_to_spare() {
    let section = grouped(&pairs(&[
        ("big", 8 * MIB),
        ("tiny", 1024),
        ("also_tiny", 2048),
    ]));
    assert_eq!(
        section.top.len(),
        1,
        "only the row over the floor is listed"
    );
    assert_eq!(section.rolled_up_count, 2);
    assert_eq!(section.rolled_up_bytes, 3072);
}

#[test]
fn a_group_exactly_at_the_floor_is_listed() {
    let section = grouped(&pairs(&[("edge", MIB)]));
    assert_eq!(section.top.len(), 1);
    assert_eq!(section.rolled_up_count, 0);
}

#[test]
fn unnamed_allocations_are_counted_rather_than_dropped() {
    let section = grouped(&pairs(&[("", 4 * MIB)]));
    assert_eq!(section.top.len(), 1);
    assert_eq!(section.top[0].label, "(unnamed)");
    assert_eq!(section.top[0].bytes, 4 * MIB);
}

#[test]
fn listed_plus_rolled_up_is_everything() {
    let allocations: Vec<(String, u64)> =
        (0..25u64).map(|i| (format!("t{i}"), i * 700_000)).collect();
    let section = grouped(&allocations);
    let listed: u64 = section.top.iter().map(|g| g.bytes).sum();
    assert_eq!(
        listed + section.rolled_up_bytes,
        allocations.iter().map(|(_, size)| size).sum::<u64>()
    );
}

// -----------------------------------------------------------------------
// texture_bytes
// -----------------------------------------------------------------------

#[test]
fn a_single_level_texture_is_its_pixels() {
    assert_eq!(
        texture_bytes(1920, 1080, wgpu::TextureFormat::Rgba8Unorm, 1, 1),
        1920 * 1080 * 4
    );
}

#[test]
fn a_full_mip_chain_costs_four_thirds_of_the_base_level() {
    let base = 8192u64 * 4096 * 4;
    let mips = 8192u32.ilog2() + 1;
    let total = texture_bytes(8192, 4096, wgpu::TextureFormat::Rgba8Unorm, mips, 1);
    // Exact within the rounding of the last few 1x1 levels.
    assert!(
        total > base * 4 / 3 && total < base * 4 / 3 + 64,
        "{total} is not four thirds of {base}"
    );
}

#[test]
fn depth_and_multisampling_are_counted() {
    assert_eq!(
        texture_bytes(640, 480, wgpu::TextureFormat::Depth32Float, 1, 1),
        640 * 480 * 4
    );
    assert_eq!(
        texture_bytes(640, 480, wgpu::TextureFormat::Rgba8Unorm, 1, 4),
        640 * 480 * 4 * 4
    );
}

/// A 512 px BC7 cube with its chain is a byte a texel and four thirds of
/// its base, the last levels taking a whole block each.
#[test]
fn a_block_compressed_cube_costs_its_blocks_on_every_face() {
    let cube = ExpectedTexture {
        label: "day_floor".to_owned(),
        width: 512,
        height: 512,
        layers: 6,
        format: wgpu::TextureFormat::Bc7RgbaUnorm,
        mip_levels: 10,
        sample_count: 1,
    };
    let face: u64 = [512_u64, 256, 128, 64, 32, 16, 8, 4]
        .iter()
        .map(|size| size * size)
        .sum::<u64>()
        + 2 * 16;
    assert_eq!(cube.bytes(), 6 * face);
    assert_eq!(
        texture_bytes(1024, 1024, wgpu::TextureFormat::Bc4RUnorm, 1, 1),
        1024 * 1024 / 2
    );
}

#[test]
fn mip_levels_past_a_dimension_clamp_to_one() {
    // 4x1 with three levels: 4x1, 2x1, 1x1.
    assert_eq!(
        texture_bytes(4, 1, wgpu::TextureFormat::Rgba8Unorm, 3, 1),
        (4 + 2 + 1) * 4
    );
}

// -----------------------------------------------------------------------
// The rendered report
// -----------------------------------------------------------------------

fn expected(label: &str, width: u32, height: u32) -> ExpectedTexture {
    ExpectedTexture {
        label: label.to_owned(),
        width,
        height,
        layers: 1,
        format: wgpu::TextureFormat::Rgba8Unorm,
        mip_levels: 1,
        sample_count: 1,
    }
}

/// Mebibytes as a counter value.
fn counter_mib(count: i64) -> i64 {
    count * 1024 * 1024
}

fn fabricated() -> MemoryReport {
    MemoryReport {
        adapter: "warp".to_owned(),
        process: Some(ProcessSection {
            rss_bytes: 100 * MIB,
            peak_rss_bytes: 200 * MIB,
            private_bytes: 300 * MIB,
        }),
        decoded: DecodedCount {
            frames: 1,
            bytes: 2 * MIB,
            made: 3,
        },
        downloads: DownloadCount {
            buffers: 1,
            bytes: MIB,
            made: 3,
        },
        counters: CounterSection {
            texture_bytes: counter_mib(90),
            buffer_bytes: counter_mib(1),
            allocations: 7,
            textures: 4,
            buffers: 2,
        },
        allocator: Some(grouped(&pairs(&[
            ("day_texture", 40 * MIB),
            ("night_texture", 40 * MIB),
            ("readback", 4096),
        ]))),
        expected: vec![
            expected("day_texture", 2048, 1024),
            expected("night_texture", 2048, 1024),
            expected("dummy_1x1", 1, 1),
        ],
    }
}

/// Six sections and nothing else: one header line each, plus the rows the
/// allocation and expected sections are made of.
#[test]
fn the_report_has_exactly_six_sections() {
    let text = fabricated().to_string();
    let headers: Vec<&str> = text
        .lines()
        .filter(|line| !line.starts_with(' ') && !line.starts_with("memory report"))
        .collect();
    assert_eq!(headers.len(), 6, "unexpected sections in:\n{text}");
    assert!(headers[0].starts_with("process:"));
    assert!(headers[1].starts_with("decoded pixels:"));
    assert!(headers[2].starts_with("cloud downloads:"));
    assert!(headers[3].starts_with("wgpu counters:"));
    assert!(headers[4].starts_with("gpu allocations:"));
    assert!(headers[5].starts_with("expected:"));
}

#[test]
fn the_rollup_line_is_always_there() {
    let text = fabricated().to_string();
    assert!(
        text.contains("  rest x1: 0.0 MiB"),
        "missing the rollup line in:\n{text}"
    );
}

#[test]
fn a_texture_under_the_floor_is_counted_but_not_listed() {
    let report = fabricated();
    assert_eq!(report.expected.len(), 3);
    let text = report.to_string();
    assert!(!text.contains("dummy_1x1"), "listed a 1x1 texture:\n{text}");
    assert!(
        text.contains("in 3 textures"),
        "the total should count all three:\n{text}"
    );
}

#[test]
fn a_backend_without_an_allocator_report_still_prints_the_section() {
    let mut report = fabricated();
    report.adapter = "metal".to_owned();
    report.allocator = None;
    let text = report.to_string();
    assert!(
        text.contains("gpu allocations: no allocator report on this backend (metal)"),
        "missing the degraded section in:\n{text}"
    );
    assert_eq!(
        text.lines()
            .filter(|line| !line.starts_with(' ') && !line.starts_with("memory report"))
            .count(),
        6
    );
}

#[test]
fn a_platform_without_a_process_snapshot_still_prints_the_section() {
    let mut report = fabricated();
    report.process = None;
    assert!(
        report
            .to_string()
            .contains("process: not measurable on this platform")
    );
}

#[test]
fn a_backend_without_a_texture_counter_makes_no_comparison() {
    let mut report = fabricated();
    assert!(report.to_string().contains("against 90.0 MiB measured"));
    report.counters.texture_bytes = 0;
    let text = report.to_string();
    assert!(
        !text.contains("measured"),
        "unexpected comparison in:\n{text}"
    );
    assert!(text.contains("expected: "), "the section is still there");
}
