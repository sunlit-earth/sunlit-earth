use approx::assert_relative_eq;

use super::*;
use crate::scene::camera::DEFAULT_CAMERA_FOV;
use crate::test_support::ScratchDir;

// --- config_path resolution ---

#[test]
fn the_config_file_saved_and_loaded_is_the_one_user_state_names() {
    let dir = ScratchDir::new("config_user_state");
    let _guard = sunlit_platform::user_state::scratch_for_this_thread(dir.path());
    let path = config_path().expect("a scratch folder resolves");
    assert_eq!(
        Some(path.clone()),
        sunlit_platform::user_state::config_file()
    );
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
    let _user_state = sunlit_platform::user_state::scratch_for_this_thread(scratch.path());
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
        let parsed: AppConfig = toml::from_str(&toml::to_string_pretty(&config).unwrap()).unwrap();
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
