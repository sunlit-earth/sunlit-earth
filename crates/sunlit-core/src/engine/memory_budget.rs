//! How much private memory the process may commit before the metrics sample
//! warns: a cold start, some headroom, and what the texture resolution keeps
//! resident.

/// What a launch costs in private bytes before any surface texture or cloud
/// image is resident: the decodes that build the textures, the transcoder's
/// first packs, wgpu, the driver, and the process itself, none of which
/// shrinks with the setting. Measured on the cube surface at 772 MiB on this
/// machine's GPU without a cloud image, and at 957 MiB on WARP once the
/// textures the budget counts below at 8192, 183 MiB, are taken off its
/// 1140 MiB peak; rounded up. Not the peak itself, which is what the whole
/// budget, this and the headroom and the resident textures, has to clear at
/// every resolution (`docs/testing.md`).
const COLD_START_BYTES: u64 = 1024 * 1024 * 1024;

/// Slack above a cold start before the budget is crossed.
///
/// A warning that fires during normal operation is a warning nobody reads, so
/// this has to clear the measurement above on a machine that is not the one it
/// was taken on. It is also what stops the budget from being unreachable: at
/// every resolution the budget stays under twice the cold start, which
/// `the_budget_is_low_enough_to_catch_a_runaway` pins.
const BUDGET_HEADROOM_BYTES: u64 = 512 * 1024 * 1024;

/// Bytes the resident textures cost at `texture_resolution`.
///
/// The cube surface ([`surface_texture_bytes`]); the cloud overlay, `width` by
/// `width / 2` of one channel at the setting's own width with a full mip chain,
/// which is four thirds of its base level; then the two overlays with a width
/// of their own, one of which the setting moves and one of which it does not.
/// Saturating, because the renderer takes any width as a cap and a nonsense
/// one must produce a large budget rather than a panic.
fn resident_texture_bytes(texture_resolution: u32) -> u64 {
    let width = u64::from(texture_resolution);
    let clouds = width.saturating_mul(width / 2);
    surface_texture_bytes(texture_resolution)
        .saturating_add(clouds.saturating_mul(4) / 3)
        .saturating_add(MOON_TEXTURE_BYTES)
        .saturating_add(milky_way_texture_bytes(texture_resolution))
}

/// Bytes the cube surface costs at `texture_resolution` on a CPU adapter,
/// whose textures are process memory: the day floors it keeps, the month in
/// force's and the month ahead's near a hand-over, and the night floor,
/// decoded to RGBA8 with their mip chains, the water mask in BC4 with its,
/// and, at a setting that allows a tile at all, the tile array of
/// `CPU_TILE_LAYER_BUDGET` RGBA8 layers, each a tile with its gutters and one
/// mip. The setting moves only the array, since it caps the finest level and
/// not how many layers hold it.
fn surface_texture_bytes(texture_resolution: u32) -> u64 {
    use crate::assets::tiles::{GEOMETRY, Geometry};

    let square = |side: u32| u64::from(side) * u64::from(side);
    let floors = 3 * 6 * square(GEOMETRY.floor) * 4 * 4 / 3;
    let mask = 6 * square(GEOMETRY.mask) / 2 * 4 / 3;
    let tiled = crate::renderer::residency::finest_level(texture_resolution)
        > Geometry::level_of(GEOMETRY.floor);
    let layer = GEOMETRY.tile + 2 * GEOMETRY.gutter;
    let array = if tiled {
        u64::from(crate::renderer::tiles::CPU_TILE_LAYER_BUDGET)
            * (square(layer) + square(layer / 2))
            * 4
    } else {
        0
    };
    floors + mask + array
}

/// Bytes the Milky Way panorama costs at `texture_resolution`.
///
/// Its source is 4096 wide, which is wider than the narrowest cap the setting
/// offers and no wider than the other two, so the setting moves this term at
/// the narrow end and not at the wide one: 42.7 MiB with its mip chain at 8192
/// and 4096, 10.7 MiB at 2048, where the loader halves the panorama in memory.
/// `PANORAMA_WIDTH` is what stops the term growing above the source's own
/// width, which is the same clause `halvings_to` applies to the pixels.
fn milky_way_texture_bytes(texture_resolution: u32) -> u64 {
    /// The width of the panorama in `textures/`.
    const PANORAMA_WIDTH: u32 = 4096;

    let width = u64::from(texture_resolution.min(PANORAMA_WIDTH));
    let base_level = width.saturating_mul(width / 2).saturating_mul(4);
    base_level.saturating_mul(4) / 3
}

/// Bytes the Moon's surface costs, at every resolution.
///
/// 1024 by 512 RGBA8 with its mip chain is 2.67 MiB on the GPU, and the decode
/// that produces it holds about the same again on the CPU while it runs: 2.67
/// plus 2.67, rounded up. A resolution switch purges and reloads this slot like
/// the others, but the file is narrower than the narrowest cap the setting
/// offers, so it is always loaded at its own width and the term does not move
/// with the setting.
const MOON_TEXTURE_BYTES: u64 = 6 * 1024 * 1024;

/// Soft budget for committed private memory. Crossing it emits a `warn!`.
///
/// A cold start plus its headroom plus whatever the chosen resolution keeps
/// resident, so the Low end of the setting is not judged against the High end's
/// footprint.
pub(super) fn private_bytes_budget(texture_resolution: u32) -> u64 {
    COLD_START_BYTES
        .saturating_add(BUDGET_HEADROOM_BYTES)
        .saturating_add(resident_texture_bytes(texture_resolution))
}

#[cfg(test)]
mod tests;
