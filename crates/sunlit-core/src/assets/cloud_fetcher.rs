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
mod tests;
