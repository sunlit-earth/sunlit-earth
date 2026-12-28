use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::color::Rgb8;
use crate::display::layout::DisplayMode;
use tracing::warn;

use crate::scene::camera::{CAMERA_FOV_MAX, CAMERA_FOV_MIN, CameraParams};
use crate::scene::scene_time::SceneTime;

mod migrate;
mod window_geometry;

use migrate::{CONFIG_VERSION, Migrated, migrate};
pub use window_geometry::{save_window_geometry, validated_window_geometry};

/// The zone the window shows times in. A setting of the window: the time
/// setting itself is an instant and has no zone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TimeZoneChoice {
    /// The system's offset in force at each instant shown, summer time
    /// included.
    #[default]
    Local,
    Utc,
}

/// How much the app is allowed to spend on looking good.
///
/// The point of the tiers is that the cheap one is the default while
/// developing and testing: an 8x MSAA 4K preview is not what anyone wants on
/// every `cargo run`, and it used to be exactly what they got. Release builds
/// still default to the full-quality path.
///
/// The tier does not choose the cloud image variant; [`TEXTURE_RESOLUTIONS`]
/// does, along with the rest of the texture memory. The cloud overlay is the
/// largest texture the app holds, so it belongs with the setting that says how
/// much texture memory to spend rather than with the one that says how much
/// work a frame is allowed to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QualityTier {
    Low,
    Medium,
    High,
}

impl QualityTier {
    /// Low while developing, high in a shipped binary.
    pub(crate) fn default_for_build() -> Self {
        if cfg!(debug_assertions) {
            Self::Low
        } else {
            Self::High
        }
    }

    /// Upper bound on the MSAA sample count. The UI's anti-aliasing options are
    /// filtered by this, so the combo box never offers something the tier will
    /// silently ignore.
    pub fn max_sample_count(self) -> u32 {
        match self {
            Self::Low => 1,
            Self::Medium => 4,
            Self::High => u32::MAX,
        }
    }

    /// Upper bound on the preview width in physical pixels. The height follows
    /// from the aspect ratio.
    pub(crate) fn max_preview_width(self) -> u32 {
        match self {
            Self::Low => 1280,
            Self::Medium => 1920,
            Self::High => u32::MAX,
        }
    }
}

impl Default for QualityTier {
    fn default() -> Self {
        Self::default_for_build()
    }
}

/// The strongest camera mode the main window offers.
///
/// The spikes and the ghosts both reach their whole effect here, so the slider
/// stops at one and [`AppConfig::sanitize`] clamps a file to it, the way the
/// camera's own lens is clamped: a value nothing on screen can bring back is
/// not a setting.
pub(crate) const SUN_FLARE_MAX: f32 = 1.0;

/// The resolution setting's values, widest first.
///
/// Each is the width of the map the finest surface tile level matches: 8192 the
/// shipped 2048 px faces, 4096 their 1024 level, 2048 the 512 px floors alone.
/// The Milky Way is capped at the same width and the cloud variant follows it.
/// Each entry is an exact halving of the one before, which is what lets the
/// panorama's loader reach it with the box filter it already uses for mip
/// levels. This array is also the combo box model, so the order here is the
/// order on screen.
pub const TEXTURE_RESOLUTIONS: [u32; 3] = [8192, 4096, 2048];

/// The width a config without a `texture_resolution` key lands on.
///
/// The widest entry, so the narrower two are opt-in savings: at 8192 the cloud
/// overlay holds 43 MiB with its mip chain, against 11 MiB at 4096.
pub const DEFAULT_TEXTURE_RESOLUTION: u32 = 8192;

/// Replace a texture resolution that is not one of [`TEXTURE_RESOLUTIONS`] with
/// the default.
///
/// A config file is a text file: a hand-edited or foreign value arrives here as
/// a bare number, and the loader is the one place that has to reject it, since
/// everything downstream treats the value as an exact halving of the source.
pub(crate) fn resolve_texture_resolution(requested: u32) -> u32 {
    if TEXTURE_RESOLUTIONS.contains(&requested) {
        return requested;
    }
    warn!(
        requested,
        using = DEFAULT_TEXTURE_RESOLUTION,
        allowed = ?TEXTURE_RESOLUTIONS,
        "texture resolution is not one of the offered widths, falling back"
    );
    DEFAULT_TEXTURE_RESOLUTION
}

/// A position in one of the offered lists as the `i32` a Slint combo box index
/// is. Every such list is a handful of entries long.
#[expect(
    clippy::cast_possible_wrap,
    clippy::cast_possible_truncation,
    reason = "the one place a list position becomes a combo box index"
)]
fn slint_index(position: usize) -> i32 {
    position as i32
}

/// The combo box index for `width`, falling back to the default's index.
pub fn find_texture_resolution_index(width: u32) -> i32 {
    slint_index(
        TEXTURE_RESOLUTIONS
            .iter()
            .position(|&w| w == width)
            .or_else(|| {
                TEXTURE_RESOLUTIONS
                    .iter()
                    .position(|&w| w == DEFAULT_TEXTURE_RESOLUTION)
            })
            .unwrap_or(0),
    )
}

/// The texture width a combo box index selects, falling back to the default.
#[expect(
    clippy::cast_sign_loss,
    reason = "the negative half of the range returns above"
)]
pub fn texture_resolution_at(index: i32) -> u32 {
    if index < 0 {
        return DEFAULT_TEXTURE_RESOLUTION;
    }
    TEXTURE_RESOLUTIONS
        .get(index as usize)
        .copied()
        .unwrap_or(DEFAULT_TEXTURE_RESOLUTION)
}

/// Top-level config file structure, producing a `version` and a
/// `[sunlit.earth]` table in TOML.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct ConfigFile {
    /// The schema version, ahead of the table so the serializer writes it at
    /// the top. [`migrate::migrate`] is its one reader, so deserialization
    /// skips it and a number too large for a `u32` cannot fail the file.
    #[serde(skip_deserializing)]
    version: u32,
    sunlit: SunlitSection,
}

impl Default for ConfigFile {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            sunlit: SunlitSection::default(),
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct SunlitSection {
    earth: AppConfig,
}

/// All user-configurable settings that are persisted to disk.
///
/// A key this build does not know is dropped on read, and `save_config_to`
/// then writes only the fields below, so running an older build once discards
/// every setting a newer one added.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the settings a window persists, not a parameter list"
)]
pub struct AppConfig {
    // Camera position
    pub longitude: f32,
    pub latitude: f32,
    pub zoom: f32,
    /// Whether the camera keeps its place relative to the Sun, so the Earth
    /// turns beneath it. Then `solar_time` places it and `longitude` keeps the
    /// value it had when the mode was last switched on.
    pub sun_fixed: bool,
    /// The local apparent solar time beneath the camera in the Sun-fixed mode,
    /// in hours from 0 to 24. Kept apart from `scene_time`, the instant drawn,
    /// and read only while `sun_fixed` is on.
    pub solar_time: f32,
    /// Eclipse mode: the camera hangs over the Moon's shadow at the instant
    /// drawn, ahead of either mode above, whose keys keep what they held.
    pub eclipse_follow: bool,

    // Camera orientation
    pub tilt: f32,
    pub yaw: f32,
    pub pitch: f32,

    // Framing
    /// The pan, in halves of the picture's short edge, so that it moves the
    /// scene by the same share of every output whatever its shape.
    pub offset_x: f32,
    pub offset_y: f32,
    /// Field of view of the Earth lens across the picture's short edge, in
    /// degrees, between `CAMERA_FOV_MIN` and `CAMERA_FOV_MAX`. The sky has its
    /// own lens and its own `sky_fov`; this one frames the globe.
    pub camera_fov: f32,

    // Rendering
    pub texture_index: i32,
    /// The resolution setting, one of [`TEXTURE_RESOLUTIONS`]: how fine a
    /// surface tile may be, the Milky Way's cap and the cloud variant. Not part
    /// of `SceneParams`: it decides which pixels to load, not what to draw.
    pub texture_resolution: u32,
    pub sample_count: u32,
    /// How much work the renderer and the asset pipeline are allowed to do.
    pub quality_tier: QualityTier,

    // Lighting
    pub terminator_width: f32,
    pub diffuse_shading: bool,
    pub diffuse_floor: f32,
    pub diffuse_ramp: f32,
    pub spec_shininess: f32,
    pub spec_intensity: f32,
    pub fresnel_mix: f32,
    pub fresnel_exp: f32,

    // Clouds
    pub clouds_enabled: bool,
    pub cloud_opacity: f32,
    pub cloud_opacity_night: f32,
    pub cloud_haze_equator: f32,
    pub cloud_haze_pole: f32,
    pub cloud_haze_latitude: f32,
    pub cloud_haze_band: f32,
    pub cloud_floor_land: f32,
    pub cloud_gamma_land: f32,
    pub cloud_floor_ocean: f32,
    pub cloud_gamma_ocean: f32,
    pub cloud_night: f32,

    // Atmosphere
    pub atmo_enabled: bool,
    pub rayleigh_intensity: f32,
    pub rayleigh_sharpness: f32,
    pub rayleigh_haze: f32,
    pub nightglow_intensity: f32,
    pub nightglow_falloff: f32,
    pub nightglow_balance: f32,
    /// Brightness of the warm forward-scattering lobe the Rayleigh shell takes
    /// around a rising or setting Sun, over the blue it already scatters.
    pub atmo_sunrise_glow: f32,
    /// How far along the horizon that lobe reaches from the Sun: the scattering
    /// angle, in degrees, at which it falls to half.
    pub atmo_sunrise_width: f32,

    // Celestial background
    /// Field of view of the stereographic sky lens across the picture's short
    /// edge, in degrees.
    pub sky_fov: f32,
    /// Display brightness gain for stars and naked eye planets. A value of
    /// `1.0` is the renderer's neutral artistic exposure, while zero disables
    /// the sprite draw.
    pub star_intensity: f32,
    /// Multiplier for the compact star core. Glow size is controlled
    /// independently by `star_glow_radius`.
    pub star_size: f32,
    /// Strength of the soft halo around visually prominent stars. The UI
    /// offers zero through three times the nominal maximum.
    pub star_glow_strength: f32,
    /// Halo extent in pixels at 1080p. Output resolution scaling is automatic.
    pub star_glow_radius: f32,
    /// Separation between bright and faint stars, from minus one through one.
    /// Zero is neutral and negative values make magnitudes more uniform.
    pub star_contrast: f32,
    pub star_mag_limit: f32,
    /// Master strength of the Sun's glare, and the switch that puts the Sun in
    /// the scene at all: zero draws neither the disk nor the glare.
    pub sun_glow: f32,
    /// Strength of the ciliary corona, the fine radial needles the eye adds
    /// around a bright source.
    pub sun_rays: f32,
    /// Strength of camera mode: aperture spikes and lens ghosts, which belong
    /// to an imaging device rather than to an eye.
    pub sun_flare: f32,
    /// Multiplier on the Sun's radius, from its true angular size upward, the
    /// way `moon_size` works. The bloom's inner lobe keeps its thickness around
    /// the enlarged disk; everything else in the glare is a property of the eye
    /// and stays in absolute degrees.
    pub sun_size: f32,
    /// Angular radius of the lenticular halo ring around the glare, in degrees.
    /// The ring's width scales with it.
    pub sun_halo_radius: f32,
    /// How much brighter the glare peaks as the disk clears the horizon zone,
    /// before an eye exposed for the night side has adjusted. One is the
    /// physical answer and has no peak at all.
    pub sun_horizon_boost: f32,
    /// How far above the horizon zone, in zone widths, that peak decays back to
    /// the ordinary glare. Altitude stands in for the seconds an eye or a
    /// camera takes to settle, which at orbital rates is the same thing.
    pub sun_horizon_reach: f32,
    /// Thickness of the horizon zone in Sun diameters. Zero uses the painted
    /// annulus between the globe and the atmosphere shell alone, which is one
    /// or two pixels on a preview; the unit every other horizon effect is
    /// measured in.
    pub sun_horizon_depth: f32,
    /// How much the low atmosphere reddens the disk and the glare, as a scale
    /// on the air mass. One is the measured atmosphere and zero is the white
    /// Sun that knows nothing about the limb.
    pub sun_reddening: f32,
    /// How far the atmosphere lifts and flattens the disk near the horizon.
    /// Zero is the geometric Sun, one the coefficients derived from orbit.
    pub sun_refraction: f32,
    /// Brightness of the Moon's sunlit face, and the switch that puts the Moon
    /// in the scene at all: zero draws nothing.
    pub moon_brightness: f32,
    /// Multiplier on the Moon's radius, from its true angular size upward. The
    /// honest way to a larger Moon is a narrower `sky_fov`, which magnifies the
    /// sky around it too; this one magnifies the Moon alone.
    pub moon_size: f32,
    /// Floor under the Moon's unlit face: the earthshine that keeps a new moon
    /// from disappearing altogether.
    pub moon_earthshine: f32,
    /// How dark the Moon's shadow is drawn on the Earth during a solar
    /// eclipse, 0 to 1: one is the light the Moon leaves, zero no shadow.
    pub moon_shadow: f32,
    /// The brightness drawn where the Sun is fully covered, 0 to 0.5.
    pub moon_shadow_umbra: f32,
    /// How far beyond the umbra the shadow stays visible, as the light left
    /// at which it has faded out: 1 is the penumbra's outer edge.
    pub moon_shadow_reach: f32,
    /// How long the shadow stays dark going outward from the umbra, as the
    /// exponent on its light left: 1 / 2.2 is the display's own encoding,
    /// higher keeps it dark farther.
    pub moon_shadow_falloff: f32,
    /// Brightness of the diffuse Milky Way panorama, and the switch that puts
    /// it in the scene at all: zero skips the draw.
    pub milky_way_intensity: f32,

    // Color correction
    /// The color open water takes on the day map and on the night map, before
    /// gamma and saturation. The defaults are the colors the shipped packs
    /// carry, at which the surface draws as the textures have it;
    /// `the_real_packs_carry_the_default_ocean_colors` holds the two together.
    pub day_ocean_color: Rgb8,
    pub night_ocean_color: Rgb8,
    pub day_gamma: f32,
    pub day_saturation: f32,
    pub night_gamma: f32,
    pub night_saturation: f32,

    // Auto-refresh (wallpaper scheduler)
    pub auto_refresh_enabled: bool,
    pub auto_refresh_interval_minutes: u32,
    /// Whether an automatic refresh waits while another application covers
    /// the desktop, full screen or borderless. No control until there is a
    /// settings window; read at startup.
    pub auto_refresh_skip_fullscreen: bool,

    // Updates
    /// Whether the app asks for the release file once a day. Help > Check for
    /// Updates… works either way. No control in the window until there is a
    /// settings window, so a line in the file turns it off.
    pub update_check_enabled: bool,

    // Displays
    /// How this session's monitors relate to each other.
    ///
    /// Not a shader parameter, so it is not in `SceneParams` or its digest: it
    /// decides how many images a publish makes and how each is framed, not what
    /// a frame draws. `texture_resolution` is the precedent.
    pub display_mode: DisplayMode,
    /// The monitor a plan is anchored to, by the id its platform addresses it
    /// with; empty follows whatever the system calls primary.
    ///
    /// A `String` rather than an `Option<String>` in the file, because an empty
    /// value and a missing one mean the same thing here and one spelling in the
    /// TOML is one thing to explain.
    pub anchor_monitor: String,

    /// The time setting: `"live"`, or one instant in RFC 3339 in UTC.
    pub scene_time: SceneTime,

    // The controls over the preview
    /// Whether the camera panel and the time bar are hidden, leaving a button
    /// in the corner to bring them back. A setting of the window, not of what
    /// is drawn.
    pub overlays_hidden: bool,
    /// The zone the window shows times in.
    pub time_zone: TimeZoneChoice,
    /// Whether the time bar stays open and at full strength wherever the
    /// pointer is.
    pub time_bar_pinned: bool,

    // Window geometry (None on first launch — let the OS place the window)
    pub window_x: Option<i32>,
    pub window_y: Option<i32>,
    pub window_width: Option<u32>,
    pub window_height: Option<u32>,

    // File > Export Image…, saved after an export that succeeded.
    /// The size last exported; `None` until the first export, which starts
    /// from the anchor screen's size.
    pub export_width: Option<u32>,
    pub export_height: Option<u32>,
    pub export_format: ExportFormat,
    /// The PNG deflate level, 1 to 9.
    pub export_png_compression: u8,
    /// The JPEG quality, 1 to 100.
    pub export_jpeg_quality: u8,
    /// Where the last export went, without its extension; empty before the
    /// first, which starts from the Pictures folder.
    pub export_path: String,
}

/// The file format File > Export Image… writes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    #[default]
    Png,
    Jpeg,
}

impl AppConfig {
    /// Bring values a file could hold but the app cannot use back into range.
    ///
    /// Every load goes through here, so the rest of the app may treat a loaded
    /// config as valid. Serde's own defaults cover a *missing* field; this
    /// covers a present one with a value nothing offers.
    fn sanitize(&mut self) {
        self.texture_resolution = resolve_texture_resolution(self.texture_resolution);
        // The one parameter whose out-of-range value is not an ugly picture but
        // no picture at all: the perspective projection divides by
        // `tan(fov / 2)`, which is zero at 0 degrees and infinite at 180.
        self.camera_fov = self.camera_fov.clamp(CAMERA_FOV_MIN, CAMERA_FOV_MAX);
        // Camera mode reaches its whole effect at one and the slider stops
        // there, so a file holding more would draw a flare nothing on screen
        // can bring back.
        self.sun_flare = self.sun_flare.clamp(0.0, SUN_FLARE_MAX);
    }

    /// The monitor the wallpaper plan is anchored to, or `None` for the primary.
    pub fn anchor(&self) -> Option<String> {
        (!self.anchor_monitor.trim().is_empty()).then(|| self.anchor_monitor.clone())
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        let cam = CameraParams::default();
        Self {
            longitude: cam.longitude,
            latitude: cam.latitude,
            zoom: cam.zoom,
            sun_fixed: false,
            solar_time: 12.0,
            eclipse_follow: false,
            tilt: cam.tilt_deg,
            yaw: cam.yaw_deg,
            pitch: cam.pitch_deg,
            offset_x: cam.offset_x,
            offset_y: cam.offset_y,
            camera_fov: cam.fov_deg,
            texture_index: 3,
            texture_resolution: DEFAULT_TEXTURE_RESOLUTION,
            sample_count: 2,
            quality_tier: QualityTier::default_for_build(),
            terminator_width: 0.1,
            diffuse_shading: true,
            diffuse_floor: 0.70,
            diffuse_ramp: 0.20,
            spec_shininess: 100.0,
            spec_intensity: 0.17,
            fresnel_mix: 0.75,
            fresnel_exp: 4.0,
            clouds_enabled: true,
            cloud_opacity: 0.85,
            cloud_opacity_night: 0.45,
            cloud_haze_equator: 0.9,
            cloud_haze_pole: 1.3,
            cloud_haze_latitude: 55.0,
            cloud_haze_band: 25.0,
            cloud_floor_land: 0.25,
            cloud_gamma_land: 0.5,
            cloud_floor_ocean: 0.1,
            cloud_gamma_ocean: 0.75,
            cloud_night: 0.20,
            atmo_enabled: true,
            rayleigh_intensity: 0.5,
            rayleigh_sharpness: 50.0,
            rayleigh_haze: 0.55,
            nightglow_intensity: 0.25,
            nightglow_falloff: 15.0,
            nightglow_balance: 0.37,
            atmo_sunrise_glow: 1.0,
            atmo_sunrise_width: 20.0,
            sky_fov: 86.0,
            star_intensity: 2.0,
            star_size: 1.0,
            star_glow_strength: 0.5,
            star_glow_radius: 8.0,
            star_contrast: 0.3,
            star_mag_limit: 6.5,
            sun_glow: 1.2,
            sun_rays: 0.75,
            sun_flare: 0.15,
            sun_size: 1.0,
            sun_halo_radius: 3.0,
            sun_horizon_boost: 3.0,
            sun_horizon_reach: 4.0,
            sun_horizon_depth: 1.0,
            sun_reddening: 1.0,
            sun_refraction: 1.0,
            moon_brightness: 1.0,
            moon_size: 2.5,
            moon_earthshine: 0.15,
            moon_shadow: 0.98,
            moon_shadow_umbra: 0.03,
            moon_shadow_reach: 0.5,
            moon_shadow_falloff: 0.45,
            milky_way_intensity: 0.2,
            day_ocean_color: Rgb8::new(10, 30, 60),
            night_ocean_color: Rgb8::new(5, 5, 15),
            day_gamma: 1.0,
            day_saturation: 1.0,
            night_gamma: 1.0,
            night_saturation: 0.85,
            auto_refresh_enabled: false,
            auto_refresh_interval_minutes: 5,
            auto_refresh_skip_fullscreen: true,
            update_check_enabled: true,
            display_mode: DisplayMode::default(),
            anchor_monitor: String::new(),
            scene_time: SceneTime::Live,
            overlays_hidden: false,
            time_zone: TimeZoneChoice::Local,
            time_bar_pinned: false,
            window_x: None,
            window_y: None,
            window_width: None,
            window_height: None,
            export_width: None,
            export_height: None,
            export_format: ExportFormat::Png,
            export_png_compression: 3,
            export_jpeg_quality: 90,
            export_path: String::new(),
        }
    }
}

/// The config file, as [`crate::user_state::config_file`] resolves it.
pub(crate) fn config_path() -> Option<PathBuf> {
    crate::user_state::config_file()
}

/// Load the app configuration from the standard path.
///
/// [`load_config_from`] does the work and states what a failure gives back.
/// Writes nothing; [`load_and_upgrade_config`] is the startup load that also
/// writes a migrated file back.
pub fn load_config() -> AppConfig {
    let Some(path) = config_path() else {
        warn!("could not determine config directory");
        return AppConfig::default();
    };
    load_config_from(&path)
}

/// The startup load: [`load_config`], and a file from an older build is
/// written back at this build's version, with the original kept beside it as
/// `config.v{N}.toml`.
///
/// For the one load at startup, before the window and the IPC listener exist,
/// so no other writer of the file is running; every later load is
/// [`load_config`].
pub fn load_and_upgrade_config() -> AppConfig {
    let Some(path) = config_path() else {
        warn!("could not determine config directory");
        return AppConfig::default();
    };
    load_and_upgrade(&path)
}

/// Load config from a specific path.
///
/// A file from an older build is migrated in memory only: nothing is written,
/// so a file handed to `render --config` keeps its bytes.
///
/// Returns `AppConfig::default()` if the file does not exist, cannot be read,
/// or contains invalid TOML. A read or parse failure is logged at `warn`, and
/// the next save to `path` keeps a copy of the file; see [`save_config`].
pub fn load_config_from(path: &Path) -> AppConfig {
    load(path).map_or_else(AppConfig::default, |loaded| loaded.config)
}

/// A config file as it was read and as it loads.
struct Loaded {
    original: String,
    migrated: Migrated,
    config: AppConfig,
}

/// The files whose last failed load no save has dealt with yet.
///
/// The settings this process holds are not the ones in such a file, so a save
/// must keep it even where it reads well by then: a lock can go away, and a
/// person can repair the file while the app runs.
static NOT_LOADED: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

fn not_loaded() -> MutexGuard<'static, BTreeSet<PathBuf>> {
    NOT_LOADED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Parse and migrate the text of a config file, leaving its values as they are.
fn parse(text: &str) -> Result<(Migrated, AppConfig), toml::de::Error> {
    let mut doc = toml::from_str::<toml::Table>(text)?;
    let migrated = migrate(&mut doc);
    let file = doc.try_into::<ConfigFile>()?;
    Ok((migrated, file.sunlit.earth))
}

/// Parse, migrate, deserialize and sanitize `path`, or `None` when it holds
/// nothing usable, which every caller answers with the defaults.
fn load(path: &Path) -> Option<Loaded> {
    let original = match fs::read_to_string(path) {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            warn!(path = %path.display(), error = %e, "could not read config file");
            not_loaded().insert(path.to_path_buf());
            return None;
        }
    };
    match parse(&original) {
        Ok((migrated, mut config)) => {
            config.sanitize();
            migrated.log(path);
            Some(Loaded {
                original,
                migrated,
                config,
            })
        }
        Err(e) => {
            warn!(path = %path.display(), error = %e, "could not parse config file");
            not_loaded().insert(path.to_path_buf());
            None
        }
    }
}

/// [`load_config_from`], then write a file from an older build back at this
/// build's version once its original is safe in [`backup_path`].
///
/// A file that fails to load is left as it is, for the next save to set aside.
fn load_and_upgrade(path: &Path) -> AppConfig {
    let Some(loaded) = load(path) else {
        return AppConfig::default();
    };
    if loaded.migrated.upgraded() && back_up(path, loaded.migrated.from_version, &loaded.original) {
        save_config_to(&loaded.config, path);
    }
    loaded.config
}

/// Where the original of a file migrated from `version` is kept:
/// `config.toml` becomes `config.v0.toml`.
fn backup_path(path: &Path, version: u32) -> PathBuf {
    let mut name = path.file_stem().map_or_default(OsStr::to_os_string);
    name.push(format!(".v{version}"));
    if let Some(extension) = path.extension() {
        name.push(".");
        name.push(extension);
    }
    path.with_file_name(name)
}

/// Keep `original` at [`backup_path`] unless a backup of that version already
/// exists, so the backup is the first file of that version this install had.
/// Returns whether a backup is in place.
fn back_up(path: &Path, version: u32, original: &str) -> bool {
    let backup = backup_path(path, version);
    if backup.exists() {
        return true;
    }
    if let Err(e) = write_whole(&backup, original.as_bytes()) {
        warn!(
            path = %backup.display(),
            error = %e,
            "could not back up the config file, leaving it at its old version"
        );
        return false;
    }
    true
}

/// Put `bytes` at `path` in one step, leaving nothing behind on a failure.
fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let unfinished = crate::files::unfinished(path, "~");
    fs::write(&unfinished, bytes)
        .and_then(|()| fs::rename(&unfinished, path))
        .inspect_err(|_| {
            let _ = fs::remove_file(&unfinished);
        })
}

/// Copy a config file that did not load to `config.toml.bad`, so that a save
/// can replace it. Returns whether the save may go ahead: not where the file
/// cannot be read or copied.
///
/// An earlier copy is never overwritten. It may be the one that holds the
/// person's settings, with only defaults in the files since, so a further copy
/// is numbered, `config.toml.bad.1` and up, unless its bytes are kept already.
fn set_aside_if_not_loaded(path: &Path) -> bool {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return true,
        Err(e) => {
            warn!(path = %path.display(), error = %e, "could not read the config file about to be replaced; config not saved");
            return false;
        }
    };
    let loads = || str::from_utf8(&bytes).is_ok_and(|text| parse(text).is_ok());
    if !not_loaded().contains(path) && loads() {
        return true;
    }

    let mut copy = path.as_os_str().to_os_string();
    copy.push(".bad");
    let first = copy.clone();
    for number in 1.. {
        let candidate = Path::new(&copy);
        if fs::read(candidate).is_ok_and(|kept| kept == bytes) {
            return true;
        }
        if !candidate.exists() {
            break;
        }
        copy.clone_from(&first);
        copy.push(format!(".{number}"));
    }
    let copy = PathBuf::from(copy);
    match write_whole(&copy, &bytes) {
        Ok(()) => {
            warn!(path = %path.display(), copy = %copy.display(), "kept a copy of the config file that did not load");
            true
        }
        Err(e) => {
            warn!(copy = %copy.display(), error = %e, "could not copy the config file that did not load; config not saved");
            false
        }
    }
}

/// Save the app configuration to disk.
///
/// Uses an atomic write strategy: writes to a temporary file with a `~`
/// suffix, then renames it to the final path. Creates the parent directory
/// if it does not exist. Errors are logged at `warn` and never propagated.
///
/// A file in the way that did not load is copied to `config.toml.bad` first,
/// and where that is not possible nothing is saved.
pub fn save_config(config: &AppConfig) {
    let Some(path) = config_path() else {
        warn!("could not determine config directory; config not saved");
        return;
    };
    save_config_to(config, &path);
}

/// Save config to a specific path (used by both the public API and tests).
fn save_config_to(config: &AppConfig, path: &Path) {
    if !set_aside_if_not_loaded(path) {
        return;
    }
    let file = ConfigFile {
        version: CONFIG_VERSION,
        sunlit: SunlitSection {
            earth: config.clone(),
        },
    };
    crate::files::write_toml(&file, path, "config");
    not_loaded().remove(path);
}

/// Find the index in `aa_counts` of the count the renderer draws with when
/// `desired` is asked for: `desired` itself, or the highest count below it, or
/// the lowest on offer when every count is above it.
///
/// Through the renderer's own `resolve_sample_count`, so the combo box shows
/// the count the engine draws with.
///
/// Returns the index as `i32` for direct use with Slint's `set_aa_index()`.
pub fn find_sample_count_index(aa_counts: &[u32], desired: u32) -> i32 {
    let resolved = crate::renderer::resolve_sample_count(desired, aa_counts, u32::MAX);
    slint_index(aa_counts.iter().position(|&c| c == resolved).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use approx::assert_relative_eq;

    use super::*;
    use crate::scene::camera::DEFAULT_CAMERA_FOV;
    use crate::test_support::ScratchDir;

    // --- config_path resolution ---

    #[test]
    fn the_config_file_saved_and_loaded_is_the_one_user_state_names() {
        let dir = ScratchDir::new("config_user_state");
        let _guard = crate::user_state::scratch_for_this_thread(dir.path());
        let path = config_path().expect("a scratch folder resolves");
        assert_eq!(Some(path.clone()), crate::user_state::config_file());
        assert!(path.starts_with(dir.path()), "{}", path.display());

        let config = AppConfig {
            window_x: Some(17),
            ..AppConfig::default()
        };
        save_config(&config);
        assert!(path.is_file(), "save_config wrote {}", path.display());
        assert_eq!(load_config().window_x, Some(17));
    }

    #[test]
    #[should_panic(expected = "has not claimed user state")]
    fn the_config_file_is_refused_to_a_test_without_a_scratch_folder() {
        let _ = load_config();
    }

    // --- AppConfig defaults and serde ---

    #[test]
    fn default_values_match_camera_params() {
        let config = AppConfig::default();
        let cam = CameraParams::default();
        assert_relative_eq!(config.longitude, cam.longitude);
        assert_relative_eq!(config.latitude, cam.latitude);
        assert_relative_eq!(config.zoom, cam.zoom);
        assert_relative_eq!(config.offset_x, cam.offset_x);
        assert_relative_eq!(config.offset_y, cam.offset_y);
        assert_relative_eq!(config.tilt, cam.tilt_deg);
        assert_relative_eq!(config.yaw, cam.yaw_deg);
        assert_relative_eq!(config.pitch, cam.pitch_deg);
    }

    /// Every default is already inside the range the loader enforces, so a
    /// fresh config is a fixed point of the repair pass rather than something
    /// `sanitize` rewrites on the way in.
    #[test]
    fn the_defaults_survive_the_loaders_own_repairs() {
        let mut config = AppConfig::default();
        config.sanitize();
        assert_eq!(config, AppConfig::default());
    }

    /// Every field a file leaves out arrives at its default, including the ones
    /// nobody thought to list. `AppConfig` derives `PartialEq`, so one
    /// comparison against a default carrying the single present field covers
    /// the whole struct.
    #[test]
    fn a_field_a_file_leaves_out_arrives_at_its_default() {
        let config: AppConfig = toml::from_str("longitude = 42.0").unwrap();
        assert_eq!(
            config,
            AppConfig {
                longitude: 42.0,
                ..AppConfig::default()
            }
        );
    }

    #[test]
    fn a_lens_flare_past_the_sliders_end_loads_clamped() {
        let scratch = ScratchDir::new("config_clamp_sun_flare");
        let path = scratch.join("config.toml");

        fs::write(&path, "[sunlit.earth]\nsun_flare = 1.8\n").unwrap();
        assert_relative_eq!(load_config_from(&path).sun_flare, SUN_FLARE_MAX);
        fs::write(&path, "[sunlit.earth]\nsun_flare = -0.5\n").unwrap();
        assert_relative_eq!(load_config_from(&path).sun_flare, 0.0);
    }

    #[test]
    fn the_earth_lens_defaults_to_the_narrow_one_the_presets_were_framed_at() {
        assert_relative_eq!(AppConfig::default().camera_fov, DEFAULT_CAMERA_FOV);
    }

    #[test]
    fn loading_a_config_with_a_degenerate_lens_repairs_it() {
        let scratch = ScratchDir::new("config_bad_fov");
        let path = scratch.join("config.toml");

        fs::write(&path, "[sunlit.earth]\ncamera_fov = 180.0\n").unwrap();
        assert_relative_eq!(load_config_from(&path).camera_fov, CAMERA_FOV_MAX);

        fs::write(&path, "[sunlit.earth]\ncamera_fov = 0.0\n").unwrap();
        assert_relative_eq!(load_config_from(&path).camera_fov, CAMERA_FOV_MIN);
    }

    #[test]
    fn serde_round_trip() {
        let config = AppConfig::default();
        let toml_str = toml::to_string_pretty(&config).unwrap();
        let parsed: AppConfig = toml::from_str(&toml_str).unwrap();
        assert_eq!(config, parsed);
    }

    #[test]
    fn default_window_geometry_is_none() {
        let config = AppConfig::default();
        assert!(config.window_x.is_none());
        assert!(config.window_y.is_none());
        assert!(config.window_width.is_none());
        assert!(config.window_height.is_none());
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn serde_round_trip_non_default() {
        let config = AppConfig {
            longitude: 42.5,
            latitude: -15.0,
            zoom: 0.8,
            sun_fixed: true,
            solar_time: 18.25,
            eclipse_follow: true,
            tilt: 30.0,
            yaw: -10.0,
            pitch: 5.0,
            offset_x: 0.3,
            offset_y: -0.2,
            camera_fov: 35.0,
            texture_index: 1,
            texture_resolution: 2048,
            sample_count: 4,
            quality_tier: QualityTier::Medium,
            terminator_width: 0.2,
            diffuse_shading: false,
            diffuse_floor: 0.75,
            diffuse_ramp: 0.5,
            spec_shininess: 200.0,
            spec_intensity: 0.6,
            fresnel_mix: 0.5,
            fresnel_exp: 3.0,
            clouds_enabled: false,
            cloud_opacity: 0.6,
            cloud_opacity_night: 0.45,
            cloud_haze_equator: 0.4,
            cloud_haze_pole: 1.7,
            cloud_haze_latitude: 45.0,
            cloud_haze_band: 25.0,
            cloud_floor_land: 0.2,
            cloud_gamma_land: 0.3,
            cloud_floor_ocean: 0.05,
            cloud_gamma_ocean: 1.4,
            cloud_night: 0.4,
            atmo_enabled: false,
            rayleigh_intensity: 0.7,
            rayleigh_sharpness: 8.0,
            rayleigh_haze: 0.4,
            nightglow_intensity: 0.5,
            nightglow_falloff: 6.0,
            nightglow_balance: 0.3,
            atmo_sunrise_glow: 1.6,
            atmo_sunrise_width: 55.0,
            sky_fov: 110.0,
            star_intensity: 0.7,
            star_size: 1.4,
            star_glow_strength: 0.6,
            star_glow_radius: 8.0,
            star_contrast: 0.7,
            star_mag_limit: 5.8,
            sun_glow: 1.4,
            sun_rays: 0.3,
            sun_flare: 0.9,
            sun_size: 2.5,
            sun_halo_radius: 4.5,
            sun_horizon_boost: 2.0,
            sun_horizon_reach: 6.0,
            sun_horizon_depth: 2.0,
            sun_reddening: 0.7,
            sun_refraction: 1.5,
            moon_brightness: 1.3,
            moon_size: 2.5,
            moon_earthshine: 0.12,
            moon_shadow: 0.4,
            moon_shadow_umbra: 0.3,
            moon_shadow_reach: 0.6,
            moon_shadow_falloff: 1.5,
            milky_way_intensity: 0.8,
            day_ocean_color: Rgb8::new(0, 64, 255),
            night_ocean_color: Rgb8::new(255, 128, 1),
            day_gamma: 1.5,
            day_saturation: 0.8,
            night_gamma: 2.0,
            night_saturation: 0.5,
            display_mode: DisplayMode::AcrossScreens,
            anchor_monitor: "DP-2".to_owned(),
            auto_refresh_enabled: true,
            auto_refresh_interval_minutes: 15,
            auto_refresh_skip_fullscreen: false,
            update_check_enabled: false,
            scene_time: SceneTime::fixed(time::macros::datetime!(2030-03-17 14:30 UTC)),
            overlays_hidden: true,
            time_zone: TimeZoneChoice::Utc,
            time_bar_pinned: true,
            window_x: Some(100),
            window_y: Some(200),
            window_width: Some(1024),
            window_height: Some(768),
            export_width: Some(5120),
            export_height: Some(1440),
            export_format: ExportFormat::Jpeg,
            export_png_compression: 7,
            export_jpeg_quality: 75,
            export_path: "/pictures/globe".to_owned(),
        };
        let toml_str = toml::to_string_pretty(&config).unwrap();
        let parsed: AppConfig = toml::from_str(&toml_str).unwrap();
        assert_eq!(config, parsed);
    }

    /// The two ocean colors are stored as their hex text and read back
    /// exactly, and a file without them takes the defaults.
    #[test]
    fn the_ocean_colors_are_stored_as_hex() {
        let scratch = ScratchDir::new("config_ocean_colors");
        let path = scratch.join("config.toml");
        let config = AppConfig {
            day_ocean_color: Rgb8::new(0x12, 0xab, 0xff),
            night_ocean_color: Rgb8::new(0, 0, 1),
            ..AppConfig::default()
        };
        save_config_to(&config, &path);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("day_ocean_color = \"#12abff\""), "{text}");
        assert!(text.contains("night_ocean_color = \"#000001\""), "{text}");
        assert_eq!(load_config_from(&path), config);

        fs::write(
            &path,
            "[sunlit.earth]
longitude = 12.0
",
        )
        .unwrap();
        let without = load_config_from(&path);
        assert_eq!(
            without.day_ocean_color,
            AppConfig::default().day_ocean_color
        );
        assert_eq!(
            without.night_ocean_color,
            AppConfig::default().night_ocean_color
        );
    }

    /// A color that is not `#rrggbb` fails the file as a value of the wrong
    /// type does: the whole file loads as the defaults.
    #[test]
    fn a_malformed_ocean_color_fails_the_file_like_a_malformed_float() {
        let scratch = ScratchDir::new("config_bad_ocean_color");
        let path = scratch.join("config.toml");
        for bad in ["\"#0a1e3\"", "\"blue\"", "12", "\"#0a1e3cff\""] {
            fs::write(
                &path,
                format!(
                    "[sunlit.earth]
longitude = 12.0
day_ocean_color = {bad}
"
                ),
            )
            .unwrap();
            assert_eq!(load_config_from(&path), AppConfig::default(), "{bad}");
        }
        fs::write(
            &path,
            "[sunlit.earth]
longitude = 12.0
day_gamma = \"x\"
",
        )
        .unwrap();
        assert_eq!(load_config_from(&path), AppConfig::default());
        fs::write(
            &path,
            "[sunlit.earth]
longitude = 12.0
day_ocean_color = \"0A1E3D\"
",
        )
        .unwrap();
        assert_eq!(
            load_config_from(&path),
            AppConfig {
                longitude: 12.0,
                day_ocean_color: Rgb8::new(10, 30, 61),
                ..AppConfig::default()
            },
            "without the hash and in upper case"
        );
    }

    #[test]
    fn deserialize_empty_string() {
        let config: AppConfig = toml::from_str("").unwrap();
        assert_eq!(config, AppConfig::default());
    }

    #[test]
    fn the_default_time_is_live() {
        assert_eq!(AppConfig::default().scene_time, SceneTime::Live);
    }

    #[test]
    fn a_display_mode_this_build_does_not_have_loads_as_the_default() {
        let config: AppConfig = toml::from_str(
            "display_mode = \"every-other-screen\"
anchor_monitor = \"DP-9\"
sky_fov = 111.0
",
        )
        .expect("an unknown mode must not fail the whole file");
        assert_eq!(config.display_mode, DisplayMode::default());
        assert_relative_eq!(config.sky_fov, 111.0);
        // The anchor is a name, not an enumeration, so a screen this session
        // does not have is kept: it is the screen somebody chose, and it comes
        // back when they plug it in again.
        assert_eq!(config.anchor(), Some("DP-9".to_owned()));
    }

    #[test]
    fn an_empty_anchor_is_the_system_primary() {
        let config = AppConfig::default();
        assert_eq!(config.display_mode, DisplayMode::EveryScreen);
        assert_eq!(config.anchor(), None);
        let blank = AppConfig {
            anchor_monitor: "   ".to_owned(),
            ..AppConfig::default()
        };
        assert_eq!(blank.anchor(), None);
    }

    #[test]
    fn deserialize_unknown_fields_ignored() {
        let config: AppConfig = toml::from_str("future_field = true").unwrap();
        assert_eq!(config, AppConfig::default());
    }

    // --- Config file I/O ---

    #[test]
    fn load_from_nonexistent_returns_default() {
        let scratch = ScratchDir::new("config_nonexistent");
        let config = load_config_from(&scratch.join("config.toml"));
        assert_eq!(config, AppConfig::default());
    }

    #[test]
    #[expect(clippy::too_many_lines, reason = "one literal names every key")]
    fn save_and_load_round_trip() {
        let scratch = ScratchDir::new("config_roundtrip");
        let path = scratch.join("config.toml");

        // A tier this build does not default to, so a repair that reset the
        // field could not pass by accident.
        let tier = if QualityTier::default_for_build() == QualityTier::High {
            QualityTier::Low
        } else {
            QualityTier::High
        };
        let config = AppConfig {
            longitude: 99.0,
            latitude: -45.0,
            zoom: 0.6,
            sun_fixed: true,
            solar_time: 3.5,
            eclipse_follow: true,
            tilt: 15.0,
            yaw: 20.0,
            pitch: -5.0,
            offset_x: 0.1,
            offset_y: -0.3,
            camera_fov: 65.0,
            texture_index: 2,
            texture_resolution: 2048,
            sample_count: 4,
            quality_tier: tier,
            terminator_width: 0.15,
            diffuse_shading: false,
            diffuse_floor: 0.8,
            diffuse_ramp: 0.4,
            spec_shininess: 300.0,
            spec_intensity: 0.8,
            fresnel_mix: 0.7,
            fresnel_exp: 4.0,
            clouds_enabled: false,
            cloud_opacity: 0.6,
            cloud_opacity_night: 0.95,
            cloud_haze_equator: 0.3,
            cloud_haze_pole: 1.6,
            cloud_haze_latitude: 55.0,
            cloud_haze_band: 35.0,
            cloud_floor_land: 0.15,
            cloud_gamma_land: 0.5,
            cloud_floor_ocean: 0.35,
            cloud_gamma_ocean: 1.2,
            cloud_night: 0.1,
            atmo_enabled: false,
            rayleigh_intensity: 0.5,
            rayleigh_sharpness: 7.0,
            rayleigh_haze: 0.5,
            nightglow_intensity: 0.4,
            nightglow_falloff: 5.0,
            nightglow_balance: 0.6,
            atmo_sunrise_glow: 0.4,
            atmo_sunrise_width: 20.0,
            sky_fov: 155.0,
            star_intensity: 0.8,
            star_size: 1.6,
            star_glow_strength: 0.5,
            star_glow_radius: 7.5,
            star_contrast: 0.65,
            star_mag_limit: 6.2,
            sun_glow: 0.8,
            sun_rays: 0.9,
            sun_flare: 0.4,
            sun_size: 5.0,
            sun_halo_radius: 7.0,
            sun_horizon_boost: 6.0,
            sun_horizon_reach: 1.5,
            sun_horizon_depth: 0.5,
            sun_reddening: 1.4,
            sun_refraction: 0.25,
            moon_brightness: 0.6,
            moon_size: 6.0,
            moon_earthshine: 0.3,
            moon_shadow: 0.7,
            moon_shadow_umbra: 0.15,
            moon_shadow_reach: 0.35,
            moon_shadow_falloff: 2.5,
            milky_way_intensity: 1.6,
            day_ocean_color: Rgb8::new(200, 120, 7),
            night_ocean_color: Rgb8::new(1, 2, 3),
            day_gamma: 1.8,
            day_saturation: 0.6,
            night_gamma: 2.2,
            night_saturation: 1.5,
            display_mode: DisplayMode::AcrossScreens,
            anchor_monitor: "DP-2".to_owned(),
            auto_refresh_enabled: true,
            auto_refresh_interval_minutes: 10,
            auto_refresh_skip_fullscreen: false,
            update_check_enabled: false,
            scene_time: SceneTime::fixed(time::macros::datetime!(2020-07-18 08:15:30.25 UTC)),
            overlays_hidden: true,
            time_zone: TimeZoneChoice::Utc,
            time_bar_pinned: true,
            window_x: Some(50),
            window_y: Some(75),
            window_width: Some(800),
            window_height: Some(600),
            export_width: Some(800),
            export_height: Some(1600),
            export_format: ExportFormat::Jpeg,
            export_png_compression: 9,
            export_jpeg_quality: 60,
            export_path: "/elsewhere/earth".to_owned(),
        };

        save_config_to(&config, &path);
        let loaded = load_config_from(&path);
        assert_eq!(config, loaded);
    }

    #[test]
    fn save_creates_parent_directory() {
        let scratch = ScratchDir::new("config_mkdir");
        let path = scratch.join("nested").join("config.toml");

        save_config_to(&AppConfig::default(), &path);
        assert!(path.exists());
    }

    #[test]
    fn save_atomic_write_uses_tilde() {
        let scratch = ScratchDir::new("config_atomic");
        let path = scratch.join("config.toml");

        save_config_to(&AppConfig::default(), &path);

        assert!(path.exists());
        assert!(
            !path.with_extension("toml~").exists(),
            "the unfinished file must be gone once the rename completes"
        );
    }

    #[test]
    fn load_corrupt_file_returns_default() {
        let scratch = ScratchDir::new("config_corrupt");
        let path = scratch.join("config.toml");

        fs::write(&path, "{{{invalid toml content").unwrap();
        assert_eq!(load_config_from(&path), AppConfig::default());
    }

    /// The same field-by-field default filling as
    /// `a_field_a_file_leaves_out_arrives_at_its_default`, through the file
    /// path, which adds the `[sunlit.earth]` section and the repair pass.
    #[test]
    fn load_partial_file_fills_defaults() {
        let scratch = ScratchDir::new("config_partial");
        let path = scratch.join("config.toml");

        fs::write(&path, "[sunlit.earth]\nlongitude = 99.0\n").unwrap();
        assert_eq!(
            load_config_from(&path),
            AppConfig {
                longitude: 99.0,
                ..AppConfig::default()
            }
        );
    }

    #[test]
    fn serde_window_geometry_none_omitted() {
        let file = ConfigFile::default();
        let toml_str = toml::to_string_pretty(&file).unwrap();
        // None fields should not appear in the TOML output
        assert!(!toml_str.contains("window_x"));
        assert!(!toml_str.contains("window_y"));
        assert!(!toml_str.contains("window_width"));
        assert!(!toml_str.contains("window_height"));
    }

    #[test]
    fn serde_window_geometry_round_trip() {
        let config = AppConfig {
            window_x: Some(100),
            window_y: Some(200),
            window_width: Some(1920),
            window_height: Some(1080),
            ..AppConfig::default()
        };
        let file = ConfigFile {
            sunlit: SunlitSection { earth: config },
            ..ConfigFile::default()
        };
        let toml_str = toml::to_string_pretty(&file).unwrap();
        let parsed: ConfigFile = toml::from_str(&toml_str).unwrap();
        assert_eq!(parsed.sunlit.earth.window_x, Some(100));
        assert_eq!(parsed.sunlit.earth.window_y, Some(200));
        assert_eq!(parsed.sunlit.earth.window_width, Some(1920));
        assert_eq!(parsed.sunlit.earth.window_height, Some(1080));
    }

    #[test]
    fn config_file_contains_sunlit_earth_table() {
        let file = ConfigFile::default();
        let toml_str = toml::to_string_pretty(&file).unwrap();
        let table = toml_str.find("[sunlit.earth]").expect("the table");
        let version = toml_str
            .find(&format!("version = {CONFIG_VERSION}\n"))
            .expect("the version");
        assert!(version < table, "{toml_str}");
    }

    // --- versions and migration ---

    const V0_2_2: &str = include_str!("fixtures/v0.2.2.toml");

    /// A file as the build before versions wrote it, holding the given keys.
    fn write_unstamped(scratch: &ScratchDir, keys: &str) -> PathBuf {
        let path = scratch.join("config.toml");
        fs::write(&path, format!("[sunlit.earth]\n{keys}")).unwrap();
        path
    }

    fn file_version(path: &Path) -> Option<toml::Value> {
        let doc: toml::Table = toml::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        doc.get("version").cloned()
    }

    fn stamped() -> toml::Value {
        toml::Value::Integer(i64::from(CONFIG_VERSION))
    }

    /// The steps bring the migrated keys to today's defaults, and every other
    /// key of a full 0.2.2 file keeps the value the file holds.
    #[test]
    fn a_file_from_0_2_2_loads_its_own_values_and_the_migrated_defaults() {
        let scratch = ScratchDir::new("config_v022");
        let path = scratch.join("config.toml");
        fs::write(&path, V0_2_2).unwrap();

        let as_written: ConfigFile = toml::from_str(V0_2_2).unwrap();
        let as_written = as_written.sunlit.earth;
        assert_eq!(
            (
                as_written.texture_resolution,
                as_written.sample_count,
                as_written.cloud_opacity_night
            ),
            (4096, 8, 0.55),
            "the fixture holds 0.2.2's defaults"
        );
        assert_relative_eq!(as_written.sky_fov, 140.0);
        let defaults = AppConfig::default();
        assert_eq!(
            load_config_from(&path),
            AppConfig {
                texture_resolution: defaults.texture_resolution,
                sample_count: defaults.sample_count,
                cloud_opacity_night: defaults.cloud_opacity_night,
                sky_fov: defaults.sky_fov,
                ..as_written
            }
        );
    }

    /// A version 3 file, whose sky and horizontal pan were measured across the
    /// width, loads with both on the short edge and the rest as it was.
    #[test]
    fn a_file_from_version_3_loads_its_framing_on_the_short_edge() {
        let scratch = ScratchDir::new("config_v3");
        let path = scratch.join("config.toml");
        fs::write(
            &path,
            "version = 3\n[sunlit.earth]\nsky_fov = 140.0\noffset_x = 0.45\noffset_y = -0.2\n\
             camera_fov = 25.0\n",
        )
        .unwrap();
        let loaded = load_config_from(&path);
        assert_relative_eq!(loaded.sky_fov, AppConfig::default().sky_fov);
        assert_relative_eq!(loaded.offset_x, 0.8, epsilon = 1e-6);
        assert_relative_eq!(loaded.offset_y, -0.2);
        assert_relative_eq!(loaded.camera_fov, 25.0);

        fs::write(&path, "version = 3\n[sunlit.earth]\nlongitude = 42.0\n").unwrap();
        let loaded = load_config_from(&path);
        assert_relative_eq!(loaded.sky_fov, AppConfig::default().sky_fov);
        assert_relative_eq!(loaded.offset_x, AppConfig::default().offset_x);
    }

    #[test]
    fn the_startup_load_writes_the_migrated_file_back_and_keeps_the_original() {
        let scratch = ScratchDir::new("config_upgrade");
        let path = write_unstamped(&scratch, "texture_resolution = 4096\nsample_count = 8\n");
        let original = fs::read(&path).unwrap();

        let loaded = load_and_upgrade(&path);
        let defaults = AppConfig::default();
        assert_eq!(
            (loaded.texture_resolution, loaded.sample_count),
            (defaults.texture_resolution, defaults.sample_count)
        );
        assert_eq!(file_version(&path), Some(stamped()));
        assert_eq!(load_config_from(&path), loaded);
        assert_eq!(fs::read(scratch.join("config.v0.toml")).unwrap(), original);
    }

    #[test]
    fn a_value_other_than_the_old_default_survives_and_msaa_is_reset() {
        let scratch = ScratchDir::new("config_kept_choice");
        let path = write_unstamped(&scratch, "texture_resolution = 2048\nsample_count = 4\n");
        let loaded = load_config_from(&path);
        assert_eq!(loaded.texture_resolution, 2048);
        assert_eq!(loaded.sample_count, AppConfig::default().sample_count);

        let path = write_unstamped(&scratch, "texture_resolution = 2048\n");
        assert_eq!(
            load_config_from(&path).sample_count,
            AppConfig::default().sample_count
        );
    }

    #[test]
    fn a_choice_made_after_the_migration_is_kept() {
        let scratch = ScratchDir::new("config_current");
        let path = scratch.join("config.toml");
        let contents = format!(
            "version = {CONFIG_VERSION}\n[sunlit.earth]\ntexture_resolution = 4096\nsample_count = 8\n"
        );
        fs::write(&path, &contents).unwrap();

        let loaded = load_and_upgrade(&path);
        assert_eq!((loaded.texture_resolution, loaded.sample_count), (4096, 8));
        assert_eq!(fs::read_to_string(&path).unwrap(), contents);
        assert!(!scratch.join("config.v0.toml").exists());
    }

    #[test]
    fn a_file_from_a_newer_build_loads_without_migration_and_is_not_written() {
        let scratch = ScratchDir::new("config_newer");
        let path = scratch.join("config.toml");
        let newer = CONFIG_VERSION + 1;
        let contents = format!(
            "version = {newer}\n[sunlit.earth]\ntexture_resolution = 4096\nsample_count = 8\nfuture_key = true\n"
        );
        fs::write(&path, &contents).unwrap();

        let loaded = load_and_upgrade(&path);
        assert_eq!((loaded.texture_resolution, loaded.sample_count), (4096, 8));
        assert_eq!(fs::read_to_string(&path).unwrap(), contents);
        assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_version_too_large_for_the_build_does_not_reset_the_settings() {
        let scratch = ScratchDir::new("config_huge_version");
        let path = scratch.join("config.toml");
        let huge = u64::from(u32::MAX) + 1;
        fs::write(
            &path,
            format!("version = {huge}\n[sunlit.earth]\nlongitude = 42.0\n"),
        )
        .unwrap();
        assert_relative_eq!(load_config_from(&path).longitude, 42.0);
    }

    #[test]
    fn loading_from_a_given_path_never_writes() {
        let scratch = ScratchDir::new("config_pure");
        let path = write_unstamped(&scratch, "texture_resolution = 4096\nsample_count = 8\n");
        let original = fs::read(&path).unwrap();

        let loaded = load_config_from(&path);
        assert_eq!(loaded.sample_count, AppConfig::default().sample_count);
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 1);
    }

    #[test]
    fn every_save_stamps_the_build_version_above_the_table() {
        let scratch = ScratchDir::new("config_stamp");
        let path = scratch.join("config.toml");
        save_config_to(&AppConfig::default(), &path);

        assert_eq!(file_version(&path), Some(stamped()));
        let contents = fs::read_to_string(&path).unwrap();
        assert!(
            contents.starts_with(&format!("version = {CONFIG_VERSION}\n")),
            "{contents}"
        );
    }

    #[test]
    fn a_file_the_steps_leave_unchanged_is_still_stamped() {
        let scratch = ScratchDir::new("config_stamp_unchanged");
        let path = write_unstamped(&scratch, "longitude = 12.0\n");
        let loaded = load_and_upgrade(&path);
        assert_eq!(file_version(&path), Some(stamped()));
        assert_eq!(load_config_from(&path), loaded);
        assert!(scratch.join("config.v0.toml").exists());
    }

    /// A downgrade round trip leaves a second file at the same old version;
    /// the backup stays the first one.
    #[test]
    fn a_second_upgrade_from_the_same_version_keeps_the_first_backup() {
        let scratch = ScratchDir::new("config_backup_once");
        let path = write_unstamped(&scratch, "longitude = 1.0\n");
        let first = fs::read(&path).unwrap();
        load_and_upgrade(&path);

        write_unstamped(&scratch, "longitude = 2.0\n");
        let loaded = load_and_upgrade(&path);
        assert_relative_eq!(loaded.longitude, 2.0);
        assert_eq!(file_version(&path), Some(stamped()));
        assert_eq!(fs::read(scratch.join("config.v0.toml")).unwrap(), first);
    }

    #[test]
    fn a_file_that_does_not_load_is_neither_backed_up_nor_rewritten() {
        let scratch = ScratchDir::new("config_upgrade_corrupt");
        let path = scratch.join("config.toml");
        for contents in [
            "{{{invalid toml content",
            "[sunlit.earth]\nlongitude = \"east\"\n",
        ] {
            fs::write(&path, contents).unwrap();
            assert_eq!(load_and_upgrade(&path), AppConfig::default());
            assert_eq!(fs::read_to_string(&path).unwrap(), contents);
            assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 1);
        }
    }

    /// Every file beside `path` whose name says it did not load, in name order.
    fn kept_aside(path: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(path.parent().expect("a parent"))
            .expect("the scratch directory")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".bad"))
            .collect();
        names.sort();
        names
    }

    #[test]
    fn closing_the_window_keeps_a_config_that_did_not_load() {
        let scratch = ScratchDir::new("config_bad_kept");
        let _user_state = crate::user_state::scratch_for_this_thread(scratch.path());
        let path = config_path().expect("the scratch config");
        let typo = "[sunlit.earth]\nlatitude = 12.0\nlongitude = \"two\"\n";
        fs::write(&path, typo).expect("write the config");

        save_window_geometry(1, 2, 300, 200);

        assert_eq!(
            fs::read_to_string(scratch.join("config.toml.bad")).expect("a copy"),
            typo
        );
        assert_eq!(load_config().window_x, Some(1));

        // The file is this build's own now, and no later save touches the copy.
        save_window_geometry(3, 4, 300, 200);
        save_config(&load_config());
        assert_eq!(kept_aside(&path), ["config.toml.bad"]);
        assert_eq!(
            fs::read_to_string(scratch.join("config.toml.bad")).expect("the copy"),
            typo
        );
        assert_eq!(load_config().window_x, Some(3));
    }

    #[test]
    fn a_second_config_that_does_not_load_leaves_the_first_copy_alone() {
        let scratch = ScratchDir::new("config_bad_twice");
        let path = scratch.join("config.toml");
        for text in ["first = [", "second = [", "first = ["] {
            fs::write(&path, text).expect("write the config");
            save_config_to(&AppConfig::default(), &path);
            assert_eq!(load_config_from(&path), AppConfig::default());
        }

        assert_eq!(kept_aside(&path), ["config.toml.bad", "config.toml.bad.1"]);
        for (name, text) in [
            ("config.toml.bad", "first = ["),
            ("config.toml.bad.1", "second = ["),
        ] {
            assert_eq!(
                fs::read_to_string(scratch.join(name)).expect("a copy"),
                text
            );
        }
    }

    /// What the process holds are the defaults, so the file it could not read
    /// is not its to replace, even once it can be read.
    #[test]
    #[cfg(windows)]
    fn a_locked_config_is_not_overwritten_and_is_kept_once_it_can_be_read() {
        use std::os::windows::fs::OpenOptionsExt as _;

        let scratch = ScratchDir::new("config_locked");
        let path = scratch.join("config.toml");
        let settings = AppConfig {
            longitude: 42.0,
            ..AppConfig::default()
        };
        save_config_to(&settings, &path);
        let original = fs::read_to_string(&path).expect("the config");

        // Shared for deletion alone, so a rename over it would succeed.
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(4)
            .open(&path)
            .expect("lock the config");
        let loaded = load_config_from(&path);
        assert_eq!(loaded, AppConfig::default());
        save_config_to(&loaded, &path);
        drop(lock);
        assert_eq!(fs::read_to_string(&path).expect("the config"), original);
        assert_eq!(kept_aside(&path), [] as [String; 0]);

        save_config_to(&loaded, &path);
        assert_eq!(
            fs::read_to_string(scratch.join("config.toml.bad")).expect("a copy"),
            original
        );
        assert_eq!(load_config_from(&path), loaded);
    }

    #[test]
    fn a_config_that_cannot_be_read_is_not_overwritten() {
        let scratch = ScratchDir::new("config_unreadable");
        let path = scratch.join("config.toml");
        fs::create_dir(&path).expect("stand a directory in the way");
        save_config_to(&AppConfig::default(), &path);
        assert!(path.is_dir());
        assert_eq!(
            fs::read_dir(scratch.path()).expect("the scratch").count(),
            1,
            "a save that is skipped writes nothing"
        );
    }

    #[test]
    fn a_missing_file_is_not_created_by_loading() {
        let scratch = ScratchDir::new("config_upgrade_missing");
        let path = scratch.join("config.toml");
        assert_eq!(load_and_upgrade(&path), AppConfig::default());
        assert!(!path.exists());
    }

    #[test]
    fn the_backup_carries_the_version_before_the_extension() {
        for (path, backup) in [
            (
                "C:/data/SunlitEarth/config.toml",
                "C:/data/SunlitEarth/config.v0.toml",
            ),
            ("/tmp/sunlit/custom.toml", "/tmp/sunlit/custom.v0.toml"),
            ("/tmp/sunlit/settings", "/tmp/sunlit/settings.v0"),
        ] {
            assert_eq!(backup_path(Path::new(path), 0), PathBuf::from(backup));
        }
        assert_eq!(
            backup_path(Path::new("config.toml"), 3),
            PathBuf::from("config.v3.toml")
        );
    }

    // --- quality tiers ---

    #[test]
    fn tier_caps_are_ordered() {
        let tiers = [QualityTier::Low, QualityTier::Medium, QualityTier::High];
        for pair in tiers.windows(2) {
            assert!(
                pair[0].max_sample_count() < pair[1].max_sample_count(),
                "sample cap should grow with the tier"
            );
            assert!(
                pair[0].max_preview_width() < pair[1].max_preview_width(),
                "preview cap should grow with the tier"
            );
        }
    }

    #[test]
    fn low_tier_disables_msaa() {
        assert_eq!(QualityTier::Low.max_sample_count(), 1);
    }

    #[test]
    fn the_default_config_takes_the_tier_this_build_asks_for() {
        assert_eq!(
            AppConfig::default().quality_tier,
            QualityTier::default_for_build()
        );
    }

    #[test]
    fn quality_tier_serializes_lowercase() {
        let config = AppConfig {
            quality_tier: QualityTier::Medium,
            ..AppConfig::default()
        };
        let toml_str = toml::to_string_pretty(&config).unwrap();
        assert!(
            toml_str.contains("quality_tier = \"medium\""),
            "unexpected serialization:
{toml_str}"
        );
    }

    #[test]
    fn quality_tier_round_trips_for_every_variant() {
        for tier in [QualityTier::Low, QualityTier::Medium, QualityTier::High] {
            let config = AppConfig {
                quality_tier: tier,
                ..AppConfig::default()
            };
            let parsed: AppConfig =
                toml::from_str(&toml::to_string_pretty(&config).unwrap()).unwrap();
            assert_eq!(parsed.quality_tier, tier);
        }
    }

    // --- texture resolution ---

    #[test]
    fn default_texture_resolution_is_one_of_the_offered_widths() {
        assert!(TEXTURE_RESOLUTIONS.contains(&DEFAULT_TEXTURE_RESOLUTION));
        assert_eq!(
            AppConfig::default().texture_resolution,
            DEFAULT_TEXTURE_RESOLUTION
        );
    }

    #[test]
    fn offered_widths_are_exact_halvings_of_the_widest() {
        for pair in TEXTURE_RESOLUTIONS.windows(2) {
            assert_eq!(
                pair[0],
                pair[1] * 2,
                "each width must be twice the next, so halving reaches it"
            );
        }
    }

    #[test]
    fn every_offered_width_is_accepted() {
        for width in TEXTURE_RESOLUTIONS {
            assert_eq!(resolve_texture_resolution(width), width);
        }
    }

    #[test]
    fn a_width_nothing_offers_falls_back_to_the_default() {
        for width in [0, 1, 1024, 3000, 4095, 16384, u32::MAX] {
            assert_eq!(
                resolve_texture_resolution(width),
                DEFAULT_TEXTURE_RESOLUTION
            );
        }
    }

    #[test]
    fn loading_a_config_with_an_impossible_resolution_repairs_it() {
        let scratch = ScratchDir::new("config_bad_resolution");
        let path = scratch.join("config.toml");

        fs::write(&path, "[sunlit.earth]\ntexture_resolution = 12345\n").unwrap();
        assert_eq!(
            load_config_from(&path).texture_resolution,
            DEFAULT_TEXTURE_RESOLUTION
        );
    }

    #[test]
    fn resolution_index_and_width_are_inverses() {
        for (index, width) in TEXTURE_RESOLUTIONS.iter().enumerate() {
            let index = i32::try_from(index).unwrap();
            assert_eq!(find_texture_resolution_index(*width), index);
            assert_eq!(texture_resolution_at(index), *width);
        }
    }

    #[test]
    fn an_index_outside_the_model_yields_the_default_width() {
        for index in [-5, -1, 3, 99] {
            assert_eq!(texture_resolution_at(index), DEFAULT_TEXTURE_RESOLUTION);
        }
    }

    #[test]
    fn a_width_nothing_offers_indexes_the_default() {
        let expected = find_texture_resolution_index(DEFAULT_TEXTURE_RESOLUTION);
        assert_eq!(find_texture_resolution_index(1234), expected);
    }

    // --- find_sample_count_index ---

    #[test]
    fn a_sample_count_indexes_itself_or_the_strongest_at_or_below_it() {
        for (offered, requested, expected) in [
            (&[1, 2, 4, 8][..], 4, 2),
            (&[1, 2, 4, 8][..], 8, 3),
            (&[1, 2, 4][..], 8, 2),
            (&[1][..], 8, 0),
            (&[1, 4, 8][..], 2, 0),
            (&[4, 8][..], 2, 0),
        ] {
            assert_eq!(
                find_sample_count_index(offered, requested),
                expected,
                "{requested}x among {offered:?}"
            );
        }
    }
}
