//! Load equirectangular texture images from disk.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Register the JPEG-XL decoding hook with the `image` crate.
///
/// This must be called before any `image::open()` call that might encounter a
/// JXL file. The call is idempotent and safe to invoke multiple times.
pub fn register_jxl_hook() {
    jxl_oxide::integration::register_image_decoding_hook();
}

/// What each pixel of a [`DecodedImage`] holds, a byte per channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channels {
    /// Red, green, blue and alpha.
    Rgba,
    /// The red channel alone, for a map the shader reads one channel of.
    Red,
}

impl Channels {
    /// Bytes per pixel.
    pub const fn count(self) -> usize {
        match self {
            Self::Rgba => 4,
            Self::Red => 1,
        }
    }
}

/// Decoded 8-bit image data, row 0 first.
pub struct DecodedImage {
    pub pixels: Pixels,
    pub width: u32,
    pub height: u32,
    pub channels: Channels,
}

/// The decoded pixel buffers of this process, as [`decoded_pixels`] counts
/// them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DecodedCount {
    /// Buffers alive now.
    pub frames: u64,
    /// Bytes the live buffers hold.
    pub bytes: u64,
    /// Buffers made since the process started, alive or not.
    pub made: u64,
}

static LIVE_FRAMES: AtomicU64 = AtomicU64::new(0);
static LIVE_BYTES: AtomicU64 = AtomicU64::new(0);
static MADE_FRAMES: AtomicU64 = AtomicU64::new(0);

/// The [`Pixels`] alive in this process, and how many there have been.
///
/// Every decoded image is made to be uploaded and dropped, so between loads
/// the live count is zero, and a frame that stays alive is one parked in a
/// queue, a cache or a long-lived struct. `made` is what lets a caller tell
/// "uploaded" from "not decoded yet": a count that is zero after `made` moved
/// past a frame is that frame gone.
pub fn decoded_pixels() -> DecodedCount {
    DecodedCount {
        made: MADE_FRAMES.load(Ordering::SeqCst),
        frames: LIVE_FRAMES.load(Ordering::SeqCst),
        bytes: LIVE_BYTES.load(Ordering::SeqCst),
    }
}

/// The pixels of a [`DecodedImage`], counted in [`decoded_pixels`] for as long
/// as they exist.
///
/// A frame is counted on creation and uncounted on drop. [`Pixels::replace`]
/// swaps the buffer of a frame that changes size, a halving or the next mip
/// level, so a frame stays one frame from its decode until its last level is
/// gone.
pub struct Pixels(Vec<u8>);

/// Bytes a buffer holds, as the counter counts them.
fn held(bytes: &Vec<u8>) -> u64 {
    bytes.capacity() as u64
}

impl Pixels {
    /// Count `bytes` as one decoded frame.
    pub fn new(bytes: Vec<u8>) -> Self {
        LIVE_BYTES.fetch_add(held(&bytes), Ordering::SeqCst);
        LIVE_FRAMES.fetch_add(1, Ordering::SeqCst);
        MADE_FRAMES.fetch_add(1, Ordering::SeqCst);
        Self(bytes)
    }

    /// Hold `bytes` in place of the buffer this frame held, which is dropped.
    pub fn replace(&mut self, bytes: Vec<u8>) {
        LIVE_BYTES.fetch_add(held(&bytes), Ordering::SeqCst);
        let old = std::mem::replace(&mut self.0, bytes);
        LIVE_BYTES.fetch_sub(held(&old), Ordering::SeqCst);
    }
}

impl Drop for Pixels {
    fn drop(&mut self) {
        LIVE_BYTES.fetch_sub(held(&self.0), Ordering::SeqCst);
        LIVE_FRAMES.fetch_sub(1, Ordering::SeqCst);
    }
}

impl std::ops::Deref for Pixels {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl std::ops::DerefMut for Pixels {
    fn deref_mut(&mut self) -> &mut [u8] {
        &mut self.0
    }
}

impl std::fmt::Debug for Pixels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// Load and decode an image file into pixels the sphere can sample, at a
/// width of at most `max_width`.
///
/// The source is halved with the box filter until it fits, before
/// [`orient`], so a source at or under `max_width` is loaded as it is: the
/// resolution setting is a cap, not a resize.
///
/// The format comes from the file extension, not from the content, because
/// that is what `ImageReader::open` reads it from. JXL is one of them once the
/// decoding hook has been registered through [`register_jxl_hook`].
#[tracing::instrument(skip_all, fields(path = %path.display(), max_width))]
pub fn load_capped(path: &Path, max_width: u32) -> Result<DecodedImage, String> {
    let mut img = decode(path)?;
    for _ in 0..halvings_to(img.width, max_width) {
        let halved =
            downsample_2x_channels(&img.pixels, img.width, img.height, img.channels.count());
        img.pixels.replace(halved);
        img.width = (img.width / 2).max(1);
        img.height = (img.height / 2).max(1);
    }
    orient(&mut img);
    Ok(img)
}

/// How many halvings take `width` down to at most `target`.
///
/// Zero when the source is already small enough. A target of zero stops at
/// one pixel rather than looping.
fn halvings_to(width: u32, target: u32) -> u32 {
    let mut steps = 0;
    let mut w = width;
    while w > target && w >= 2 {
        w /= 2;
        steps += 1;
    }
    steps
}

/// Decode an image file to RGBA8 exactly as the file stores it.
fn decode(path: &Path) -> Result<DecodedImage, String> {
    let mut reader = image::ImageReader::open(path)
        .map_err(|e| format!("Failed to open {}: {e}", path.display()))?;
    reader.no_limits();
    let img = reader
        .decode()
        .map_err(|e| format!("Failed to decode {}: {e}", path.display()))?
        .into_rgba8();

    let (width, height) = img.dimensions();
    Ok(DecodedImage {
        pixels: Pixels::new(img.into_raw()),
        width,
        height,
        channels: Channels::Rgba,
    })
}

/// Turn a standard equirectangular map into the sphere's UV layout.
///
/// Two transformations, both in place:
/// - Horizontal flip: standard equirectangular maps have east-to-the-right,
///   but our sphere UV winding goes in the opposite direction.
/// - Horizontal shift left by 1/4 width: aligns the prime meridian with u=0
///   in our sphere's UV mapping.
pub(crate) fn orient(img: &mut DecodedImage) {
    let channels = img.channels.count();
    flip_horizontal(&mut img.pixels, img.width, img.height, channels);
    shift_horizontal(&mut img.pixels, img.width, img.height, channels);
}

/// Mirror every row, so east ends up where the sphere's winding expects it.
fn flip_horizontal(pixels: &mut [u8], width: u32, height: u32, channels: usize) {
    let row_bytes = width as usize * channels;
    for row in pixels.chunks_exact_mut(row_bytes).take(height as usize) {
        row.reverse();
        if channels > 1 {
            for pixel in row.chunks_exact_mut(channels) {
                pixel.reverse();
            }
        }
    }
}

/// Shift all rows left by 1/4 width (wrapping), aligning the prime meridian
/// with the sphere's u=0.
fn shift_horizontal(pixels: &mut [u8], width: u32, height: u32, channels: usize) {
    let w = width as usize;
    let row_bytes = w * channels;
    let shift_bytes = w * 3 * channels / 4;

    for y in 0..height as usize {
        let row = &mut pixels[y * row_bytes..(y + 1) * row_bytes];
        row.rotate_right(shift_bytes);
    }
}

/// Box-filter downsample: average each 2x2 block of RGBA pixels.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the mean of four bytes is a byte, and a pixel count indexes a buffer that already holds those pixels"
)]
pub fn downsample_2x(src: &[u8], src_w: u32, src_h: u32) -> Vec<u8> {
    let dst_w = (src_w / 2).max(1) as usize;
    let dst_h = (src_h / 2).max(1) as usize;
    let sw = src_w as usize;
    let sh = src_h as usize;
    let mut dst = vec![0u8; dst_w * dst_h * 4];

    for y in 0..dst_h {
        for x in 0..dst_w {
            let sx = x * 2;
            let sy = y * 2;
            let sx1 = (sx + 1).min(sw - 1);
            let sy1 = (sy + 1).min(sh - 1);
            for c in 0..4 {
                let tl = u16::from(src[(sy * sw + sx) * 4 + c]);
                let tr = u16::from(src[(sy * sw + sx1) * 4 + c]);
                let bl = u16::from(src[(sy1 * sw + sx) * 4 + c]);
                let br = u16::from(src[(sy1 * sw + sx1) * 4 + c]);
                dst[(y * dst_w + x) * 4 + c] = ((tl + tr + bl + br + 2) / 4) as u8;
            }
        }
    }

    dst
}

/// [`downsample_2x`] for pixels of `channels` bytes each.
///
/// Used for both mip generation in the renderer and the halving of
/// [`load_capped`], which is why it lives with the pixel handling rather than
/// with either caller.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the mean of four bytes is a byte"
)]
pub fn downsample_2x_channels(src: &[u8], src_w: u32, src_h: u32, channels: usize) -> Vec<u8> {
    if channels == 4 {
        return downsample_2x(src, src_w, src_h);
    }
    let dst_w = (src_w / 2).max(1) as usize;
    let dst_h = (src_h / 2).max(1) as usize;
    let sw = src_w as usize;
    let sh = src_h as usize;
    let row = sw * channels;
    let mut dst = vec![0u8; dst_w * dst_h * channels];
    for (y, out) in dst.chunks_exact_mut(dst_w * channels).enumerate() {
        let top = &src[y * 2 * row..][..row];
        let bottom = &src[(y * 2 + 1).min(sh - 1) * row..][..row];
        for x in 0..dst_w {
            let left = x * 2 * channels;
            let right = (x * 2 + 1).min(sw - 1) * channels;
            for c in 0..channels {
                let sum = u16::from(top[left + c])
                    + u16::from(top[right + c])
                    + u16::from(bottom[left + c])
                    + u16::from(bottom[right + c]);
                out[x * channels + c] = ((sum + 2) / 4) as u8;
            }
        }
    }
    dst
}

/// Where earlier versions kept halved copies of the flat surface maps, under
/// the app's cache directory.
const RETIRED_DOWNSCALES: &str = "texture_cache";

/// Remove the halved copies earlier versions wrote under `cache_dir`, which
/// nothing reads any more.
///
/// A directory that is not there is the usual case and says nothing; one that
/// cannot be removed is left for the next start.
pub(crate) fn remove_retired_downscales(cache_dir: &Path) {
    let dir = cache_dir.join(RETIRED_DOWNSCALES);
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => tracing::info!(path = %dir.display(), "removed the retired texture downscales"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            tracing::warn!(path = %dir.display(), error = %e, "could not remove the retired texture downscales");
        }
    }
}

/// Resolve the textures directory using the fallback chain:
/// 1. `--textures-dir` CLI flag
/// 2. `SUNLIT_EARTH_TEXTURES` environment variable
/// 3. `textures/` relative to the current working directory
/// 4. [`textures_for_exe`], walking up from the executable
pub fn resolve_textures_dir(cli_override: Option<&Path>) -> Option<PathBuf> {
    let explicit: [Option<PathBuf>; 3] = [
        cli_override.map(Path::to_path_buf),
        std::env::var_os("SUNLIT_EARTH_TEXTURES").map(PathBuf::from),
        Some(PathBuf::from("textures")),
    ];
    if let Some(dir) = explicit.into_iter().flatten().find(|p| p.is_dir()) {
        return Some(dir);
    }

    textures_for_exe(&std::env::current_exe().ok()?)
}

/// [`textures_near`] the executable as it was started, then its resolved path.
///
/// A package manager puts a symlink on `PATH`, and `current_exe()` can report
/// the link rather than its target, from where the walk up never reaches the
/// install directory. The resolved path comes second because on Windows it
/// turns Scoop's `current` junction into a versioned `\\?\` path, while the
/// path as started already works there.
pub fn textures_for_exe(exe: &Path) -> Option<PathBuf> {
    textures_near(exe).or_else(|| textures_near(&std::fs::canonicalize(exe).ok()?))
}

/// The textures directory an executable at this path can reach, or `None`.
///
/// Two candidates per ancestor: `textures/`, which every bundle but the macOS
/// one has, and `Resources/textures`, which is the `.app`'s, reached from
/// `Contents/MacOS/sunlit-earth` at the `Contents/` ancestor.
pub fn textures_near(exe: &Path) -> Option<PathBuf> {
    let mut dir = exe.to_path_buf();
    while dir.pop() {
        for candidate in [dir.join("textures"), dir.join("Resources").join("textures")] {
            if candidate.is_dir() {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests;
