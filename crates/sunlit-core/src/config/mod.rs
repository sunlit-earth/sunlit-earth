use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::color::Rgb8;
use sunlit_platform::display::layout::DisplayMode;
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

/// The config file, as [`sunlit_platform::user_state::config_file`] resolves it.
pub(crate) fn config_path() -> Option<PathBuf> {
    sunlit_platform::user_state::config_file()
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
    let unfinished = sunlit_platform::files::unfinished(path, "~");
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
    sunlit_platform::files::write_toml(&file, path, "config");
    not_loaded().remove(path);
}

/// Find the index in `aa_counts` of the count the renderer draws with when
/// `desired` is asked for: `desired` itself, or the highest count below it, or
/// the lowest on offer when every count is above it.
///
/// Through the engine's own `resolve_sample_count`, so the combo box shows
/// the count the engine draws with.
///
/// Returns the index as `i32` for direct use with Slint's `set_aa_index()`.
pub fn find_sample_count_index(aa_counts: &[u32], desired: u32) -> i32 {
    let resolved = crate::sample_count::resolve_sample_count(desired, aa_counts, u32::MAX);
    slint_index(aa_counts.iter().position(|&c| c == resolved).unwrap_or(0))
}

#[cfg(test)]
mod tests;
