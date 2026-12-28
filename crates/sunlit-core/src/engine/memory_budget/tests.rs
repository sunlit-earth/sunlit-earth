use super::*;
use crate::config::TEXTURE_RESOLUTIONS;

const MIB: u64 = 1024 * 1024;

/// The highest startup peak measured on the cube surface: 1140 MiB of
/// private bytes, at 8192, in a release build on WARP with a cloud image.
/// Every resolution is held to this figure rather than to a smaller one
/// derived from it; the reasoning and the other measurements are in
/// `docs/testing.md`.
const MEASURED_COLD_START_PEAK: u64 = 1140 * MIB;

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
