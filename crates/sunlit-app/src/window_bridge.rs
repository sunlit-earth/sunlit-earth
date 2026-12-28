//! Between the window's properties and the settings: the scene parameters and
//! the config are written to the window and read back here.

use slint::ComponentHandle;

use sunlit_core::color::Rgb8;
use sunlit_core::config::{self, AppConfig};
use sunlit_core::params::{SceneParams, gamma_slider_to_value, gamma_value_to_slider};
use sunlit_core::scene::camera::CameraParams;

use crate::convert::{slider_index, slider_u32};
use crate::datetime_fields::{
    datetime_settings, refresh_datetime_sliders, scene_time_of, update_datetime_labels,
    update_solar_time_label,
};
use crate::displays;
use crate::engine_client::EngineLink;
use crate::geometry::current_geometry;
use crate::{
    AtmosphereSettings, CameraOrientationSettings, CameraPositionSettings, CelestialSettings,
    CloudCoverSettings, CloudSettings, ColorCorrectionSettings, ColorText, EclipseSettings,
    FramingSettings, HazeSettings, LightingSettings, MainWindow, MoonSettings, NightglowSettings,
    ParsedColor, RayleighSettings, SceneSettings, SkySettings, StarSettings, SunSettings,
    SunriseBandSettings, TextureColorSettings,
};

/// A color as the window holds it.
pub fn slint_color(color: Rgb8) -> slint::Color {
    slint::Color::from_rgb_u8(color.r, color.g, color.b)
}

/// A color the window holds, without its alpha, which no color row sets.
pub fn rgb8(color: slint::Color) -> Rgb8 {
    Rgb8::new(color.red(), color.green(), color.blue())
}

/// Give the window's `ColorText` its two functions, `Rgb8`'s own, so the
/// panel writes and reads a color's hex text as the config file does. Until
/// this runs, a color row shows no text and accepts none.
pub fn register_color_text(window: &MainWindow) {
    let text = window.global::<ColorText>();
    text.on_format(|color| rgb8(color).to_hex().into());
    text.on_parse(|text| {
        Rgb8::parse_hex(&text).map_or_else(ParsedColor::default, |color| ParsedColor {
            valid: true,
            color: slint_color(color),
        })
    });
}

/// Apply a loaded config to all window properties except window geometry.
///
/// Called at startup, on reset, and on load-defaults. Window geometry is
/// applied only at startup so that reset/load-defaults don't move or resize
/// the window. The `texture_index` and `aa_index` are set through
/// `set_combobox_indices` instead, so they are not set here.
///
/// Every path that fills the window comes through here, so this is also where
/// the window learns what its resets go back to: `defaults` is written from
/// `AppConfig::default()`, whichever config the values come from, and no other
/// place in the app or in `main.slint` states a default.
pub fn apply_config_to_window(window: &MainWindow, config: &AppConfig) {
    window.set_defaults(scene_settings(&SceneParams::default()));
    window.set_time_zone_utc(config.time_zone == config::TimeZoneChoice::Utc);
    apply_params_to_window(window, &SceneParams::from_config(config));
    update_solar_time_label(window);

    window.set_auto_refresh_enabled(config.auto_refresh_enabled);
    window.set_overlays_hidden(config.overlays_hidden);
    window.set_time_bar_pinned(config.time_bar_pinned);
    #[expect(
        clippy::cast_precision_loss,
        reason = "an interval in minutes is far inside the f32 mantissa"
    )]
    window.set_auto_refresh_interval(config.auto_refresh_interval_minutes as f32);

    update_datetime_labels(window);
}

/// The scene as the window holds it: one struct per group of the Advanced
/// section, nested the way its subsections are.
///
/// This is the one way a `SceneSettings` is built. Slint derives `Default` for
/// the structs it generates, so `SceneSettings::default()` is all zeros rather
/// than the app's defaults, which are `scene_settings(&SceneParams::default())`.
/// Each struct is written out whole, so a field added on the Slint side does
/// not compile until it is filled here.
#[expect(clippy::too_many_lines, reason = "the length is one setting per line")]
pub fn scene_settings(params: &SceneParams) -> SceneSettings {
    let cam = &params.camera;
    SceneSettings {
        camera_position: CameraPositionSettings {
            longitude: cam.longitude,
            latitude: cam.latitude,
            zoom: cam.zoom,
            sun_fixed: params.sun_fixed,
            solar_time: params.solar_time,
            eclipse_follow: params.eclipse_follow,
        },
        camera_orientation: CameraOrientationSettings {
            tilt: cam.tilt_deg,
            yaw: cam.yaw_deg,
            pitch: cam.pitch_deg,
        },
        framing: FramingSettings {
            fov: cam.fov_deg,
            offset_x: cam.offset_x,
            offset_y: cam.offset_y,
        },
        datetime: datetime_settings(params.time, |_| time::UtcOffset::UTC),
        clouds: CloudSettings {
            enabled: params.clouds_enabled,
            opacity: params.cloud_opacity,
            opacity_night: params.cloud_opacity_night,
            night_brightness: params.cloud_night,
            haze: HazeSettings {
                equator: params.cloud_haze_equator,
                pole: params.cloud_haze_pole,
                latitude: params.cloud_haze_latitude,
                band: params.cloud_haze_band,
            },
            land: CloudCoverSettings {
                floor: params.cloud_floor_land,
                gamma: params.cloud_gamma_land,
            },
            ocean: CloudCoverSettings {
                floor: params.cloud_floor_ocean,
                gamma: params.cloud_gamma_ocean,
            },
        },
        celestial: CelestialSettings {
            sky: SkySettings {
                fov: params.sky_fov,
                milky_way: params.milky_way_intensity,
            },
            sun: SunSettings {
                glow: params.sun_glow,
                rays: params.sun_rays,
                size: params.sun_size,
                halo_radius: params.sun_halo_radius,
                flare: params.sun_flare,
                horizon_boost: params.sun_horizon_boost,
                horizon_reach: params.sun_horizon_reach,
                horizon_depth: params.sun_horizon_depth,
                reddening: params.sun_reddening,
                refraction: params.sun_refraction,
            },
            moon: MoonSettings {
                brightness: params.moon_brightness,
                size: params.moon_size,
                earthshine: params.moon_earthshine,
            },
            eclipse: EclipseSettings {
                shadow: params.moon_shadow,
                umbra: params.moon_shadow_umbra,
                reach: params.moon_shadow_reach,
                falloff: params.moon_shadow_falloff,
            },
            stars: StarSettings {
                intensity: params.star_intensity,
                size: params.star_size,
                glow_strength: params.star_glow_strength,
                glow_radius: params.star_glow_radius,
                contrast: params.star_contrast,
                mag_limit: params.star_mag_limit,
            },
        },
        atmosphere: AtmosphereSettings {
            enabled: params.atmo_enabled,
            rayleigh: RayleighSettings {
                intensity: params.rayleigh_intensity,
                sharpness: params.rayleigh_sharpness,
                haze: params.rayleigh_haze,
            },
            sunrise: SunriseBandSettings {
                glow: params.atmo_sunrise_glow,
                width: params.atmo_sunrise_width,
            },
            nightglow: NightglowSettings {
                intensity: params.nightglow_intensity,
                balance: params.nightglow_balance,
                falloff: params.nightglow_falloff,
            },
        },
        lighting: LightingSettings {
            terminator_width: params.terminator_width,
            diffuse_shading: params.diffuse_shading,
            diffuse_floor: params.diffuse_floor,
            diffuse_ramp: params.diffuse_ramp,
            spec_shininess: params.spec_shininess,
            spec_intensity: params.spec_intensity,
            fresnel_mix: params.fresnel_mix,
            fresnel_exp: params.fresnel_exp,
        },
        color_correction: ColorCorrectionSettings {
            day: TextureColorSettings {
                ocean: slint_color(params.day_ocean_color),
                gamma: gamma_value_to_slider(params.day_gamma),
                saturation: params.day_saturation,
            },
            night: TextureColorSettings {
                ocean: slint_color(params.night_ocean_color),
                gamma: gamma_value_to_slider(params.night_gamma),
                saturation: params.night_saturation,
            },
        },
    }
}

/// Write scene parameters into the window's properties.
///
/// The texture and AA combo boxes are deliberately left alone: their indices
/// are applied through `set_combobox_indices`, whose second write lands after
/// Slint has processed the model changes. The destructuring names every group,
/// so a group added to `SceneSettings` does not compile until it is written.
pub fn apply_params_to_window(window: &MainWindow, params: &SceneParams) {
    let SceneSettings {
        camera_position,
        camera_orientation,
        framing,
        datetime: date_time,
        clouds,
        celestial,
        atmosphere,
        lighting,
        color_correction,
    } = scene_settings(params);
    window.set_camera_position(camera_position);
    window.set_camera_orientation(camera_orientation);
    window.set_framing(framing);
    window.set_datetime(date_time);
    refresh_datetime_sliders(window);
    window.set_clouds(clouds);
    window.set_celestial(celestial);
    window.set_atmosphere(atmosphere);
    window.set_lighting(lighting);
    window.set_color_correction(color_correction);
}

/// Every group the window holds, read in one literal so that a group added
/// to `SceneSettings` does not compile until it is read.
fn settings_from_window(window: &MainWindow) -> SceneSettings {
    SceneSettings {
        camera_position: window.get_camera_position(),
        camera_orientation: window.get_camera_orientation(),
        framing: window.get_framing(),
        datetime: window.get_datetime(),
        clouds: window.get_clouds(),
        celestial: window.get_celestial(),
        atmosphere: window.get_atmosphere(),
        lighting: window.get_lighting(),
        color_correction: window.get_color_correction(),
    }
}

/// Read the window's properties into the single scene parameter struct.
///
/// This is one of the two translation points for `SceneParams` (the other is
/// the uniform encoder in the renderer). `aa_counts` maps the AA combo box
/// index to an MSAA sample count.
pub fn read_params_from_window(window: &MainWindow, aa_counts: &[u32]) -> SceneParams {
    let aa_index = slider_index(window.get_aa_index().max(0));
    let SceneSettings {
        camera_position: position,
        camera_orientation: orientation,
        framing,
        datetime: date_time,
        clouds,
        celestial,
        atmosphere,
        lighting,
        color_correction: color,
    } = settings_from_window(window);
    SceneParams {
        camera: CameraParams {
            longitude: position.longitude,
            latitude: position.latitude,
            zoom: position.zoom,
            offset_x: framing.offset_x,
            offset_y: framing.offset_y,
            tilt_deg: orientation.tilt,
            yaw_deg: orientation.yaw,
            pitch_deg: orientation.pitch,
            fov_deg: framing.fov,
        },
        sun_fixed: position.sun_fixed,
        solar_time: position.solar_time,
        eclipse_follow: position.eclipse_follow,
        texture_index: window.get_texture_index(),
        sample_count: aa_counts.get(aa_index).copied().unwrap_or(1),
        terminator_width: lighting.terminator_width,
        diffuse_shading: lighting.diffuse_shading,
        diffuse_floor: lighting.diffuse_floor,
        diffuse_ramp: lighting.diffuse_ramp,
        spec_shininess: lighting.spec_shininess,
        spec_intensity: lighting.spec_intensity,
        fresnel_mix: lighting.fresnel_mix,
        fresnel_exp: lighting.fresnel_exp,
        clouds_enabled: clouds.enabled,
        cloud_opacity: clouds.opacity,
        cloud_opacity_night: clouds.opacity_night,
        cloud_haze_equator: clouds.haze.equator,
        cloud_haze_pole: clouds.haze.pole,
        cloud_haze_latitude: clouds.haze.latitude,
        cloud_haze_band: clouds.haze.band,
        cloud_floor_land: clouds.land.floor,
        cloud_gamma_land: clouds.land.gamma,
        cloud_floor_ocean: clouds.ocean.floor,
        cloud_gamma_ocean: clouds.ocean.gamma,
        cloud_night: clouds.night_brightness,
        atmo_enabled: atmosphere.enabled,
        rayleigh_intensity: atmosphere.rayleigh.intensity,
        rayleigh_sharpness: atmosphere.rayleigh.sharpness,
        rayleigh_haze: atmosphere.rayleigh.haze,
        nightglow_intensity: atmosphere.nightglow.intensity,
        nightglow_falloff: atmosphere.nightglow.falloff,
        nightglow_balance: atmosphere.nightglow.balance,
        atmo_sunrise_glow: atmosphere.sunrise.glow,
        atmo_sunrise_width: atmosphere.sunrise.width,
        sky_fov: celestial.sky.fov,
        star_intensity: celestial.stars.intensity,
        star_size: celestial.stars.size,
        star_glow_strength: celestial.stars.glow_strength,
        star_glow_radius: celestial.stars.glow_radius,
        star_contrast: celestial.stars.contrast,
        star_mag_limit: celestial.stars.mag_limit,
        sun_glow: celestial.sun.glow,
        sun_rays: celestial.sun.rays,
        sun_flare: celestial.sun.flare,
        sun_size: celestial.sun.size,
        sun_halo_radius: celestial.sun.halo_radius,
        sun_horizon_boost: celestial.sun.horizon_boost,
        sun_horizon_reach: celestial.sun.horizon_reach,
        sun_horizon_depth: celestial.sun.horizon_depth,
        sun_reddening: celestial.sun.reddening,
        sun_refraction: celestial.sun.refraction,
        moon_brightness: celestial.moon.brightness,
        moon_size: celestial.moon.size,
        moon_earthshine: celestial.moon.earthshine,
        moon_shadow: celestial.eclipse.shadow,
        moon_shadow_umbra: celestial.eclipse.umbra,
        moon_shadow_reach: celestial.eclipse.reach,
        moon_shadow_falloff: celestial.eclipse.falloff,
        milky_way_intensity: celestial.sky.milky_way,
        day_ocean_color: rgb8(color.day.ocean),
        night_ocean_color: rgb8(color.night.ocean),
        day_gamma: gamma_slider_to_value(color.day.gamma),
        day_saturation: color.day.saturation,
        night_gamma: gamma_slider_to_value(color.night.gamma),
        night_saturation: color.night.saturation,
        time: scene_time_of(&date_time),
    }
}

/// Read all persisted settings from the window's current UI state.
///
/// This is a read-modify-write against what is on disk, not a fresh
/// `AppConfig::default()`. Not every persisted setting has a widget: the
/// quality tier does not, and starting from the defaults meant that clicking
/// "Set as Wallpaper" in a debug build wrote `quality_tier = "low"` over a
/// release install's `"high"`, permanently. Anything the UI does not manage
/// has to survive a save untouched, and the only way to guarantee that as
/// fields are added is to start from the stored config rather than enumerate
/// what to preserve.
///
/// Reading from disk also means a `--quality` override is not persisted, which
/// is the intended behavior for a per-run flag. `--texture-resolution` does
/// have a widget, so keeping it out of the file takes the flag `link` carries.
pub fn read_config_from_window(window: &MainWindow, link: &EngineLink) -> AppConfig {
    read_config_from_window_onto(
        window,
        link.aa_counts(),
        &config::load_config(),
        link.resolution_is_one_run_only(),
    )
}

/// The testable half of [`read_config_from_window`]: overwrite the UI-managed
/// fields of `stored` and leave everything else alone.
///
/// `keep_stored_resolution` is the one exception to reading the window: with it
/// set, the width in the window is a one-run override and the stored one wins.
/// The geometry is read only when [`current_geometry`] has one, so
/// a save while the window is hidden, minimized or in full screen keeps the
/// stored one.
pub fn read_config_from_window_onto(
    window: &MainWindow,
    aa_counts: &[u32],
    stored: &AppConfig,
    keep_stored_resolution: bool,
) -> AppConfig {
    let texture_resolution = if keep_stored_resolution {
        stored.texture_resolution
    } else {
        config::texture_resolution_at(window.get_texture_resolution_index())
    };

    let mut config = AppConfig {
        auto_refresh_enabled: window.get_auto_refresh_enabled(),
        auto_refresh_interval_minutes: slider_u32(window.get_auto_refresh_interval()),
        overlays_hidden: window.get_overlays_hidden(),
        time_bar_pinned: window.get_time_bar_pinned(),
        time_zone: if window.get_time_zone_utc() {
            config::TimeZoneChoice::Utc
        } else {
            config::TimeZoneChoice::Local
        },
        texture_resolution,
        display_mode: displays::mode_from_window(window),
        anchor_monitor: displays::anchor_to_store(window, &stored.anchor_monitor),
        ..stored.clone()
    };
    if let Some((x, y, width, height)) = current_geometry(window) {
        config.window_x = Some(x);
        config.window_y = Some(y);
        config.window_width = Some(width);
        config.window_height = Some(height);
    }
    read_params_from_window(window, aa_counts).write_to_config(&mut config);
    config
}
