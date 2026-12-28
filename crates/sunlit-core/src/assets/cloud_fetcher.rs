//! Cloud texture caching, decoding, and polling.
//!
//! A `CloudUpdater` owns the on-disk cache and turns a [`CloudSource`] into
//! decoded frames parked in the texture mailbox. The engine drives it from its
//! own worker thread on its own schedule.
//!
//! Two values can be overridden through the environment so tests can point the
//! fetcher at a local stub server: `SUNLIT_EARTH_CLOUD_URL` and
//! `SUNLIT_EARTH_CLOUD_POLL_SECS`. The cache folder is
//! [`crate::user_state::cache_dir`]'s, which `SUNLIT_EARTH_CACHE_DIR` moves.

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::config::{DEFAULT_TEXTURE_RESOLUTION, TEXTURE_RESOLUTIONS};

use super::cloud_haze;
use super::cloud_source::{CloudSource, Download};
use super::mailbox::{DecodedTextureMessage, TextureMailbox};
use super::texture_loader::{self, Channels, DecodedImage, Pixels};

/// Callback invoked after a new frame has been posted, so a client that only
/// works on demand knows there is something waiting. Headless callers that poll
/// on their own schedule pass a no-op.
pub(crate) type NotifyFn = Arc<dyn Fn() + Send + Sync>;

/// A notify callback that does nothing.
#[cfg(test)]
pub(crate) fn no_notify() -> NotifyFn {
    Arc::new(|| {})
}

/// Base of the upstream cloud service. The path segment before `clouds.jpg`
/// selects the resolution variant, which is how the texture resolution setting
/// gets a cheaper download without any new asset work.
const CLOUD_URL_TEMPLATE: &str = "https://clouds.matteason.co.uk/images/{size}/clouds.jpg";
const POLL_INTERVAL: Duration = Duration::from_hours(1);
/// First delay after a failed poll. Doubles up to [`MAX_RETRY_DELAY`].
const INITIAL_RETRY_DELAY: Duration = Duration::from_secs(15);
/// Ceiling for the retry backoff, so a service outage does not turn into an
/// hourly poll that misses the recovery by 59 minutes.
const MAX_RETRY_DELAY: Duration = Duration::from_mins(5);

/// Exponential backoff for failed cloud polls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RetryBackoff {
    delay: Duration,
}

impl RetryBackoff {
    pub fn new() -> Self {
        Self {
            delay: INITIAL_RETRY_DELAY,
        }
    }

    /// How long to wait before the next attempt.
    #[cfg(test)]
    pub fn delay(&self) -> Duration {
        self.delay
    }

    /// Record a failure and return how long to wait before retrying.
    pub fn fail(&mut self) -> Duration {
        let current = self.delay;
        self.delay = (self.delay * 2).min(MAX_RETRY_DELAY);
        current
    }

    /// Record a success, so the next outage starts from the short delay again.
    pub fn reset(&mut self) {
        self.delay = INITIAL_RETRY_DELAY;
    }
}

impl Default for RetryBackoff {
    fn default() -> Self {
        Self::new()
    }
}

/// Environment variable overriding the cloud image URL.
const ENV_CLOUD_URL: &str = "SUNLIT_EARTH_CLOUD_URL";
/// Environment variable overriding the poll interval, in seconds.
const ENV_POLL_SECS: &str = "SUNLIT_EARTH_CLOUD_POLL_SECS";

/// Metadata cached alongside the cloud JPEG for freshness checks.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct CacheMeta {
    etag: Option<String>,
    last_modified: Option<String>,
}

/// The cloud image variant that goes with a surface texture resolution.
///
/// The upstream service publishes exactly the three widths
/// [`TEXTURE_RESOLUTIONS`] offers, each at 2:1, so on those three the mapping
/// is one to one and the clouds are as detailed as the surface under them. The
/// renderer takes any width as a cap, though, so a width from outside the three
/// takes the widest variant that does not exceed it, and one below all of them
/// takes the smallest: sharper clouds than surface is the one combination worth
/// ruling out.
pub(crate) fn cloud_variant(resolution: u32) -> (u32, u32) {
    let width = TEXTURE_RESOLUTIONS
        .iter()
        .copied()
        .filter(|&offered| offered <= resolution)
        .max()
        .or_else(|| TEXTURE_RESOLUTIONS.iter().copied().min())
        .unwrap_or(DEFAULT_TEXTURE_RESOLUTION);
    (width, width / 2)
}

/// The upstream URL for a texture resolution's image variant.
fn variant_cloud_url(resolution: u32) -> String {
    let (w, h) = cloud_variant(resolution);
    CLOUD_URL_TEMPLATE.replace("{size}", &format!("{w}x{h}"))
}

/// Resolve the cloud image URL: the environment override wins over the variant.
fn resolve_cloud_url(raw: Option<&str>, resolution: u32) -> String {
    raw.map_or_else(|| variant_cloud_url(resolution), ToOwned::to_owned)
}

/// The cloud image URL for `resolution`, honoring `SUNLIT_EARTH_CLOUD_URL`.
pub fn cloud_url(resolution: u32) -> String {
    resolve_cloud_url(crate::env_override(ENV_CLOUD_URL).as_deref(), resolution)
}

/// Resolve the poll interval from an optional environment override.
///
/// Values that do not parse as a positive number of seconds are ignored
/// with a warning and the compiled-in interval is used instead.
fn resolve_poll_interval(raw: Option<&str>) -> Duration {
    let Some(value) = raw else {
        return POLL_INTERVAL;
    };
    match value.trim().parse::<u64>() {
        Ok(secs) if secs > 0 => Duration::from_secs(secs),
        _ => {
            warn!(
                value,
                env = ENV_POLL_SECS,
                "invalid poll interval, using default"
            );
            POLL_INTERVAL
        }
    }
}

/// The configured poll interval, honoring `SUNLIT_EARTH_CLOUD_POLL_SECS`.
pub fn poll_interval() -> Duration {
    resolve_poll_interval(crate::env_override(ENV_POLL_SECS).as_deref())
}

/// The cache directory, as [`crate::user_state::cache_dir`] resolves it.
pub fn cache_dir() -> Option<PathBuf> {
    crate::user_state::cache_dir()
}

fn load_cache_meta(path: &Path) -> Option<CacheMeta> {
    let contents = fs::read_to_string(path).ok()?;
    toml::from_str(&contents).ok()
}

fn save_cache_meta(meta: &CacheMeta, path: &Path) {
    crate::files::write_toml(meta, path, "cloud cache meta");
}

/// Write the cached JPEG, reporting whether the entry now holds it.
///
/// A failure takes the partial file with it. `fs::write` truncates before it
/// writes, so a half-written JPEG can be left behind, and the caller must be
/// able to read the answer as "there is an image here" or "there is not"
/// without a third state: it decides whether to keep the freshness sidecar on
/// that answer alone.
fn save_cache_image(bytes: &[u8], path: &Path) -> bool {
    if let Some(parent) = path.parent()
        && let Err(e) = fs::create_dir_all(parent)
    {
        warn!(path = %parent.display(), error = %e, "could not create cloud cache directory");
        return false;
    }
    if let Err(e) = fs::write(path, bytes) {
        warn!(path = %path.display(), error = %e, "could not cache cloud image");
        let _ = fs::remove_file(path);
        return false;
    }
    true
}

/// Remove a cache entry's freshness sidecar, if it has one.
///
/// Called when the image beside it could not be written, so that what is left
/// on disk is an entry with nothing in it rather than an `ETag` claiming an
/// image that is not there.
fn discard_cache_meta(path: &Path) {
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            warn!(path = %path.display(), error = %e, "could not discard cloud cache meta");
        }
    }
}

/// Decode a JPEG cloud image from raw bytes into its red channel, which is the
/// one the cloud shader reads.
///
/// The channel comes straight out of the decoder's buffer, so the image is
/// never held as RGBA: a gray source is one channel already, and a color one,
/// which is how upstream ships its gray maps, costs its three-byte decode and
/// the one-byte copy.
///
/// Through [`texture_loader::orient`], so the overlay lands in the same UV
/// layout as the file-backed maps and cannot drift from them.
#[tracing::instrument(skip(bytes), fields(bytes_len = bytes.len()))]
fn decode_cloud_jpeg(bytes: &[u8]) -> Result<DecodedImage, String> {
    let img =
        image::load_from_memory(bytes).map_err(|e| format!("Failed to decode cloud JPEG: {e}"))?;

    let width = img.width();
    let height = img.height();
    let pixels = match img {
        image::DynamicImage::ImageLuma8(gray) => gray.into_raw(),
        other => other.into_rgb8().pixels().map(|pixel| pixel[0]).collect(),
    };
    let mut decoded = DecodedImage {
        pixels: Pixels::new(pixels),
        width,
        height,
        channels: Channels::Red,
    };
    texture_loader::orient(&mut decoded);

    Ok(decoded)
}

/// What one call to [`CloudUpdater::poll_once`] achieved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PollOutcome {
    /// A new frame was decoded and posted to the mailbox.
    Updated,
    /// The source reported no change.
    Unchanged,
    /// The fetch or the decode failed; the caller decides about backoff.
    Failed,
    /// A new image was downloaded after the gate closed, and was dropped
    /// undecoded with nothing written, so the next poll downloads it again.
    Abandoned,
}

/// The two mailbox slots every cloud map is posted to: the map's, and its
/// clear-sky background's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CloudSlots {
    pub map: usize,
    pub background: usize,
}

/// Turns a [`CloudSource`] into decoded frames in the texture mailbox, keeping
/// the on-disk cache in step.
pub(crate) struct CloudUpdater {
    source: Arc<dyn CloudSource>,
    mailbox: TextureMailbox,
    notify: NotifyFn,
    slots: CloudSlots,
    cache_dir: Option<PathBuf>,
    /// The URL `SUNLIT_EARTH_CLOUD_URL` names, which also decides what the
    /// cache entry is named after. Read once: the environment does not change
    /// under a running process.
    override_url: Option<String>,
    /// Which image variant is being fetched, and which cache entry belongs to
    /// it. Follows the texture resolution through [`Self::set_resolution`].
    variant: (u32, u32),
    /// The URL the source is pointed at, which is what actually decides both
    /// the bytes and the cache entry. Kept because the variant alone cannot
    /// answer whether a switch changes anything: under the environment override
    /// every variant resolves to the same URL.
    url: String,
    image_path: Option<PathBuf>,
    meta_path: Option<PathBuf>,
    /// The freshness of an image this updater has decoded, from the cache or
    /// the network. A sidecar on disk is not read before its image has
    /// decoded, since a 304 for an image nobody can show leaves no clouds.
    cached_meta: Option<CacheMeta>,
    /// Whether a map has been posted since construction, from the cache or
    /// the network. A cell because posting reads the updater and changes
    /// nothing else.
    posted: Cell<bool>,
    /// Whether a download that has come back is still wanted, read between the
    /// download and its decode. `None` wants every one.
    gate: Option<Arc<AtomicBool>>,
}

/// What a cache entry is named after.
///
/// The variant, so that a resolution switch can never be answered with the
/// previous variant's bytes and a switch back finds what it left behind. An
/// entry a run at another resolution wrote is dead weight this one never reads,
/// which is also what makes the change safe to roll back.
///
/// `SUNLIT_EARTH_CLOUD_URL` wins over the variant, and what it serves has no
/// variant at all, so its bytes get an entry of their own rather than a name
/// claiming a size nobody checked.
fn cache_stem(variant: (u32, u32), overridden: bool) -> String {
    if overridden {
        return "clouds_cache_override".to_owned();
    }
    let (width, height) = variant;
    format!("clouds_cache_{width}x{height}")
}

/// Where a cache entry's JPEG and its metadata sidecar live.
fn cache_paths(cache_dir: Option<&Path>, stem: &str) -> (Option<PathBuf>, Option<PathBuf>) {
    (
        cache_dir.map(|dir| dir.join(format!("{stem}.jpg"))),
        cache_dir.map(|dir| dir.join(format!("{stem}_meta.toml"))),
    )
}

impl CloudUpdater {
    /// Build an updater against `source`, fetching the variant that goes with
    /// `resolution` and caching into `cache_dir` (skipped entirely when `None`).
    ///
    /// The source is pointed at the URL the cache entry is named after, so the
    /// name and the bytes behind it cannot disagree.
    pub fn new(
        source: Arc<dyn CloudSource>,
        mailbox: TextureMailbox,
        notify: NotifyFn,
        slots: CloudSlots,
        cache_dir: Option<PathBuf>,
        resolution: u32,
    ) -> Self {
        let override_url = crate::env_override(ENV_CLOUD_URL);
        Self::with_override(
            source,
            mailbox,
            notify,
            slots,
            cache_dir,
            resolution,
            override_url,
        )
    }

    /// [`Self::new`] with the URL override given rather than read from the
    /// environment.
    fn with_override(
        source: Arc<dyn CloudSource>,
        mailbox: TextureMailbox,
        notify: NotifyFn,
        slots: CloudSlots,
        cache_dir: Option<PathBuf>,
        resolution: u32,
        override_url: Option<String>,
    ) -> Self {
        let variant = cloud_variant(resolution);
        let url = resolve_cloud_url(override_url.as_deref(), resolution);
        source.retarget(&url);
        let (image_path, meta_path) = cache_paths(
            cache_dir.as_deref(),
            &cache_stem(variant, override_url.is_some()),
        );
        Self {
            source,
            mailbox,
            notify,
            slots,
            cache_dir,
            override_url,
            variant,
            url,
            image_path,
            meta_path,
            cached_meta: None,
            posted: Cell::new(false),
            gate: None,
        }
    }

    /// Follow a change of texture resolution to the cloud variant that goes
    /// with it.
    ///
    /// Retargets the source, moves to that variant's cache entry, picks up
    /// whatever freshness metadata was left there, and posts whatever image was
    /// left there so the switch is visible immediately. A variant with nothing
    /// on disk posts nothing, which leaves the previous overlay up while the
    /// download runs. `docs/architecture.md` has the argument for both.
    ///
    /// A resolution that maps to the variant already in force is a no-op, which
    /// is what lets the worker call this before every poll.
    ///
    /// Returns whether it moved to another cache entry, whose image it has
    /// then posted if there was one.
    pub fn set_resolution(&mut self, resolution: u32) -> bool {
        let variant = cloud_variant(resolution);
        if variant == self.variant {
            return false;
        }
        self.variant = variant;

        let url = resolve_cloud_url(self.override_url.as_deref(), resolution);
        if url == self.url {
            // `SUNLIT_EARTH_CLOUD_URL` is in force, so the variant selected
            // nothing: the same image is served either way, and moving the
            // cache entry or dropping the ETag would only cost a re-download of
            // bytes already in hand.
            return false;
        }
        self.url = url;
        info!(url = %self.url, resolution, "cloud variant follows the texture resolution");
        self.source.retarget(&self.url);

        let (image_path, meta_path) = cache_paths(
            self.cache_dir.as_deref(),
            &cache_stem(variant, self.override_url.is_some()),
        );
        self.image_path = image_path;
        self.meta_path = meta_path;
        self.post_cached();
        true
    }

    /// Drop every download that comes back while `gate` reads false, before it
    /// is decoded or anything of it is written.
    pub fn set_gate(&mut self, gate: Arc<AtomicBool>) {
        self.gate = Some(gate);
    }

    /// Whether a map has been posted since construction.
    pub fn has_posted(&self) -> bool {
        self.posted.get()
    }

    /// Decode the cached image, if any, and post it so clouds appear without
    /// waiting for the network.
    ///
    /// The entry's freshness sidecar counts only where its image was posted,
    /// so an image that is gone or damaged is downloaded again.
    pub fn post_cached(&mut self) -> bool {
        self.cached_meta = None;
        let Some(path) = self.image_path.as_ref().filter(|p| p.exists()) else {
            return false;
        };
        match fs::read(path).map(Download::new) {
            Ok(bytes) => match decode_cloud_jpeg(&bytes) {
                Ok(img) => {
                    info!(
                        width = img.width,
                        height = img.height,
                        path = %path.display(),
                        "loaded cached cloud image"
                    );
                    self.post(img);
                    self.cached_meta = self.meta_path.as_deref().and_then(load_cache_meta);
                    true
                }
                Err(e) => {
                    warn!(error = %e, "cached cloud image decode failed");
                    false
                }
            },
            Err(e) => {
                warn!(error = %e, "could not read cached cloud image");
                false
            }
        }
    }

    /// One freshness check, download, decode, cache, and post cycle.
    pub fn poll_once(&mut self) -> PollOutcome {
        let known_etag = self.cached_meta.as_ref().and_then(|m| m.etag.as_deref());
        let start = std::time::Instant::now();
        let fetched = match self.source.fetch_if_changed(known_etag) {
            Ok(Some(image)) => image,
            Ok(None) => return PollOutcome::Unchanged,
            Err(e) => {
                warn!(error = %e, "cloud fetch failed");
                return PollOutcome::Failed;
            }
        };

        // Before the decode and before the cache: the bytes are dropped with
        // no image, sidecar or ETag written, so the next poll is a download
        // rather than a 304 with nothing to post.
        if self
            .gate
            .as_ref()
            .is_some_and(|gate| !gate.load(Ordering::SeqCst))
        {
            info!(
                bytes = fetched.bytes.len(),
                "the cloud layer was switched off during the download, dropping it"
            );
            return PollOutcome::Abandoned;
        }

        info!(
            bytes = fetched.bytes.len(),
            elapsed_secs = format_args!("{:.1}", start.elapsed().as_secs_f64()),
            "downloaded cloud image"
        );

        // Decoded before anything is persisted. The sidecar is a claim that a
        // decodable image for its ETag is on disk, and a body that does not
        // decode (a captive portal answering 200 with an error page and an
        // ETag, say) must not leave that claim anywhere: on disk it defeats
        // `post_cached` and every later switch, and in memory it turns the
        // retry the backoff exists for into a 304 with nothing to post.
        // Failing here keeps the previous entry and the previous ETag, so the
        // retry is a genuine re-download.
        let img = match decode_cloud_jpeg(&fetched.bytes) {
            Ok(img) => img,
            Err(e) => {
                warn!(error = %e, "cloud image decode failed");
                return PollOutcome::Failed;
            }
        };
        info!(
            width = img.width,
            height = img.height,
            "decoded cloud image"
        );
        crate::memory::log_memory_usage("after cloud decode");

        let cached = self
            .image_path
            .as_deref()
            .is_some_and(|path| save_cache_image(&fetched.bytes, path));

        let meta = CacheMeta {
            etag: fetched.etag,
            last_modified: fetched.last_modified,
        };
        if let Some(path) = self.meta_path.as_deref() {
            // The sidecar goes only where its image went; `discard_cache_meta`
            // says why an entry must not keep one without the other.
            if cached {
                save_cache_meta(&meta, path);
            } else {
                discard_cache_meta(path);
            }
        }
        // Kept in memory whatever the disk did. The frame below is about to be
        // on the GPU, so a 304 on the next poll is the right answer either way,
        // and with no cache directory at all this is the only copy there is.
        self.cached_meta = Some(meta);

        self.post(img);
        PollOutcome::Updated
    }

    /// Post a map and its clear-sky background, the background first.
    ///
    /// Neither carries a generation: the two slots are never purged, so there
    /// is nothing for a stamp to protect.
    fn post(&self, img: DecodedImage) {
        let start = std::time::Instant::now();
        let background = cloud_haze::background(&img);
        info!(
            width = img.width,
            height = img.height,
            elapsed_ms = format_args!("{:.1}", start.elapsed().as_secs_f64() * 1000.0),
            "estimated the clear-sky background"
        );
        self.mailbox.post(DecodedTextureMessage {
            slot_index: self.slots.background,
            result: Ok(background),
            generation: None,
        });
        self.mailbox.post(DecodedTextureMessage {
            slot_index: self.slots.map,
            result: Ok(img),
            generation: None,
        });
        self.posted.set(true);
        (self.notify)();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::ScratchDir;

    #[test]
    fn load_cache_meta_nonexistent_returns_none() {
        let scratch = ScratchDir::new("cloud_meta_nonexistent");
        assert!(load_cache_meta(&scratch.join("meta.toml")).is_none());
    }

    /// The sidecar is written into a directory that does not exist yet, so the
    /// same test covers the parent creation the first save depends on.
    #[test]
    fn save_and_load_cache_meta_round_trip() {
        let scratch = ScratchDir::new("cloud_meta_roundtrip");
        let dir = scratch.join("nested");

        for (name, meta) in [
            (
                "both",
                CacheMeta {
                    etag: Some("\"abc123\"".to_owned()),
                    last_modified: Some("Thu, 01 Jan 2026 00:00:00 GMT".to_owned()),
                },
            ),
            (
                "etag_only",
                CacheMeta {
                    etag: Some("\"etag-only\"".to_owned()),
                    last_modified: None,
                },
            ),
            ("neither", CacheMeta::default()),
        ] {
            let path = dir.join(format!("{name}.toml"));
            save_cache_meta(&meta, &path);
            assert!(path.exists(), "{name}: the parent must be created");
            let loaded = load_cache_meta(&path).expect("should load saved meta");
            assert_eq!(loaded.etag, meta.etag, "{name}");
            assert_eq!(loaded.last_modified, meta.last_modified, "{name}");
        }
    }

    #[test]
    fn an_offered_width_is_its_own_variant() {
        for &width in &TEXTURE_RESOLUTIONS {
            assert_eq!(cloud_variant(width).0, width);
        }
    }

    #[test]
    fn every_variant_is_two_to_one() {
        for &width in &TEXTURE_RESOLUTIONS {
            let (w, h) = cloud_variant(width);
            assert_eq!(w, h * 2);
        }
    }

    #[test]
    fn a_width_the_set_does_not_offer_takes_the_widest_that_fits() {
        let mut offered = TEXTURE_RESOLUTIONS;
        offered.sort_unstable();
        let narrowest = offered[0];
        let widest = offered[offered.len() - 1];

        for below in [0, 1, narrowest - 1] {
            assert_eq!(
                cloud_variant(below),
                cloud_variant(narrowest),
                "nothing fits under {narrowest}, so the narrowest variant is what is left"
            );
        }
        assert_eq!(cloud_variant(widest + 1), cloud_variant(widest));
        for pair in offered.windows(2) {
            assert_eq!(
                cloud_variant(pair[1] - 1),
                cloud_variant(pair[0]),
                "a width just under {} belongs to {}",
                pair[1],
                pair[0]
            );
        }
    }

    #[test]
    fn resolve_cloud_url_without_override_names_the_variant() {
        for &width in &TEXTURE_RESOLUTIONS {
            let (w, h) = cloud_variant(width);
            let url = resolve_cloud_url(None, width);
            assert_eq!(url, variant_cloud_url(width));
            assert!(url.contains(&format!("{w}x{h}")), "unexpected URL: {url}");
        }
    }

    #[test]
    fn environment_override_wins_over_the_variant() {
        for resolution in TEXTURE_RESOLUTIONS {
            assert_eq!(
                resolve_cloud_url(Some("http://127.0.0.1:8080/clouds.jpg"), resolution),
                "http://127.0.0.1:8080/clouds.jpg"
            );
        }
    }

    #[test]
    fn each_variant_has_its_own_cache_entry() {
        let dir = PathBuf::from("C:/tmp/sunlit");
        let mut seen = std::collections::HashSet::new();
        for &width in &TEXTURE_RESOLUTIONS {
            let (image, meta) = cache_paths(Some(&dir), &cache_stem(cloud_variant(width), false));
            let image = image.expect("a cache dir was given");
            let meta = meta.expect("a cache dir was given");
            assert_ne!(image, meta);
            assert!(seen.insert(image), "two variants share a JPEG path");
            assert!(seen.insert(meta), "two variants share a meta path");
        }
    }

    #[test]
    fn the_environment_override_gets_a_cache_entry_of_its_own() {
        let overridden = cache_stem(cloud_variant(4096), true);
        for &width in &TEXTURE_RESOLUTIONS {
            assert_ne!(cache_stem(cloud_variant(width), false), overridden);
        }
        // And one entry whatever the resolution, since the URL is the same.
        for &width in &TEXTURE_RESOLUTIONS {
            assert_eq!(cache_stem(cloud_variant(width), true), overridden);
        }
    }

    #[test]
    fn no_cache_directory_means_no_cache_paths() {
        let (image, meta) = cache_paths(None, &cache_stem(cloud_variant(4096), false));
        assert!(image.is_none());
        assert!(meta.is_none());
    }

    #[test]
    fn resolve_poll_interval_without_override_uses_constant() {
        assert_eq!(resolve_poll_interval(None), POLL_INTERVAL);
    }

    #[test]
    fn resolve_poll_interval_parses_seconds() {
        assert_eq!(resolve_poll_interval(Some("5")), Duration::from_secs(5));
        assert_eq!(resolve_poll_interval(Some(" 42 ")), Duration::from_secs(42));
    }

    #[test]
    fn resolve_poll_interval_rejects_invalid_values() {
        for value in ["0", "-1", "abc", "1.5", ""] {
            assert_eq!(
                resolve_poll_interval(Some(value)),
                POLL_INTERVAL,
                "expected fallback for {value:?}"
            );
        }
    }

    #[test]
    fn decode_cloud_jpeg_invalid_bytes() {
        let result = decode_cloud_jpeg(&[0, 1, 2, 3]);
        assert!(result.is_err());
    }

    #[test]
    fn decode_cloud_jpeg_valid_minimal() {
        let mut buf = std::io::Cursor::new(Vec::new());
        let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([128, 64, 32, 255]));
        let rgb_img = image::DynamicImage::ImageRgba8(img).into_rgb8();
        rgb_img
            .write_to(&mut buf, image::ImageFormat::Jpeg)
            .expect("should encode minimal JPEG");

        let result = decode_cloud_jpeg(buf.get_ref());
        assert!(result.is_ok());
        let decoded = result.unwrap();
        assert_eq!(decoded.width, 2);
        assert_eq!(decoded.height, 2);
        assert_eq!(decoded.channels, Channels::Red);
        assert_eq!(decoded.pixels.len(), 2 * 2);
    }

    /// The overlay keeps the channel the shader samples, red, rather than a
    /// luminance, which for this color would be about 75.
    #[test]
    fn a_decoded_cloud_image_is_its_red_channel() {
        let mut buf = std::io::Cursor::new(Vec::new());
        let img = image::RgbImage::from_pixel(8, 8, image::Rgb([128, 64, 32]));
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut buf, image::ImageFormat::Png)
            .expect("encode");

        let decoded = decode_cloud_jpeg(buf.get_ref()).expect("a decode");
        assert!(
            decoded.pixels.iter().all(|&red| red == 128),
            "{:?}",
            decoded.pixels
        );

        let mut buf = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageLuma8(image::GrayImage::from_pixel(8, 8, image::Luma([77])))
            .write_to(&mut buf, image::ImageFormat::Png)
            .expect("encode");
        let decoded = decode_cloud_jpeg(buf.get_ref()).expect("a decode");
        assert!(
            decoded.pixels.iter().all(|&gray| gray == 77),
            "{:?}",
            decoded.pixels
        );
    }

    // -----------------------------------------------------------------------
    // CloudUpdater against a scripted source
    // -----------------------------------------------------------------------

    /// A source that serves a fixed image and flips its `ETag` on demand, so the
    /// updater's freshness logic can be tested without a server.
    struct ScriptedSource {
        jpeg: Vec<u8>,
        version: std::sync::atomic::AtomicU64,
        fetches: std::sync::atomic::AtomicU64,
        /// Number of upcoming calls that report a transport error.
        failures: std::sync::atomic::AtomicU64,
        /// Number of upcoming calls that serve a body that is not a JPEG.
        corrupt: std::sync::atomic::AtomicU64,
        /// Every URL this source has been pointed at, in order.
        retargets: std::sync::Mutex<Vec<String>>,
    }

    impl ScriptedSource {
        fn new() -> Self {
            let mut buf = std::io::Cursor::new(Vec::new());
            let img = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
                4,
                2,
                image::Rgba([200, 200, 200, 255]),
            ))
            .into_rgb8();
            img.write_to(&mut buf, image::ImageFormat::Jpeg)
                .expect("encode fixture");
            Self {
                jpeg: buf.into_inner(),
                version: std::sync::atomic::AtomicU64::new(1),
                fetches: std::sync::atomic::AtomicU64::new(0),
                failures: std::sync::atomic::AtomicU64::new(0),
                corrupt: std::sync::atomic::AtomicU64::new(0),
                retargets: std::sync::Mutex::new(Vec::new()),
            }
        }

        fn retargets(&self) -> Vec<String> {
            self.retargets.lock().expect("retarget log").clone()
        }

        /// Drop the retarget construction performed, so a test can talk about
        /// the ones a switch performs.
        fn forget_retargets(&self) {
            self.retargets.lock().expect("retarget log").clear();
        }

        /// Make the next `count` calls fail, as an offline service would.
        fn fail_next(&self, count: u64) {
            self.failures
                .store(count, std::sync::atomic::Ordering::SeqCst);
        }

        /// Make the next `count` calls serve a body that is not a JPEG, as a
        /// captive portal answering 200 with an error page would.
        fn corrupt_next(&self, count: u64) {
            self.corrupt
                .store(count, std::sync::atomic::Ordering::SeqCst);
        }

        fn publish(&self) {
            self.version
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }

        fn fetches(&self) -> u64 {
            self.fetches.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    impl CloudSource for ScriptedSource {
        fn fetch_if_changed(&self, known_etag: Option<&str>) -> Result<Option<CloudImage>, String> {
            if self
                .failures
                .try_update(
                    std::sync::atomic::Ordering::SeqCst,
                    std::sync::atomic::Ordering::SeqCst,
                    |n| (n > 0).then(|| n - 1),
                )
                .is_ok()
            {
                return Err("scripted transport failure".to_owned());
            }
            let current = format!(
                "v{}",
                self.version.load(std::sync::atomic::Ordering::SeqCst)
            );
            if known_etag == Some(current.as_str()) {
                return Ok(None);
            }
            self.fetches
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let bytes = if self
                .corrupt
                .try_update(
                    std::sync::atomic::Ordering::SeqCst,
                    std::sync::atomic::Ordering::SeqCst,
                    |n| (n > 0).then(|| n - 1),
                )
                .is_ok()
            {
                b"an error page, not a JPEG".to_vec()
            } else {
                self.jpeg.clone()
            };
            Ok(Some(CloudImage {
                bytes: Download::new(bytes),
                etag: Some(current),
                last_modified: None,
            }))
        }

        fn describe(&self) -> String {
            "scripted".to_owned()
        }

        fn retarget(&self, url: &str) {
            self.retargets
                .lock()
                .expect("retarget log")
                .push(url.to_owned());
        }
    }

    use super::super::cloud_source::CloudImage;

    const SLOTS: CloudSlots = CloudSlots {
        map: 3,
        background: 4,
    };
    const SLOT_COUNT: usize = 5;

    /// Take everything parked and count the maps, each of which must have come
    /// with a background of the grid's size.
    fn maps_posted(mailbox: &TextureMailbox) -> usize {
        let posted = mailbox.take_all();
        let in_slot = |slot| posted.iter().filter(|m| m.slot_index == slot).count();
        let (maps, backgrounds) = (in_slot(SLOTS.map), in_slot(SLOTS.background));
        assert_eq!(maps, backgrounds, "a map without its background");
        assert_eq!(maps + backgrounds, posted.len(), "a post to another slot");
        for message in posted.iter().filter(|m| m.slot_index == SLOTS.background) {
            let image = message
                .result
                .as_ref()
                .expect("a background is never an error");
            assert_eq!(
                (image.width as usize, image.height as usize),
                (cloud_haze::GRID_WIDTH, cloud_haze::GRID_HEIGHT)
            );
        }
        maps
    }

    fn updater_for(source: Arc<ScriptedSource>, mailbox: &TextureMailbox) -> CloudUpdater {
        CloudUpdater::with_override(
            source,
            mailbox.clone(),
            no_notify(),
            SLOTS,
            None,
            DEFAULT_TEXTURE_RESOLUTION,
            None,
        )
    }

    // -----------------------------------------------------------------------
    // RetryBackoff
    // -----------------------------------------------------------------------

    #[test]
    fn backoff_starts_short_and_doubles() {
        let mut backoff = RetryBackoff::new();
        assert_eq!(backoff.fail(), INITIAL_RETRY_DELAY);
        assert_eq!(backoff.fail(), INITIAL_RETRY_DELAY * 2);
        assert_eq!(backoff.fail(), INITIAL_RETRY_DELAY * 4);
    }

    #[test]
    fn backoff_saturates_at_the_ceiling() {
        let mut backoff = RetryBackoff::new();
        for _ in 0..20 {
            backoff.fail();
        }
        assert_eq!(backoff.delay(), MAX_RETRY_DELAY);
        assert_eq!(backoff.fail(), MAX_RETRY_DELAY);
    }

    #[test]
    fn backoff_resets_after_a_success() {
        let mut backoff = RetryBackoff::new();
        backoff.fail();
        backoff.fail();
        assert_ne!(backoff.delay(), INITIAL_RETRY_DELAY);
        backoff.reset();
        assert_eq!(backoff.delay(), INITIAL_RETRY_DELAY);
    }

    // -----------------------------------------------------------------------
    // CloudUpdater
    // -----------------------------------------------------------------------

    /// One pass of the lifecycle the cloud worker runs: the first poll
    /// downloads and posts, the polls after it revalidate into a 304 and post
    /// nothing, and a new publication upstream is downloaded and posted again.
    #[test]
    fn updater_downloads_then_revalidates_then_republishes() {
        let source = Arc::new(ScriptedSource::new());
        let mailbox = TextureMailbox::new(SLOT_COUNT);
        let mut updater = updater_for(Arc::clone(&source), &mailbox);

        assert_eq!(updater.poll_once(), PollOutcome::Updated);
        assert_eq!(maps_posted(&mailbox), 1);

        assert_eq!(updater.poll_once(), PollOutcome::Unchanged);
        assert_eq!(updater.poll_once(), PollOutcome::Unchanged);
        assert_eq!(
            source.fetches(),
            1,
            "only the changed version is downloaded"
        );
        assert!(mailbox.take_all().is_empty());

        source.publish();
        assert_eq!(updater.poll_once(), PollOutcome::Updated);
        assert_eq!(source.fetches(), 2);
        assert_eq!(maps_posted(&mailbox), 1);
    }

    /// A failure posts nothing and leaves the freshness the last success
    /// established, so the recovery is an ordinary poll and the poll after it
    /// can still short-circuit on a 304.
    #[test]
    fn updater_reports_failure_and_recovers() {
        let source = Arc::new(ScriptedSource::new());
        let mailbox = TextureMailbox::new(SLOT_COUNT);
        let mut updater = updater_for(Arc::clone(&source), &mailbox);

        assert_eq!(updater.poll_once(), PollOutcome::Updated);
        mailbox.take_all();

        source.fail_next(2);
        assert_eq!(updater.poll_once(), PollOutcome::Failed);
        assert_eq!(updater.poll_once(), PollOutcome::Failed);
        assert!(
            mailbox.take_all().is_empty(),
            "a failed poll must not post a frame"
        );

        assert_eq!(
            updater.poll_once(),
            PollOutcome::Unchanged,
            "the ETag that worked is still the one on file"
        );

        source.publish();
        assert_eq!(updater.poll_once(), PollOutcome::Updated);
        assert_eq!(maps_posted(&mailbox), 1, "the recovery posts a frame");
    }

    #[test]
    fn updater_notifies_after_posting() {
        let source = Arc::new(ScriptedSource::new());
        let mailbox = TextureMailbox::new(SLOT_COUNT);
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let notify: NotifyFn = Arc::new(move || {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        let mut updater = CloudUpdater::with_override(
            source,
            mailbox,
            notify,
            SLOTS,
            None,
            DEFAULT_TEXTURE_RESOLUTION,
            None,
        );

        updater.poll_once();
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn updater_without_a_cache_dir_posts_nothing_from_disk() {
        let source = Arc::new(ScriptedSource::new());
        let mailbox = TextureMailbox::new(SLOT_COUNT);
        let mut updater = updater_for(source, &mailbox);
        assert!(!updater.post_cached());
        assert!(mailbox.take_all().is_empty());
    }

    #[test]
    fn updater_round_trips_through_the_disk_cache() {
        let scratch = ScratchDir::new("cloud_updater_cache");
        let dir = scratch.path();
        let source = Arc::new(ScriptedSource::new());
        let mailbox = TextureMailbox::new(SLOT_COUNT);

        let mut first = cached_updater(&source, &mailbox, dir, DEFAULT_TEXTURE_RESOLUTION);
        first.poll_once();
        mailbox.take_all();

        // A fresh updater reads the ETag back and does not re-download.
        let mut second = cached_updater(&source, &mailbox, dir, DEFAULT_TEXTURE_RESOLUTION);
        assert!(second.post_cached(), "the cached JPEG should decode");
        assert_eq!(maps_posted(&mailbox), 1);
        assert_eq!(second.poll_once(), PollOutcome::Unchanged);
        assert_eq!(source.fetches(), 1);
    }

    /// A sidecar whose image is gone or does not decode claims nothing: the
    /// poll after a restart, or after a switch back, downloads the image again.
    #[test]
    fn a_cached_image_that_is_gone_or_damaged_is_downloaded_again() {
        type Damage = fn(&Path);
        let damages: [(&str, Damage); 3] = [
            ("gone", |image| fs::remove_file(image).expect("remove")),
            ("truncated", |image| {
                let bytes = fs::read(image).expect("the image");
                fs::write(image, &bytes[..20]).expect("truncate");
            }),
            ("empty", |image| fs::write(image, b"").expect("empty")),
        ];
        let (widest, narrowest) = widest_and_narrowest();
        for (name, damage) in damages {
            let scratch = ScratchDir::new(&format!("cloud_damaged_{name}"));
            let image = scratch.join(&format!("{}.jpg", cache_stem(cloud_variant(widest), false)));
            let source = Arc::new(ScriptedSource::new());
            let mailbox = TextureMailbox::new(SLOT_COUNT);
            let mut updater = cached_updater(&source, &mailbox, scratch.path(), widest);
            assert_eq!(updater.poll_once(), PollOutcome::Updated);

            damage(&image);
            let mut restarted = cached_updater(&source, &mailbox, scratch.path(), widest);
            assert!(!restarted.post_cached(), "{name}");
            assert_eq!(restarted.poll_once(), PollOutcome::Updated, "{name}");

            damage(&image);
            updater.set_resolution(narrowest);
            updater.set_resolution(widest);
            assert_eq!(updater.poll_once(), PollOutcome::Updated, "{name}");

            damage(&image);
            let mut unposted = cached_updater(&source, &mailbox, scratch.path(), widest);
            assert_eq!(unposted.poll_once(), PollOutcome::Updated, "{name}");
        }
    }

    /// A download that comes back while the gate is closed is dropped with
    /// nothing decoded, posted or written, so the next poll with the gate open
    /// downloads it again rather than revalidating into a 304.
    #[test]
    fn a_download_returning_through_a_closed_gate_leaves_nothing_behind() {
        let scratch = ScratchDir::new("cloud_updater_gate");
        let dir = scratch.path();
        let source = Arc::new(ScriptedSource::new());
        let mailbox = TextureMailbox::new(SLOT_COUNT);
        let gate = Arc::new(AtomicBool::new(false));
        let mut updater = cached_updater(&source, &mailbox, dir, DEFAULT_TEXTURE_RESOLUTION);
        updater.set_gate(Arc::clone(&gate));

        assert_eq!(updater.poll_once(), PollOutcome::Abandoned);
        assert_eq!(source.fetches(), 1);
        assert!(mailbox.take_all().is_empty(), "something was posted");
        assert!(!updater.has_posted());
        assert_eq!(
            std::fs::read_dir(dir).expect("the cache directory").count(),
            0,
            "something was written to the cache"
        );

        gate.store(true, Ordering::SeqCst);
        assert_eq!(updater.poll_once(), PollOutcome::Updated);
        assert_eq!(source.fetches(), 2, "the open gate downloads again");
        assert_eq!(maps_posted(&mailbox), 1);
    }

    /// An updater on a disk cache at a chosen resolution.
    fn cached_updater(
        source: &Arc<ScriptedSource>,
        mailbox: &TextureMailbox,
        dir: &Path,
        resolution: u32,
    ) -> CloudUpdater {
        CloudUpdater::with_override(
            Arc::clone(source) as Arc<dyn CloudSource>,
            mailbox.clone(),
            no_notify(),
            SLOTS,
            Some(dir.to_path_buf()),
            resolution,
            None,
        )
    }

    // -----------------------------------------------------------------------
    // Following the texture resolution
    // -----------------------------------------------------------------------

    #[test]
    fn construction_points_the_source_at_the_variant_it_will_cache_under() {
        let source = Arc::new(ScriptedSource::new());
        let mailbox = TextureMailbox::new(SLOT_COUNT);
        let _updater = CloudUpdater::with_override(
            Arc::clone(&source) as Arc<dyn CloudSource>,
            mailbox,
            no_notify(),
            SLOTS,
            None,
            8192,
            None,
        );
        let retargets = source.retargets();
        assert_eq!(retargets.len(), 1, "expected one retarget: {retargets:?}");
        assert!(
            retargets[0].contains("8192x4096"),
            "unexpected URL: {}",
            retargets[0]
        );
    }

    #[test]
    fn an_overridden_url_is_the_one_source_at_every_resolution() {
        let scratch = ScratchDir::new("cloud_override");
        let source = Arc::new(ScriptedSource::new());
        let mailbox = TextureMailbox::new(SLOT_COUNT);
        let url = "http://127.0.0.1:8080/clouds.jpg";
        let mut updater = CloudUpdater::with_override(
            Arc::clone(&source) as Arc<dyn CloudSource>,
            mailbox,
            no_notify(),
            SLOTS,
            Some(scratch.path().to_path_buf()),
            8192,
            Some(url.to_owned()),
        );
        assert_eq!(updater.poll_once(), PollOutcome::Updated);
        assert!(!updater.set_resolution(2048));
        assert_eq!(updater.poll_once(), PollOutcome::Unchanged);
        assert_eq!(source.retargets(), [url]);
        let stem = cache_stem(cloud_variant(2048), true);
        assert!(scratch.join(&format!("{stem}.jpg")).is_file());
    }

    #[test]
    fn set_resolution_points_the_source_at_the_new_variant() {
        let source = Arc::new(ScriptedSource::new());
        let mailbox = TextureMailbox::new(SLOT_COUNT);
        let mut updater = updater_for(Arc::clone(&source), &mailbox);
        source.forget_retargets();

        updater.set_resolution(2048);
        let retargets = source.retargets();
        assert_eq!(retargets.len(), 1, "expected one retarget: {retargets:?}");
        assert!(
            retargets[0].contains("2048x1024"),
            "unexpected URL: {}",
            retargets[0]
        );
    }

    /// The worker calls `set_resolution` before every poll, so a resolution
    /// that leaves the variant where it is has to cost neither a retarget nor a
    /// cache reload. That covers both the same width again and a different
    /// width that shares the variant.
    #[test]
    fn a_resolution_that_keeps_the_variant_does_not_retarget() {
        let source = Arc::new(ScriptedSource::new());
        let mailbox = TextureMailbox::new(SLOT_COUNT);
        let mut updater = updater_for(Arc::clone(&source), &mailbox);
        source.forget_retargets();

        for _ in 0..3 {
            updater.set_resolution(DEFAULT_TEXTURE_RESOLUTION);
        }
        assert_eq!(source.retargets(), [] as [String; 0]);

        let shared = DEFAULT_TEXTURE_RESOLUTION + 1;
        assert_eq!(
            cloud_variant(shared),
            cloud_variant(DEFAULT_TEXTURE_RESOLUTION)
        );
        updater.set_resolution(shared);
        assert_eq!(source.retargets(), [] as [String; 0]);
    }

    /// The widest and narrowest widths on offer, which is what a switch has to
    /// move between for the two entries to be distinct.
    fn widest_and_narrowest() -> (u32, u32) {
        let mut offered = TEXTURE_RESOLUTIONS;
        offered.sort_unstable();
        (offered[offered.len() - 1], offered[0])
    }

    /// An image that could not be cached must leave no freshness claim behind,
    /// including one an earlier poll left there.
    ///
    /// The write is made to fail by putting a directory where the JPEG goes,
    /// which fails on both platforms and, unlike an unwritable parent, leaves
    /// the sidecar beside it perfectly writable. That is what makes the two
    /// halves separable here.
    #[test]
    fn an_image_that_could_not_be_cached_leaves_no_freshness_claim() {
        let scratch = ScratchDir::new("cloud_failed_image_write");
        let dir = scratch.path();
        let stem = cache_stem(cloud_variant(8192), false);
        let image = dir.join(format!("{stem}.jpg"));
        let meta = dir.join(format!("{stem}_meta.toml"));

        let source = Arc::new(ScriptedSource::new());
        let mailbox = TextureMailbox::new(SLOT_COUNT);
        let mut updater = cached_updater(&source, &mailbox, dir, 8192);

        // A healthy poll first, so there is an entry for the failure to have to
        // clear rather than merely decline to create.
        assert_eq!(updater.poll_once(), PollOutcome::Updated);
        mailbox.take_all();
        assert!(image.is_file() && meta.is_file());

        fs::remove_file(&image).expect("remove the cached image");
        fs::create_dir(&image).expect("occupy the image path with a directory");
        source.publish();

        assert_eq!(
            updater.poll_once(),
            PollOutcome::Updated,
            "a cache that cannot be written must not stop the frame reaching the screen"
        );
        assert_eq!(maps_posted(&mailbox), 1);
        assert!(
            !meta.is_file(),
            "an ETag was recorded for an image that is not on disk"
        );

        // A restart is a fresh updater reading that entry: it has to download
        // rather than revalidate into a 304 with nothing to post.
        let mut restarted = cached_updater(&source, &mailbox, dir, 8192);
        assert!(!restarted.post_cached(), "there is no image to post");
        assert_eq!(restarted.poll_once(), PollOutcome::Updated);
        assert_eq!(source.fetches(), 3);
    }

    #[test]
    fn an_undecodable_body_leaves_no_freshness_claim() {
        let scratch = ScratchDir::new("cloud_undecodable_body");
        let dir = scratch.path();
        let stem = cache_stem(cloud_variant(8192), false);
        let image = dir.join(format!("{stem}.jpg"));
        let meta = dir.join(format!("{stem}_meta.toml"));

        let source = Arc::new(ScriptedSource::new());
        let mailbox = TextureMailbox::new(SLOT_COUNT);
        let mut updater = cached_updater(&source, &mailbox, dir, 8192);

        assert_eq!(updater.poll_once(), PollOutcome::Updated);
        mailbox.take_all();
        let good_image = fs::read(&image).expect("the healthy poll cached its image");
        let good_meta = fs::read(&meta).expect("and its sidecar");

        source.publish();
        source.corrupt_next(1);
        assert_eq!(
            updater.poll_once(),
            PollOutcome::Failed,
            "a body that does not decode is a failed poll, not an update"
        );
        assert!(mailbox.take_all().is_empty());
        assert_eq!(
            fs::read(&image).expect("the last good image stays"),
            good_image
        );
        assert_eq!(
            fs::read(&meta).expect("with the sidecar that matches it"),
            good_meta
        );

        assert_eq!(
            updater.poll_once(),
            PollOutcome::Updated,
            "the retry must re-download, not revalidate into a 304"
        );
        assert_eq!(maps_posted(&mailbox), 1);
        assert_eq!(source.fetches(), 3);
    }

    #[test]
    fn a_switch_with_nothing_cached_and_no_network_posts_nothing() {
        let scratch = ScratchDir::new("cloud_switch_offline");
        let source = Arc::new(ScriptedSource::new());
        let mailbox = TextureMailbox::new(SLOT_COUNT);

        let mut updater = cached_updater(&source, &mailbox, scratch.path(), 8192);
        assert_eq!(updater.poll_once(), PollOutcome::Updated);
        mailbox.take_all();

        source.fail_next(1);
        updater.set_resolution(2048);
        assert_eq!(updater.poll_once(), PollOutcome::Failed);
        assert!(
            mailbox.take_all().is_empty(),
            "nothing to post means nothing posted, so the old overlay stays"
        );
    }

    #[test]
    fn each_variant_keeps_its_own_cached_image_and_a_switch_back_shows_it() {
        let scratch = ScratchDir::new("cloud_variant_cache");
        let (widest, narrowest) = widest_and_narrowest();
        let source = Arc::new(ScriptedSource::new());
        let mailbox = TextureMailbox::new(SLOT_COUNT);

        let mut updater = cached_updater(&source, &mailbox, scratch.path(), widest);
        assert_eq!(updater.poll_once(), PollOutcome::Updated);
        mailbox.take_all();

        // Down to a variant with nothing on disk: the switch posts nothing,
        // which is what leaves the wide overlay up while the download runs, and
        // the ETag that satisfied the wide variant must not satisfy this one.
        updater.set_resolution(narrowest);
        assert!(
            mailbox.take_all().is_empty(),
            "a variant with no cache entry has nothing to post"
        );
        assert_eq!(
            updater.poll_once(),
            PollOutcome::Updated,
            "the new variant must be fetched, not served from the old entry"
        );
        assert_eq!(source.fetches(), 2);
        mailbox.take_all();

        // Back up, inside the upstream refresh window: the wide entry is still
        // on disk with its own ETag.
        updater.set_resolution(widest);
        assert_eq!(
            maps_posted(&mailbox),
            1,
            "the switch must post the cached wide image"
        );
        assert_eq!(
            updater.poll_once(),
            PollOutcome::Unchanged,
            "the entry is still fresh, so the poll posts nothing"
        );
        assert_eq!(source.fetches(), 2, "and costs no third download");
    }
}
