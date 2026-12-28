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
