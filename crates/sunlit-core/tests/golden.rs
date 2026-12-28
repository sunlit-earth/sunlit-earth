//! Golden-image tests and the contact sheet.
//!
//! Each case renders a fixed `SceneParams` at a fixed size, most of them with
//! the procedural grid texture and the rest with a committed cube of the real
//! Earth, so nothing depends on the Git LFS assets, the clock, or the network.
//! The references are compared with a perceptual tolerance rather than
//! exactly: the existing behavioral-invariant convention exists because float
//! and filtering differences across adapters are real.
//!
//! All of these force the software adapter where the platform has one, so a
//! developer machine with a discrete GPU and a CI runner with WARP compare
//! against the same references.
//!
//! References live one directory per adapter, named by
//! `sunlit_core::wgpu_init::adapter_key`: `tests/golden/warp/`,
//! `tests/golden/lavapipe/`, `tests/golden/metal/`. That is about preserving
//! the tolerance for what it is meant to catch rather than spending it on the
//! difference between two correct rasterizers; the measurement and the argument
//! are on `adapter_key`.
//!
//! An adapter this repository has never generated references for skips rather
//! than fails, which is what lets a new platform land before its reference set
//! exists. Which adapters those are is not inferred from the filesystem but
//! listed in `GENERATED_ADAPTERS`, so a known adapter whose directory has gone
//! missing fails instead of quietly testing nothing. A directory that exists
//! but is missing one case fails too, every time it runs: the render is written
//! somewhere untracked for review and never into the tracked tree, so blessing
//! a new case stays a deliberate act.
//!
//! Regenerate with `SUNLIT_EARTH_UPDATE_GOLDEN=1 cargo test -p sunlit-core
//! --test golden`, on a machine using the adapter you are generating for.
//! Review the diff by eye before committing it: that is the whole point of a
//! golden test.
//!
//! The measured differences that decide each case's window and each turned-up
//! parameter are tabulated in `docs/testing.md`.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{LazyLock, Mutex, MutexGuard};

use rayon::prelude::*;
use sunlit_core::assets::cube_layout::CubeTextures;
use sunlit_core::assets::tiles::{self, Geometry, PackKind};
use sunlit_core::color::Rgb8;
use sunlit_core::engine::{EngineCommand, EngineConfig, EngineHandle};
use sunlit_core::params::SceneParams;
use sunlit_core::scene::camera::{CameraParams, PRESETS};

mod support;
#[path = "../src/test_support.rs"]
mod test_support;

use support::{MEAN_TOLERANCE, OUTLIER_FRACTION, OUTLIER_THRESHOLD, compare, settings_for_output};

/// The texture mode that draws the day surface alone, as `texture_index`
/// spells it.
const DAY_MODE: i32 = 1;

/// The texture mode that blends the day and night surfaces.
const BLEND_MODE: i32 = 3;

/// What the engine cuts the Earth fixture's 256 texel faces to. The face, the
/// floor and the mask are an eighth of the shipped ones and the levels the
/// same, the tile a quarter, so a face has 8 cells a side rather than 16, and
/// the gutter half, 4, the smallest that keeps a layer whole blocks at both of
/// its levels.
const EARTH_GEOMETRY: Geometry = Geometry {
    face: 256,
    levels: 2,
    tile: 32,
    gutter: 4,
    floor: 64,
    mask: 128,
};

/// Golden images are small on purpose: they live in git.
const WIDTH: u32 = 512;
const HEIGHT: u32 = 256;

/// Adapter keys this repository ships reference sets for.
///
/// This list is what separates "no references have ever been generated for this
/// adapter" from "the references went missing". Without it both look identical
/// from inside the test, and the second one passes. Any drift in `adapter_key`
/// output (a Mesa driver that renames itself, a different macOS device name, a
/// renamed backend) would otherwise delete the golden suite on that platform
/// without a single red test.
///
/// Adding a reference directory means adding its key here.
const GENERATED_ADAPTERS: &[&str] = &["warp", "lavapipe", "metal"];

/// Marker line naming the adapter this run compared against.
///
/// Printed unconditionally by every case, because a skip is invisible in a
/// passing run otherwise: libtest captures the output of tests that pass, which
/// is why CI runs the suite with `--show-output`. `golden.yml` also reads this
/// line to learn which reference directory it just regenerated.
fn announce_adapter(adapter_key: &str) {
    println!("golden adapter key: {adapter_key}");
}

/// Whether an adapter with no reference directory is allowed to skip.
fn assert_directory_may_be_absent(adapter_key: &str, dir: &Path) {
    assert!(
        !GENERATED_ADAPTERS.contains(&adapter_key),
        "adapter {adapter_key} is one this repository ships golden references for, \
         but {} does not exist. Either the references were lost, or `adapter_key` \
         now reports something different for this adapter. Do not silence this by \
         regenerating blindly: work out which of the two happened first.",
        dir.display()
    );
}

/// One engine, shared by every case: it owns a wgpu device, and creating
/// several concurrently crashes on Windows.
static ENGINE: LazyLock<Mutex<EngineHandle>> = LazyLock::new(|| {
    let mut config = EngineConfig::headless((WIDTH, HEIGHT));
    // Force WARP so the references are adapter-independent in practice. This
    // matches the `headless` default but is stated explicitly, because the
    // correctness of the checked-in references depends on it.
    config.force_software = true;
    config.preview_enabled = false;
    config.params = base_params();
    // The Moon's slot points at a generated fixture rather than at the 1024
    // pixel asset, which is Git LFS and may not be there. Every case therefore
    // renders with a Moon wherever the sky puts one at the pinned instant,
    // which is what makes the default-on Moon visible to this suite at all
    // instead of quietly absent from it.
    //
    //
    // The surface is the Earth fixture's cube, cut into packs in a cache of
    // this target's own. It is there for the orientation case and the three
    // polar cases, which are about it, and for the cloud cases: the layer is
    // shaded against the sun, so pinning it wants a mode that is, and blend
    // mode is the only one. Every other case renders the grid, which reads
    // none of it.
    let tmp = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let textures = tmp.join("golden-earth");
    test_support::write_earth_fixture(&textures);
    config.cube_textures = CubeTextures::resolve(&textures);
    config.tile_geometry = EARTH_GEOMETRY;
    config.cache_dir = Some(tmp.join("golden-cache"));
    // Every pack is built before the engine starts, so a case dated in another
    // month draws that month's floor and waits for its tiles. A pack still
    // being built would leave the floor drawn before in its place.
    let cancel = AtomicBool::new(false);
    let kinds: Vec<PackKind> = PackKind::all().collect();
    kinds.par_iter().for_each(|&kind| {
        tiles::ensure_pack(
            &tmp.join("golden-cache"),
            kind,
            &config.cube_textures,
            &EARTH_GEOMETRY,
            &cancel,
        )
        .expect("build the Earth fixture's pack");
        let pack = tiles::Pack::open(&tiles::pack_path(&tmp.join("golden-cache"), kind))
            .expect("open the Earth fixture's pack");
        let expected = match kind {
            PackKind::Day(_) => Some(test_support::EARTH_FIXTURE_OCEAN[0]),
            PackKind::Night => Some(test_support::EARTH_FIXTURE_OCEAN[1]),
            PackKind::Mask => None,
        };
        if let Some([r, g, b]) = expected {
            assert_eq!(
                pack.ocean(),
                [r, g, b, 255],
                "the {kind:?} pack's ocean color is not the one `base_params` draws it at"
            );
        }
    });
    assert!(
        config.takes_cube(),
        "the golden engine draws its surface from the Earth fixture's cube"
    );
    // The tiles arrive in the background, and a case's export waits for every
    // tile its own view wants and draws under its own cap, so what the cases
    // before it left resident does not reach its picture.
    config.texture_paths = vec![
        Some(support::write_moon_fixture(tmp)),
        Some(support::write_panorama_bands_fixture(tmp)),
    ];
    // The cloud slot comes from the fetcher rather than from a path, so without
    // a source no case here could draw a cloud pixel at all; `base_params`
    // turns the layer off for every case that is not about it.
    config.cloud = Some(std::sync::Arc::new(support::FixtureClouds::bands()));
    Mutex::new(
        sunlit_core::engine::start(config).expect("the golden suite needs a working adapter"),
    )
});

fn engine() -> MutexGuard<'static, EngineHandle> {
    ENGINE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Parameters shared by every case: the grid texture, no multisampling, and a
/// fixed date and time so the terminator never moves.
fn base_params() -> SceneParams {
    let mut params = SceneParams {
        texture_index: 0,
        sample_count: 1,
        // Fill the frame. At the default zoom the globe is small enough that
        // limb effects land on a handful of pixels and no tolerance can tell
        // them apart from noise.
        camera: CameraParams {
            zoom: 0.26,
            ..CameraParams::default()
        },
        // Off for every case but the two that are about it. The layer covers
        // the whole frame by construction, so leaving it on would move all
        // eleven other references and bury what each of them is for under one
        // background; the two panorama cases switch it on, and its own engine
        // cases pin what a golden cannot see anyway.
        milky_way_intensity: 0.0,
        // Off for the same reason, and it has to be said explicitly now that
        // the engine has a cloud source: the layer covers half the frame. Both
        // hemispheres, because either one alone still draws the layer.
        cloud_opacity: 0.0,
        cloud_opacity_night: 0.0,
        // Camera mode is pinned off rather than left at its default for the
        // same reason: the aperture spikes and the ghosts reach outside the
        // glare's cone and would put streaks and blobs in every reference with
        // a Sun anywhere near the frame.
        sun_flare: 0.0,
        // The Earth fixture's own fills, at which the ocean colors move
        // nothing, so every case draws the surface as the textures have it.
        day_ocean_color: Rgb8::from(test_support::EARTH_FIXTURE_OCEAN[0]),
        night_ocean_color: Rgb8::from(test_support::EARTH_FIXTURE_OCEAN[1]),
        // Every case is written in the units the renderer takes, which is what
        // the references were made at, and `render` turns them into settings
        // for the frame. This is the horizontal sky the references have.
        sky_fov: 140.0,
        ..SceneParams::default()
    };
    params.time = sunlit_core::scene::scene_time::SceneTime::fixed(
        time::macros::datetime!(2026-06-21 12:00 UTC),
    );
    params
}

/// The part of a rendered frame a case is compared over.
///
/// Most cases compare the whole frame, and three do not. Each of the three is
/// arithmetic rather than taste, and all three are the same arithmetic: a thing
/// a few dozen pixels across cannot move a 512 by 256 frame past a tolerance
/// meant for a whole picture, so a full-frame reference would go on passing
/// with the feature deleted while the same comparison over the window fails.
/// What each window leaves out is the globe, which nine other cases pin.
#[derive(Clone, Copy)]
struct Window {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

const FULL_FRAME: Window = Window {
    x: 0,
    y: 0,
    width: WIDTH,
    height: HEIGHT,
};

/// Cut `window` out of a full-frame RGBA8 render.
fn crop(pixels: &[u8], window: Window) -> Vec<u8> {
    if window.x == 0 && window.y == 0 && window.width == WIDTH && window.height == HEIGHT {
        return pixels.to_vec();
    }
    assert!(
        window.x + window.width <= WIDTH && window.y + window.height <= HEIGHT,
        "the window has to be inside the frame"
    );
    let mut out = Vec::with_capacity((window.width * window.height * 4) as usize);
    for row in window.y..window.y + window.height {
        let start = ((row * WIDTH + window.x) * 4) as usize;
        out.extend_from_slice(&pixels[start..start + (window.width * 4) as usize]);
    }
    out
}

/// Reference directory for the adapter this run is using.
fn golden_dir(adapter_key: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(adapter_key)
}

fn updating() -> bool {
    std::env::var("SUNLIT_EARTH_UPDATE_GOLDEN").is_ok()
}

/// Block until a fixture texture has reached the GPU, by its GPU label.
///
/// The Moon and the Milky Way are overlays, so nothing in the engine waits for
/// them and `TexturesReady` excludes both, and the surface cubes arrive from
/// packs the transcoder builds after the engine starts. A case would otherwise
/// race a decode or a pack: the first case would render without the texture
/// and the rest with it, which is a reference that depends on test order. The
/// memory report is what says whether the renderer owns it.
fn wait_for_texture(engine: &EngineHandle, label: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while std::time::Instant::now() < deadline {
        let report = engine
            .memory_report()
            .expect("the engine should answer with a report");
        if report.expected.iter().any(|texture| texture.label == label) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("the {label} fixture did not reach the GPU within a minute");
}

/// Render `params` at the full frame once every texture it draws from is
/// resident.
///
/// `params` is in the renderer's units at that size, and goes to the engine as
/// the settings that frame into them.
fn render(engine: &EngineHandle, params: &SceneParams) -> Vec<u8> {
    engine.send(EngineCommand::UpdateParams(Box::new(settings_for_output(
        params, WIDTH, HEIGHT,
    ))));
    if params.moon_brightness > 0.0 {
        wait_for_texture(engine, "moon_texture");
    }
    if params.milky_way_intensity > 0.0 {
        wait_for_texture(engine, "milky_way_texture");
    }
    if params.draws_clouds() {
        wait_for_texture(engine, "cloud_texture");
    }
    let surface: &[&str] = match params.texture_index {
        DAY_MODE => &["day_floor", "water_mask"],
        BLEND_MODE => &["day_floor", "night_floor", "water_mask"],
        _ => &[],
    };
    for label in surface {
        wait_for_texture(engine, label);
    }
    engine
        .export_pixels(WIDTH, HEIGHT)
        .expect("the engine should be able to export")
}

/// Render `params` and compare against `tests/golden/<adapter>/<name>.png`.
fn check_golden(name: &str, params: &SceneParams) {
    check_golden_in(name, params, FULL_FRAME);
}

/// The same, over one window of the frame.
fn check_golden_in(name: &str, params: &SceneParams, window: Window) {
    let engine = engine();
    let adapter_key = engine.adapter_key().to_owned();
    let pixels = crop(&render(&engine, params), window);
    drop(engine);

    announce_adapter(&adapter_key);
    let dir = golden_dir(&adapter_key);
    let path = dir.join(format!("{name}.png"));

    if updating() {
        std::fs::create_dir_all(&dir).expect("create golden directory");
        sunlit_core::image_file::write_png(&path, &pixels, window.width, window.height)
            .expect("write golden");
        return;
    }

    // A missing directory means this adapter has no reference set yet, which is
    // a known state rather than a failure, but only for an adapter that is not
    // on the list; see `GENERATED_ADAPTERS`.
    if !dir.exists() {
        assert_directory_may_be_absent(&adapter_key, &dir);
        eprintln!(
            "no golden references for adapter {adapter_key} yet ({}); \
             generate them with SUNLIT_EARTH_UPDATE_GOLDEN=1, skipping",
            dir.display()
        );
        return;
    }

    if !path.exists() {
        // Write the render where a human can look at it, and deliberately not
        // into the tracked tree. A file written to `path` here would be
        // compared against itself on the next run and pass, so a missing case
        // would fail exactly once and then bless itself. Under
        // CARGO_TARGET_TMPDIR it stays a diagnostic, and this case keeps
        // failing until someone regenerates on purpose.
        let review = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join("golden-missing")
            .join(&adapter_key);
        std::fs::create_dir_all(&review).expect("create the review directory");
        let review_path = review.join(format!("{name}.png"));
        sunlit_core::image_file::write_png(&review_path, &pixels, window.width, window.height)
            .expect("write the review image");
        panic!(
            "golden reference {name} is missing at {}. This run's render is at {} \
             for review; bless it with SUNLIT_EARTH_UPDATE_GOLDEN=1 once you have \
             looked at it.",
            path.display(),
            review_path.display()
        );
    }

    let reference = image::open(&path)
        .unwrap_or_else(|e| panic!("could not read golden {}: {e}", path.display()))
        .to_rgba8();
    assert_eq!(
        (reference.width(), reference.height()),
        (window.width, window.height),
        "golden {name} has the wrong size"
    );

    let (mean, outliers) = compare(reference.as_raw(), &pixels);
    assert!(
        mean <= MEAN_TOLERANCE,
        "golden {name}: mean channel difference {mean:.2} exceeds {MEAN_TOLERANCE:.2}. \
         Re-run with SUNLIT_EARTH_UPDATE_GOLDEN=1 if the change is intended."
    );
    assert!(
        outliers <= OUTLIER_FRACTION,
        "golden {name}: {:.2}% of pixels differ by more than {OUTLIER_THRESHOLD} \
         (limit {:.2}%). Re-run with SUNLIT_EARTH_UPDATE_GOLDEN=1 if intended.",
        outliers * 100.0,
        OUTLIER_FRACTION * 100.0
    );
}

#[test]
fn golden_default_view() {
    check_golden("default", &base_params());
}

#[test]
fn golden_nightglow() {
    // Midnight over the prime meridian with the airglow shells turned up.
    //
    // The grid texture renders in single-texture mode, where the shader takes
    // the `terminator_width < 0` path and ignores the sun entirely, so the
    // only sun-dependent thing left in a texture-free golden is the atmosphere.
    // Cranking it is what makes this case differ from `default` at all.
    let mut params = base_params();
    params.time = sunlit_core::scene::scene_time::SceneTime::fixed(
        time::macros::datetime!(2026-06-21 00:00 UTC),
    );
    params.rayleigh_intensity = 3.0;
    params.nightglow_intensity = 2.0;
    params.nightglow_falloff = 4.0;
    check_golden("nightglow", &params);
}

#[test]
fn golden_rayleigh() {
    // Strong day-side scattering: the blue limb and the orange terminator
    // band, at noon over the prime meridian.
    let params = SceneParams {
        rayleigh_intensity: 4.0,
        rayleigh_sharpness: 8.0,
        rayleigh_haze: 1.0,
        nightglow_intensity: 0.0,
        ..base_params()
    };
    check_golden("rayleigh", &params);
}

#[test]
fn golden_close_up() {
    let base = base_params();
    let params = SceneParams {
        camera: CameraParams {
            longitude: 11.0,
            latitude: 48.0,
            zoom: 0.04,
            tilt_deg: 20.0,
            ..base.camera
        },
        ..base
    };
    check_golden("close_up", &params);
}

#[test]
fn golden_night_side_with_stars() {
    let base = base_params();
    let params = SceneParams {
        camera: CameraParams {
            longitude: 160.0,
            latitude: 0.0,
            zoom: 0.45,
            ..base.camera
        },
        atmo_enabled: false,
        star_intensity: 1.0,
        star_mag_limit: 6.0,
        ..base
    };
    check_golden("night_side_with_stars", &params);
}

#[test]
fn golden_large_crisp_stars_without_glow() {
    let base = base_params();
    let params = SceneParams {
        camera: CameraParams {
            longitude: 160.0,
            latitude: 0.0,
            zoom: 0.45,
            ..base.camera
        },
        atmo_enabled: false,
        star_intensity: 3.0,
        star_size: 3.0,
        star_glow_strength: 0.0,
        star_contrast: 0.0,
        star_mag_limit: 6.0,
        ..base
    };
    check_golden("large_crisp_stars", &params);
}

#[test]
fn golden_bright_star_halos() {
    // Every slider that feeds the halo at its maximum, which is the corner the
    // sprite quad's own edge used to draw in: a plain Gaussian still carries
    // 4.4% of its peak where the quad ends, and this is the setting that makes
    // that residual visible as a square. `large_crisp_stars` is the other end
    // of the same axis and has no halo at all, so neither case covers this one.
    let base = base_params();
    let params = SceneParams {
        camera: CameraParams {
            longitude: 160.0,
            latitude: 0.0,
            zoom: 0.45,
            ..base.camera
        },
        atmo_enabled: false,
        star_intensity: 5.0,
        star_glow_strength: 3.0,
        star_glow_radius: 30.0,
        star_mag_limit: 6.0,
        ..base
    };
    check_golden("bright_star_halos", &params);
}

/// The camera the two sun cases share, up to the longitude and the zoom.
///
/// The eye sits at the latitude of the subsolar point and swings round in
/// longitude, which puts the Sun beside the globe rather than above it. Above
/// it is where the aspect ratio would have put it, and NDC y carries twice the
/// angle NDC x does on a 512 by 256 frame, so a Sun clear of a limb this size
/// would have been off the top.
fn sun_camera(longitude: f32, zoom: f32) -> CameraParams {
    CameraParams {
        longitude,
        latitude: -23.44,
        zoom,
        ..CameraParams::default()
    }
}

/// Both sun cases run at the narrow end of the sky lens rather than at its
/// 140 degree default, and that is what gives them teeth.
///
/// The field of view decides how many pixels a degree is worth: 512 of them
/// across 140 degrees is three, so the whole Spencer composition lands inside
/// forty pixels and a reference that lost the Sun entirely would still pass.
/// At 60 degrees a degree is eight pixels and the glare is most of the frame,
/// which is the picture these cases are supposed to be about. What the Sun does
/// at the default is pinned by the engine cases instead, where a count of
/// painted pixels needs no tolerance at all.
const SUN_CASE_SKY_FOV: f32 = 60.0;

#[test]
fn golden_sun_over_the_night_side() {
    // Well clear of the painted limb, so nothing fades the glare: the clipped
    // core, the corona needles, the halo ring and the veil are all at full
    // strength against the sky and over the atmosphere shells.
    let base = base_params();
    let params = SceneParams {
        camera: sun_camera(161.8, 0.45),
        sky_fov: SUN_CASE_SKY_FOV,
        ..base
    };
    check_golden("sun_over_the_night_side", &params);
}

#[test]
fn golden_sun_grazing_the_limb() {
    // Closer in and one degree further round, where the disk straddles the
    // band between the painted silhouette and the atmosphere shell's: about
    // 97 percent of it still visible and 57 percent of it looking through the
    // lower atmosphere, which is what turns the glare warm and dims it. The
    // closer zoom is what makes that band wide enough to hold most of a disk;
    // at the other case's zoom it is one pixel across. Nothing else in the
    // suite reaches that branch of the occlusion function.
    //
    // The glare is turned up because the tint is what this case is for and the
    // tolerance has to be able to see it: at the default strength, losing the
    // warm shift entirely lands on the tolerance rather than past it, which is
    // a test that passes or fails on rounding. At 1.6 it is a test.
    let base = base_params();
    let params = SceneParams {
        camera: sun_camera(160.75, 0.30),
        sky_fov: SUN_CASE_SKY_FOV,
        sun_glow: 1.6,
        ..base
    };
    check_golden("sun_grazing_the_limb", &params);
}

/// The camera the two horizon cases share, at the zoom where the painted
/// annulus and the disk are the same few pixels.
///
/// The eye sits at the anti-subsolar latitude and swings round in longitude,
/// which is the one family of framings where the Sun climbs the painted limb
/// sideways rather than off the top: the vertical half of a 512 by 256 frame
/// carries twice the angle the horizontal one does, so a Sun placed above the
/// globe is off screen before it has cleared anything. At zoom 0.26 the
/// silhouette's radius is 177 pixels, the annulus 2.7 and the disk 4.6, so the
/// horizon zone is the disk's own diameter and the whole gradient is inside it.
fn horizon_camera(longitude: f32) -> CameraParams {
    CameraParams {
        longitude,
        latitude: -23.44,
        zoom: 0.26,
        ..CameraParams::default()
    }
}

/// The window the disk and the near half of its glare land in at the framing
/// below.
///
/// The refraction is what decides the window. Deleting the tint or the exposure
/// gain moves the whole frame well past the tolerance, but deleting the lift
/// and the squash leaves a reference that passes with the effect gone. The disk
/// is what refraction moves and the glare is most of the frame, so comparing
/// where the disk is puts all three of them past the tolerance.
const RISING_SUN_WINDOW: Window = Window {
    x: 40,
    y: 76,
    width: 80,
    height: 80,
};

#[test]
fn golden_sun_rising_through_the_band() {
    // The disk crossing the painted limb inside the zone, with the atmosphere
    // off so that what the reference holds is the disk's own gradient and the
    // glare the flux model gives it, and nothing the shell draws.
    //
    // Four times the size for the reason `moon_crescent` is eight times its
    // own: at its true half degree the disk is 4.6 pixels across in a 512 by
    // 256 frame, the horizon zone is the same 4.6 pixels, and the part of the
    // band that colors anything is the lowest thirty kilometers of it, which
    // comes to a pixel and a half. `sun_size` scales the disk and the zone
    // together, so the whole of the geometry is the shipped one at four times
    // the pixels, and the gradient the case is named for exists to be compared.
    let base = base_params();
    let params = SceneParams {
        camera: horizon_camera(157.3),
        sky_fov: SUN_CASE_SKY_FOV,
        atmo_enabled: false,
        sun_size: 4.0,
        ..base
    };
    check_golden_in("sun_rising_through_the_band", &params, RISING_SUN_WINDOW);
}

/// The strip of frame the band runs down, with the limb in the middle of it.
///
/// The band is a thread along the limb and the frame is mostly the globe's
/// bright grid, so a full-frame reference has the same weakness the Moon's had:
/// deleting the lobe entirely still passes over the whole frame, and fails over
/// this strip on the outlier count. What the strip leaves out is the glare, and
/// the case beside this one is about that.
const SUNRISE_BAND_WINDOW: Window = Window {
    x: 72,
    y: 0,
    width: 72,
    height: HEIGHT,
};

#[test]
fn golden_sunrise_band() {
    // The same framing a little further round, with the Sun behind the limb so
    // that what is left in the frame is the band the atmosphere takes around
    // it. The band is turned up for the reason `sun_grazing_the_limb` turns the
    // glare up: at the default it is a thread a few levels deep along a limb
    // the grid texture already paints bright, and a reference that lost it
    // entirely would still pass.
    let base = base_params();
    let params = SceneParams {
        camera: horizon_camera(157.7),
        sky_fov: SUN_CASE_SKY_FOV,
        atmo_sunrise_glow: 3.0,
        ..base
    };
    check_golden_in("sunrise_band", &params, SUNRISE_BAND_WINDOW);
}

/// The user's own camera: 3.7 Earth radii, and the sky at the width it ships
/// at rather than the 60 degrees the four cases above are framed in.
///
/// This is where the two lenses disagree most. The globe subtends 15.68
/// degrees from here, so the painted limb is 203.8 pixels out, while the sky
/// lens puts a direction there only when it is 58.3 degrees off the view axis.
/// A lobe in the true scattering angle therefore peaks with the Sun's image
/// still 153.4 pixels inside the painted disc, and is a quarter of its peak by
/// the time the image reaches the limb.
fn close_camera(longitude: f32) -> CameraParams {
    CameraParams {
        longitude,
        latitude: -23.44,
        zoom: 0.227_047_34,
        ..CameraParams::default()
    }
}

/// The strip the band runs down at the framing below, with the limb inside it.
///
/// The left limb crosses the frame's top and bottom edges at x 97 and reaches
/// x 52 at half height, so 72 pixels from x 24 hold all of it but the two rows
/// at each edge, where it passes outside the window's own right edge at x 96,
/// and the annulus outside it. The band's own light is what has to be inside
/// the window; the globe is nine other cases' business.
const SUNRISE_BAND_CLOSE_WINDOW: Window = Window {
    x: 24,
    y: 0,
    width: 72,
    height: HEIGHT,
};

#[test]
fn golden_sunrise_band_close() {
    // The Sun's image one horizon zone inside the painted limb: near enough
    // that the lobe is at its peak under it, far enough that no disk is drawn
    // and what the reference holds is the band alone.
    let base = base_params();
    let params = SceneParams {
        camera: close_camera(117.658_22),
        sky_fov: 140.0,
        ..base
    };
    check_golden_in("sunrise_band_close", &params, SUNRISE_BAND_CLOSE_WINDOW);
}

/// The window the Moon lands in at the framing below, with room around it for
/// a Moon that moved to be visible rather than merely absent.
const MOON_WINDOW: Window = Window {
    x: 90,
    y: 73,
    width: 96,
    height: 96,
};

/// The Moon as a fat crescent, clear of the painted limb.
///
/// The instant is chosen so that the Moon sits beside the globe rather than
/// behind it, and so that the camera's own displacement barely changes the
/// phase: the eye is nine Earth radii from the geocenter and the Moon is sixty
/// away, so a framing where that displacement is nearly perpendicular to the
/// Sun's direction is one whose phase an ephemeris can be asked about. At 60
/// degrees of sky and eight times the size the disk is 31 pixels across, which
/// is what makes the crescent's orientation something a person can see.
#[test]
fn golden_moon_crescent() {
    let base = base_params();
    let mut params = SceneParams {
        camera: CameraParams {
            longitude: 160.0,
            latitude: 0.0,
            zoom: 0.45,
            ..base.camera
        },
        atmo_enabled: false,
        star_intensity: 0.0,
        sun_glow: 0.0,
        sky_fov: 60.0,
        moon_size: 8.0,
        ..base
    };
    params.time = sunlit_core::scene::scene_time::SceneTime::fixed(
        time::macros::datetime!(2026-07-18 16:00 UTC),
    );
    check_golden_in("moon_crescent", &params, MOON_WINDOW);
}

/// The panorama behind the stars at the default field of view.
///
/// The fixture is bands of declination, so what the reference shows is where
/// the celestial sphere's parallels lie in this framing as well as that the
/// layer is drawn at all: a reconstruction that had the sky rotated would bend
/// the bands somewhere else. What it cannot show is the real asset's own
/// layout, which is Git LFS and deliberately not what any reference here rests
/// on; `the_real_panorama_has_the_galactic_plane_where_the_plane_is` in
/// `tests/engine.rs` is where that lives.
#[test]
fn golden_panorama_behind_the_stars() {
    let base = base_params();
    let params = SceneParams {
        camera: CameraParams {
            longitude: 160.0,
            latitude: 0.0,
            zoom: 0.45,
            ..base.camera
        },
        atmo_enabled: false,
        star_intensity: 1.0,
        star_mag_limit: 6.0,
        sun_glow: 0.0,
        milky_way_intensity: 1.0,
        ..base
    };
    check_golden("panorama_behind_the_stars", &params);
}

/// The same sky at the narrow end of the slider, where the layer is magnified
/// about two and a half times more.
///
/// Two references at two fields of view are what makes the pair
/// distinguishable: the bands are wider apart here and the globe is exactly the
/// size it is in the other one.
#[test]
fn golden_panorama_at_a_narrow_sky() {
    let base = base_params();
    let params = SceneParams {
        camera: CameraParams {
            longitude: 160.0,
            latitude: 0.0,
            zoom: 0.45,
            ..base.camera
        },
        atmo_enabled: false,
        star_intensity: 1.0,
        star_mag_limit: 6.0,
        sun_glow: 0.0,
        sky_fov: 60.0,
        milky_way_intensity: 1.0,
        ..base
    };
    check_golden("panorama_at_a_narrow_sky", &params);
}

/// The same sky at a width only a spanned canvas derives.
///
/// The slider's widest sky is 183 degrees across a 16:9 screen;
/// `scene::sky_lens::SKY_FOV_MAX` is 330, and a canvas six screens wide asks
/// for about 300. Nothing above 180 had a reference before
/// this case, and three things behave differently out there: star sprites carry
/// the conformal `(1 + r * r)` factor and magnify hard toward the corners, the
/// Milky Way is sampled through the lens inverse and is stretched severely at a
/// corner 165 degrees off the view axis, and the Sun's glare composition is
/// angular and was only ever exercised to 180. This is what turns those from
/// claims into something a change has to preserve.
#[test]
fn golden_panorama_at_a_wide_sky() {
    let base = base_params();
    let params = SceneParams {
        camera: CameraParams {
            longitude: 160.0,
            latitude: 0.0,
            zoom: 0.45,
            ..base.camera
        },
        atmo_enabled: false,
        star_intensity: 1.0,
        star_mag_limit: 6.0,
        sun_glow: 0.0,
        sky_fov: 300.0,
        milky_way_intensity: 1.0,
        ..base
    };
    check_golden("panorama_at_a_wide_sky", &params);
}

/// The cube's orientation: Africa on the +Z face with north up, from a camera
/// over longitude 0 and latitude 0.
///
/// The day surface alone, which the shader draws unshaded, with nothing in
/// front of it or behind it, so the reference is the face and its four
/// neighbors' edges as the cube holds them. A face mirrored, turned or put in
/// another face's layer moves whole continents; the measured differences are
/// in `docs/testing.md`.
#[test]
fn golden_africa_on_the_z_face() {
    let base = base_params();
    let params = SceneParams {
        texture_index: DAY_MODE,
        camera: CameraParams {
            longitude: 0.0,
            latitude: 0.0,
            ..base.camera
        },
        atmo_enabled: false,
        star_intensity: 0.0,
        ..base
    };
    check_golden("africa_on_the_z_face", &params);
}

/// A pole from above in `day_of_year` of 2026, the day surface alone, over the
/// Earth fixture, whose March faces stand for March and July's for the rest.
fn polar_params(latitude: f32, day_of_year: u16) -> SceneParams {
    let base = base_params();
    let mut params = SceneParams {
        texture_index: DAY_MODE,
        camera: CameraParams {
            longitude: -30.0,
            latitude,
            ..base.camera
        },
        atmo_enabled: false,
        star_intensity: 0.0,
        ..base
    };
    params.time = sunlit_core::scene::scene_time::SceneTime::fixed(
        sunlit_core::scene::scene_time::instant_of_override(12.0, day_of_year, 2026),
    );
    params
}

/// The sea ice at its largest in the north, baked into March's faces: the
/// pack reaches Labrador, the Barents Sea and the Sea of Okhotsk.
#[test]
fn golden_arctic_in_march() {
    check_golden("arctic_in_march", &polar_params(75.0, 60));
}

/// The north in September, drawn from the fixture's July faces: the summer
/// pack in its grayer color, the Arctic coasts free of the ice pass's strips.
#[test]
fn golden_arctic_in_september() {
    check_golden("arctic_in_september", &polar_params(75.0, 244));
}

/// The south in September, drawn from the fixture's July faces: the winter
/// ring of pack around Antarctica.
#[test]
fn golden_antarctic_in_september() {
    check_golden("antarctic_in_september", &polar_params(-75.0, 244));
}

/// The framing the two cloud cases share: the terminator down the middle of the
/// frame, at the instant every case here renders.
///
/// One hemisphere alone would pass with either half of this change reverted, so
/// the frame has to hold both: the floor is what the night half shows, the ramp
/// and its nightward shift are what the middle shows, and the day half is what
/// says nothing about the lit side moved.
fn cloud_params() -> SceneParams {
    let base = base_params();
    SceneParams {
        texture_index: BLEND_MODE,
        camera: CameraParams {
            longitude: 90.0,
            latitude: 0.0,
            zoom: 0.26,
            ..base.camera
        },
        // What `base_params` turned off, back at the values the product ships.
        cloud_opacity: SceneParams::default().cloud_opacity,
        cloud_opacity_night: SceneParams::default().cloud_opacity_night,
        ..base
    }
}

/// The cloud layer across the terminator at the default settings.
#[test]
fn golden_clouds_across_the_terminator() {
    check_golden("clouds_across_the_terminator", &cloud_params());
}

/// The two terminators side by side, close enough to see them apart.
///
/// The camera sits over the terminator at the latitude where the fixture's
/// equatorial band ends, so the frame holds four quadrants: lit ground, unlit
/// ground, lit deck, unlit deck. The ground's edge is the product's own
/// `terminator_width` and the deck's is `CLOUD_TERMINATOR_WIDTH` centered three
/// degrees further into the night, which at this zoom is tens of pixels rather
/// than the ten the whole globe would give. That is what makes this the case a
/// revert of either the shift or the width fails: the cloud edge moves against a
/// ground edge that did not.
#[test]
fn golden_cloud_terminator_close_up() {
    let base = cloud_params();
    let params = SceneParams {
        camera: CameraParams {
            latitude: support::CLOUD_FIXTURE_BAND_EDGE,
            zoom: 0.04,
            ..base.camera
        },
        ..base
    };
    check_golden("cloud_terminator_close_up", &params);
}

/// A Sun-fixed camera draws what an Earth-fixed one draws at the longitude
/// its time of day puts beneath it at the pinned instant, within the golden
/// tolerance: the comparison of two renders rather than a reference of its
/// own. The longitude the Sun-fixed mode does not read is left far from that
/// one, and drawn Earth-fixed it is a different picture, which is what shows
/// the comparison can fail.
#[test]
fn a_sun_fixed_render_matches_the_earth_fixed_render_beneath_it() {
    let sun_fixed = SceneParams {
        texture_index: BLEND_MODE,
        sun_fixed: true,
        solar_time: 16.5,
        ..base_params()
    };
    let sun = sunlit_core::scene::sky::compute_sky_state(&sun_fixed.time).sun_direction;
    let longitude = sunlit_core::scene::camera::longitude_of(sun_fixed.solar_time, sun);
    let beneath = SceneParams {
        sun_fixed: false,
        camera: CameraParams {
            longitude,
            ..sun_fixed.camera
        },
        ..sun_fixed
    };
    let unread = SceneParams {
        sun_fixed: false,
        ..sun_fixed
    };
    assert!(
        (unread.camera.longitude - longitude).abs() > 30.0,
        "the premise: the longitude the mode does not read is far from {longitude}"
    );

    let engine = engine();
    let drawn = render(&engine, &sun_fixed);
    let expected = render(&engine, &beneath);
    let elsewhere = render(&engine, &unread);
    drop(engine);

    let (mean, outliers) = compare(&expected, &drawn);
    assert!(
        mean <= MEAN_TOLERANCE && outliers <= OUTLIER_FRACTION,
        "the Sun-fixed render differs from the Earth-fixed one at {longitude}: mean {mean:.2}, \
         outliers {:.2}%",
        outliers * 100.0
    );
    let (mean, outliers) = compare(&elsewhere, &drawn);
    assert!(
        mean > MEAN_TOLERANCE || outliers > OUTLIER_FRACTION,
        "the Sun-fixed render matches the camera at the longitude it does not read: mean \
         {mean:.2}, outliers {:.2}%",
        outliers * 100.0
    );
}

// ---------------------------------------------------------------------------
// The Moon's shadow
//
// Comparisons of renders rather than references of their own: each case draws
// a frame with the shadow and the same frame without it and reads what the
// one did to the other.
// ---------------------------------------------------------------------------

/// Blend mode at `peak` with the camera at the closest zoom straight above
/// the given place, where a pixel of the frame is about 4 km of ground.
fn above_the_shadow(peak: time::OffsetDateTime, latitude: f32, longitude: f32) -> SceneParams {
    let base = base_params();
    SceneParams {
        texture_index: BLEND_MODE,
        camera: CameraParams {
            latitude,
            longitude,
            zoom: 0.0,
            ..base.camera
        },
        time: sunlit_core::scene::scene_time::SceneTime::fixed(peak),
        ..base
    }
}

/// `params` with the shadow at `moon_shadow` and its look pinned: a black
/// umbra fading out at the penumbra's edge, which is what the cases below
/// measure the shadow's place and shape by, whatever the defaults become.
fn with_shadow(params: &SceneParams, moon_shadow: f32) -> SceneParams {
    SceneParams {
        moon_shadow,
        moon_shadow_umbra: 0.0,
        moon_shadow_reach: 1.0,
        moon_shadow_falloff: 0.5,
        ..*params
    }
}

fn luma_at(pixels: &[u8], index: usize) -> f32 {
    let p = &pixels[index * 4..index * 4 + 3];
    0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])
}

/// What the shadow left of each pixel of the plain frame, `None` where the
/// plain frame is too dark to say.
fn light_ratios(shadowed: &[u8], plain: &[u8]) -> Vec<Option<f32>> {
    (0..(WIDTH * HEIGHT) as usize)
        .map(|index| {
            let lit = luma_at(plain, index);
            (lit > 8.0).then(|| luma_at(shadowed, index) / lit)
        })
        .collect()
}

/// The drawn latitude and longitude under a pixel of a frame of `params`,
/// from the camera's own matrices: the sphere's direction there, whose
/// elevation is the geodetic latitude of the place the cube faces draw.
#[allow(clippy::cast_precision_loss)]
fn reprojected(params: &SceneParams, x: f32, y: f32) -> Option<(f32, f32)> {
    let camera = sunlit_core::scene::camera::OrbitalCamera::from_params(&params.camera);
    let inverse = camera.mvp_matrix(WIDTH as f32 / HEIGHT as f32).inverse();
    let ndc = glam::Vec2::new(
        (x + 0.5) / WIDTH as f32 * 2.0 - 1.0,
        1.0 - (y + 0.5) / HEIGHT as f32 * 2.0,
    );
    let near = inverse.project_point3(ndc.extend(0.25));
    let far = inverse.project_point3(ndc.extend(0.75));
    let direction = (far - near).normalize();
    let b = near.dot(direction);
    let discriminant = b * b - (near.length_squared() - 1.0);
    if discriminant < 0.0 {
        return None;
    }
    let point = near + (-b - discriminant.sqrt()) * direction;
    Some((
        point.y.clamp(-1.0, 1.0).asin().to_degrees(),
        point.x.atan2(point.z).to_degrees(),
    ))
}

fn km_apart(a: (f32, f32), b: (f32, f32)) -> f32 {
    let (lat1, lon1) = (a.0.to_radians(), a.1.to_radians());
    let (lat2, lon2) = (b.0.to_radians(), b.1.to_radians());
    let haversine = ((lat2 - lat1) * 0.5).sin().powi(2)
        + lat1.cos() * lat2.cos() * ((lon2 - lon1) * 0.5).sin().powi(2);
    2.0 * haversine.sqrt().min(1.0).asin() * 6371.0
}

/// At the peaks of 2024-04-08 and of 2026-08-12, whose shadow meets the Earth
/// near the pole, the darkest part of the frame the shadow leaves is where
/// Astronomy Engine puts the peak: the centroid of the pixels within a
/// hundredth of the least light, reprojected, within the larger of 25 km and
/// two pixels.
#[test]
#[allow(clippy::cast_precision_loss)]
fn the_umbra_falls_where_the_library_puts_the_peak() {
    for at in [
        time::macros::datetime!(2024-04-08 12:00 UTC),
        time::macros::datetime!(2026-08-12 12:00 UTC),
    ] {
        let eclipse = sunlit_core::scene::eclipse::nearest(at).expect("an eclipse");
        let peak_point = (eclipse.greatest.latitude, eclipse.greatest.longitude);
        let params = above_the_shadow(eclipse.peak, peak_point.0, peak_point.1);
        let engine = engine();
        let shadowed = render(&engine, &with_shadow(&params, 1.0));
        let plain = render(&engine, &with_shadow(&params, 0.0));
        drop(engine);

        let ratios = light_ratios(&shadowed, &plain);
        let least = ratios.iter().flatten().copied().fold(f32::MAX, f32::min);
        assert!(
            least < 0.05,
            "the umbra leaves {least} of the light at {at}"
        );
        let (mut sum_x, mut sum_y, mut count) = (0.0_f32, 0.0_f32, 0.0_f32);
        for (index, ratio) in ratios.iter().enumerate() {
            if ratio.is_some_and(|ratio| ratio <= least + 0.01) {
                sum_x += (index % WIDTH as usize) as f32;
                sum_y += (index / WIDTH as usize) as f32;
                count += 1.0;
            }
        }
        let (x, y) = (sum_x / count, sum_y / count);
        let darkest = reprojected(&params, x, y).expect("the darkest pixels are on the globe");
        let pixel = km_apart(
            darkest,
            reprojected(&params, x + 1.0, y).expect("so is the pixel beside them"),
        );
        let apart = km_apart(darkest, peak_point);
        assert!(
            apart <= 25.0_f32.max(2.0 * pixel),
            "the umbra's center is {apart} km from the peak point at {at}, a pixel {pixel} km"
        );
    }
}

/// At the peak of 2023-10-14 the antumbra's center is lit, and darker than
/// the penumbra around it.
#[test]
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn the_antumbras_center_is_lit_and_darker_than_the_penumbra() {
    let eclipse =
        sunlit_core::scene::eclipse::nearest(time::macros::datetime!(2023-10-14 12:00 UTC))
            .expect("an eclipse");
    let params = above_the_shadow(
        eclipse.peak,
        eclipse.greatest.latitude,
        eclipse.greatest.longitude,
    );
    let engine = engine();
    let shadowed = render(&engine, &with_shadow(&params, 1.0));
    let plain = render(&engine, &with_shadow(&params, 0.0));
    drop(engine);

    let ratios = light_ratios(&shadowed, &plain);
    let at = |x: u32, y: u32| ratios[(y * WIDTH + x) as usize];
    let center = at(WIDTH / 2, HEIGHT / 2).expect("the frame's center is lit ground");
    assert!(
        center > 0.05,
        "the antumbra's center keeps {center} of the light"
    );
    let ring: Vec<f32> = (0..16)
        .filter_map(|step| {
            let angle = f32::from(u8::try_from(step).unwrap()) * std::f32::consts::TAU / 16.0;
            let x = (WIDTH / 2) as f32 + 80.0 * angle.cos();
            let y = (HEIGHT / 2) as f32 + 80.0 * angle.sin();
            at(x as u32, y as u32)
        })
        .collect();
    assert_ne!(ring.len(), 0, "no lit ground around the center");
    for around in ring {
        assert!(
            around > center + 0.05,
            "the penumbra 80 pixels out keeps {around} of the light, the center {center}"
        );
    }
}

/// Where the gate is closed the frame is the frame with the shadow switched
/// off, byte for byte: at an instant with no eclipse in the blend mode, and
/// inside an eclipse in the grid mode. Inside one in the blend mode it is not.
#[test]
fn outside_its_gate_the_shadow_changes_no_pixel() {
    let eclipse =
        sunlit_core::scene::eclipse::nearest(time::macros::datetime!(2024-04-08 12:00 UTC))
            .expect("an eclipse");
    let inside = above_the_shadow(
        eclipse.peak,
        eclipse.greatest.latitude,
        eclipse.greatest.longitude,
    );
    let no_eclipse = SceneParams {
        time: sunlit_core::scene::scene_time::SceneTime::fixed(
            eclipse.peak + time::Duration::days(7),
        ),
        ..inside
    };
    let grid = SceneParams {
        texture_index: 0,
        ..inside
    };
    let engine = engine();
    for (what, params) in [("no eclipse", no_eclipse), ("the grid", grid)] {
        let shadowed = render(&engine, &with_shadow(&params, 1.0));
        let plain = render(&engine, &with_shadow(&params, 0.0));
        assert!(shadowed == plain, "{what}: the shadow changed the frame");
    }
    let shadowed = render(&engine, &with_shadow(&inside, 1.0));
    let plain = render(&engine, &with_shadow(&inside, 0.0));
    assert!(
        shadowed != plain,
        "inside the eclipse the shadow changed nothing"
    );
}

/// Half the strength draws a frame between none and the whole of it.
#[test]
fn half_the_strength_lies_between_none_and_all_of_it() {
    let eclipse =
        sunlit_core::scene::eclipse::nearest(time::macros::datetime!(2024-04-08 12:00 UTC))
            .expect("an eclipse");
    let params = SceneParams {
        camera: CameraParams {
            zoom: 0.26,
            ..CameraParams::default()
        },
        ..above_the_shadow(
            eclipse.peak,
            eclipse.greatest.latitude,
            eclipse.greatest.longitude,
        )
    };
    let engine = engine();
    let none = render(&engine, &with_shadow(&params, 0.0));
    let half = render(&engine, &with_shadow(&params, 0.5));
    let all = render(&engine, &with_shadow(&params, 1.0));
    drop(engine);
    assert!(none != half && half != all);
    for ((n, h), a) in none.iter().zip(&half).zip(&all) {
        let (low, high) = ((*n).min(*a), (*n).max(*a));
        assert!(
            low.saturating_sub(1) <= *h && *h <= high.saturating_add(1),
            "{h} outside {low} to {high}"
        );
    }
}

/// Render every camera preset into one image for human review.
///
/// This asserts almost nothing: it exists so CI can upload a single PNG that a
/// human can glance at when a shading change lands. The file goes to
/// `target/contact-sheet.png` unless `SUNLIT_EARTH_CONTACT_SHEET` says
/// otherwise.
#[test]
fn contact_sheet_of_every_preset() {
    const CELL_W: u32 = 256;
    const CELL_H: u32 = 128;
    const COLUMNS: u32 = 3;

    let rows = u32::try_from(PRESETS.len().div_ceil(COLUMNS as usize))
        .expect("preset row count fits in u32");
    let mut sheet = image::RgbaImage::new(CELL_W * COLUMNS, CELL_H * rows);

    for (index, preset) in PRESETS.iter().enumerate() {
        let params = SceneParams {
            camera: *preset,
            ..base_params()
        };
        let engine = engine();
        engine.send(EngineCommand::UpdateParams(Box::new(settings_for_output(
            &params, CELL_W, CELL_H,
        ))));
        let pixels = engine
            .export_pixels(CELL_W, CELL_H)
            .expect("the engine should be able to export");
        drop(engine);

        let cell = image::RgbaImage::from_raw(CELL_W, CELL_H, pixels)
            .expect("exported buffer should match the cell size");
        let index = u32::try_from(index).expect("preset count fits in u32");
        image::imageops::replace(
            &mut sheet,
            &cell,
            i64::from(index % COLUMNS) * i64::from(CELL_W),
            i64::from(index / COLUMNS) * i64::from(CELL_H),
        );
    }

    let path = std::env::var("SUNLIT_EARTH_CONTACT_SHEET").map_or_else(
        |_| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/contact-sheet.png"),
        PathBuf::from,
    );
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    sheet.save(&path).expect("write contact sheet");
    println!("contact sheet written to {}", path.display());
}

/// The comparator has to be able to fail, and the cases have to be distinct.
///
/// Every pair of references must land outside the tolerance. If two of them
/// compare equal, either the tolerance is too loose to catch a regression or
/// one of the cases is not testing anything the others do not.
///
/// The names are spelled here rather than read off the directory, so that a
/// reference file that went missing fails this case as well as the one that
/// owns it. What the directory is read for is the other direction: a reference
/// this list does not name is a case silently outside the guard, and the
/// closest pair in the set is exactly the pair most likely to arrive that way.
#[test]
fn every_golden_case_is_distinguishable() {
    if updating() {
        eprintln!("references are being regenerated in parallel, skipping");
        return;
    }
    let adapter_key = engine().adapter_key().to_owned();
    announce_adapter(&adapter_key);
    let dir = golden_dir(&adapter_key);
    if !dir.exists() {
        assert_directory_may_be_absent(&adapter_key, &dir);
        eprintln!("golden references for {adapter_key} not generated yet, skipping");
        return;
    }

    let names = [
        "default",
        "nightglow",
        "rayleigh",
        "close_up",
        "night_side_with_stars",
        "large_crisp_stars",
        "bright_star_halos",
        "sun_over_the_night_side",
        "sun_grazing_the_limb",
        "sun_rising_through_the_band",
        "sunrise_band",
        "sunrise_band_close",
        "moon_crescent",
        "panorama_behind_the_stars",
        "panorama_at_a_narrow_sky",
        "panorama_at_a_wide_sky",
        "africa_on_the_z_face",
        "arctic_in_march",
        "arctic_in_september",
        "antarctic_in_september",
        "clouds_across_the_terminator",
        "cloud_terminator_close_up",
    ];

    let mut unnamed: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("read the golden directory") {
        let file_name = entry.expect("a directory entry").file_name();
        let file_name = file_name.to_string_lossy();
        if let Some(stem) = file_name.strip_suffix(".png")
            && !names.contains(&stem)
        {
            unnamed.push(file_name.into_owned());
        }
    }
    unnamed.sort();
    assert!(
        unnamed.is_empty(),
        "the {adapter_key} set holds {unnamed:?}, which this case does not name; \
         add them to `names` so the guard compares them too"
    );

    let mut images = Vec::new();
    for name in names {
        let path = dir.join(format!("{name}.png"));
        assert!(
            path.exists(),
            "golden reference {} is missing while the rest of the {adapter_key} set \
             is present; the case that owns it reports the same thing",
            path.display()
        );
        images.push(image::open(&path).expect("read golden").to_rgba8());
    }

    for (i, a) in images.iter().enumerate() {
        for (j, b) in images.iter().enumerate().skip(i + 1) {
            // Two references of different sizes are distinguishable by their
            // sizes, and `compare` has no meaning across them. The three
            // windowed cases are each a size of their own, so what this leaves
            // them with is the presence check above; see `Window`.
            if a.dimensions() != b.dimensions() {
                continue;
            }
            let (mean, outliers) = compare(a.as_raw(), b.as_raw());
            println!(
                "{} vs {}: mean {mean:.2}, outliers {:.2}%",
                names[i],
                names[j],
                outliers * 100.0
            );
            assert!(
                mean > MEAN_TOLERANCE || outliers > OUTLIER_FRACTION,
                "{} and {} compare equal (mean {mean:.2}, outliers {:.2}%): either the                  tolerance is too loose or the cases overlap",
                names[i],
                names[j],
                outliers * 100.0
            );
        }
    }
}
