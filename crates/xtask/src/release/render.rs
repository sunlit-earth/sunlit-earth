//! The two renders that prove a bundle finds its textures, and how they are told
//! apart.

use std::path::Path;

/// What the verification render is asked for, and what the host checks it is.
pub const SMOKE_WIDTH: u32 = 640;

pub const SMOKE_HEIGHT: u32 = 360;

pub const SMOKE_FILE: &str = "smoke.png";

/// The other render of the same scene, made against a directory with nothing in
/// it, which is the procedural grid by construction.
pub const GRID_FILE: &str = "grid.png";

/// The directory the grid render is pointed at, inside the guest.
pub const EMPTY_TEXTURES: &str = "empty-textures";

/// How far apart the two verification renders have to be before the bundle is
/// believed to have found its textures.
///
/// A render that failed to find them still produces a 640x360 PNG of the
/// procedural grid, so the header check cannot tell the two apart: this is what
/// can. The floor is far above the fraction of a channel step a second or two of
/// the Earth turning between the two renders accounts for, and far below the
/// difference measured live between a grid and a textured globe, which is in the
/// amendment's validation record.
pub const TEXTURE_LOOKUP_FLOOR: f64 = 8.0;

/// How far apart two renders of the same size are, as a mean channel difference
/// over every sample.
///
/// Decoded rather than compared byte for byte: two PNG encodings of the same
/// pixels can differ, and the question is whether the same scene was drawn from
/// the same data.
pub fn render_difference(grid: &[u8], bundled: &[u8]) -> Result<f64, String> {
    let decode = |bytes: &[u8], what: &str| -> Result<image::RgbaImage, String> {
        image::load_from_memory(bytes)
            .map(image::DynamicImage::into_rgba8)
            .map_err(|e| format!("the {what} render does not decode: {e}"))
    };
    let grid = decode(grid, "grid")?;
    let bundled = decode(bundled, "bundle's")?;
    if grid.dimensions() != bundled.dimensions() {
        return Err(format!(
            "the two renders are {:?} and {:?}, so they are not of the same scene",
            grid.dimensions(),
            bundled.dimensions()
        ));
    }
    let total: u64 = grid
        .as_raw()
        .iter()
        .zip(bundled.as_raw())
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    // Both numbers are far inside what an `f64` holds exactly: a 640x360 render
    // is 921,600 samples and the largest total any pair of them can reach is 255
    // times that.
    #[allow(clippy::cast_precision_loss)]
    let mean = total as f64 / grid.as_raw().len() as f64;
    Ok(mean)
}

/// What to say when the two renders are not far enough apart.
pub fn grid_refusal(delta: f64, results: &Path) -> String {
    format!(
        "the bundle's own render and one made against an empty textures directory \
         differ by {delta:.2} of a channel step, under the {TEXTURE_LOOKUP_FLOOR:.1} \
         this asks for: the binary did not find the `textures/` beside it, so the \
         bundle would ship a procedural grid under a name that promises a release.\n\
         Both renders are in {}, and it is `resolve_textures_dir` walking up from \
         the executable that the bundle's layout depends on.",
        results.display()
    )
}

/// The width and height in a PNG's IHDR, or `None` if this is not a PNG.
///
/// Read rather than trusted: a `render` that failed after opening its output
/// leaves a file, and a file's existence is not evidence that anything was
/// drawn. The header is the first 24 bytes and its layout is fixed.
pub fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    if bytes.len() < 24 || bytes[..8] != SIGNATURE || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    Some((width, height))
}

/// Read one render back and check its header says what was asked for.
///
/// A `render` that failed after opening its output still leaves a file, so the
/// existence of one is not evidence that anything was drawn.
pub fn read_render(path: &Path) -> Result<Vec<u8>, String> {
    let bytes = std::fs::read(path)
        .map_err(|e| format!("the render brought back no {}: {e}", path.display()))?;
    match png_size(&bytes) {
        Some((SMOKE_WIDTH, SMOKE_HEIGHT)) => Ok(bytes),
        Some((width, height)) => Err(format!(
            "{} is {width}x{height}, not the {SMOKE_WIDTH}x{SMOKE_HEIGHT} it was \
             asked for",
            path.display()
        )),
        None => Err(format!(
            "{} is not a PNG, so nothing was drawn",
            path.display()
        )),
    }
}

#[cfg(test)]
mod tests;
