//! The window and `SceneParams`, both ways.

use sunlit_core::params::SceneParams;
use sunlit_earth::{
    AtmosphereSettings, CelestialSettings, EclipseSettings, FramingSettings, MoonSettings,
    SkySettings, StarSettings, SunSettings, SunriseBandSettings, ui_callbacks,
};

use crate::AA_COUNTS;
use crate::support::window::create_window;

#[test]
fn test_window_creates_successfully() {
    let _window = create_window();
}

/// The Earth lens travels with the rest of the camera, so a round trip is the
/// whole of its bridge: nothing derives it and nothing else writes it.
#[test]
fn test_camera_fov_roundtrips_through_scene_params() {
    let window = create_window();
    window.set_framing(FramingSettings {
        fov: 96.0,
        ..window.get_framing()
    });
    let params = ui_callbacks::read_params_from_window(&window, &AA_COUNTS);
    approx::assert_relative_eq!(params.camera.fov_deg, 96.0);

    let restored = SceneParams {
        camera: sunlit_core::scene::camera::CameraParams {
            fov_deg: 42.0,
            ..params.camera
        },
        ..params
    };
    ui_callbacks::apply_params_to_window(&window, &restored);
    approx::assert_relative_eq!(window.get_framing().fov, 42.0);
}

#[test]
fn test_celestial_properties_roundtrip_through_scene_params() {
    let window = create_window();
    window.set_celestial(CelestialSettings {
        sky: SkySettings {
            fov: 165.0,
            milky_way: 1.15,
        },
        sun: SunSettings {
            glow: 2.4,
            rays: 1.3,
            size: 4.5,
            halo_radius: 5.25,
            flare: 0.7,
            horizon_boost: 6.5,
            horizon_reach: 8.5,
            horizon_depth: 3.25,
            reddening: 1.6,
            refraction: 0.35,
        },
        moon: MoonSettings {
            brightness: 1.7,
            size: 5.5,
            earthshine: 0.21,
        },
        eclipse: EclipseSettings {
            shadow: 0.62,
            umbra: 0.12,
            reach: 0.45,
            falloff: 1.75,
        },
        stars: StarSettings {
            intensity: 0.73,
            size: 1.6,
            glow_strength: 2.4,
            glow_radius: 26.0,
            contrast: -0.67,
            mag_limit: 5.4,
        },
    });
    window.set_atmosphere(AtmosphereSettings {
        sunrise: SunriseBandSettings {
            glow: 2.4,
            width: 72.0,
        },
        ..window.get_atmosphere()
    });
    let params = ui_callbacks::read_params_from_window(&window, &AA_COUNTS);
    approx::assert_relative_eq!(params.sky_fov, 165.0);
    approx::assert_relative_eq!(params.star_intensity, 0.73);
    approx::assert_relative_eq!(params.star_size, 1.6);
    approx::assert_relative_eq!(params.star_glow_strength, 2.4);
    approx::assert_relative_eq!(params.star_glow_radius, 26.0);
    approx::assert_relative_eq!(params.star_contrast, -0.67);
    approx::assert_relative_eq!(params.star_mag_limit, 5.4);
    approx::assert_relative_eq!(params.sun_glow, 2.4);
    approx::assert_relative_eq!(params.sun_rays, 1.3);
    approx::assert_relative_eq!(params.sun_flare, 0.7);
    approx::assert_relative_eq!(params.sun_size, 4.5);
    approx::assert_relative_eq!(params.sun_halo_radius, 5.25);
    approx::assert_relative_eq!(params.sun_horizon_boost, 6.5);
    approx::assert_relative_eq!(params.sun_horizon_reach, 8.5);
    approx::assert_relative_eq!(params.sun_horizon_depth, 3.25);
    approx::assert_relative_eq!(params.sun_reddening, 1.6);
    approx::assert_relative_eq!(params.sun_refraction, 0.35);
    approx::assert_relative_eq!(params.atmo_sunrise_glow, 2.4);
    approx::assert_relative_eq!(params.atmo_sunrise_width, 72.0);
    approx::assert_relative_eq!(params.moon_brightness, 1.7);
    approx::assert_relative_eq!(params.moon_size, 5.5);
    approx::assert_relative_eq!(params.moon_earthshine, 0.21);
    approx::assert_relative_eq!(params.moon_shadow, 0.62);
    approx::assert_relative_eq!(params.moon_shadow_umbra, 0.12);
    approx::assert_relative_eq!(params.moon_shadow_reach, 0.45);
    approx::assert_relative_eq!(params.moon_shadow_falloff, 1.75);
    approx::assert_relative_eq!(params.milky_way_intensity, 1.15);
}

#[test]
fn test_celestial_properties_apply_from_scene_params() {
    let window = create_window();
    let params = SceneParams {
        sky_fov: 75.0,
        star_intensity: 3.2,
        star_size: 2.1,
        star_glow_strength: 2.8,
        star_glow_radius: 29.0,
        star_contrast: -0.76,
        star_mag_limit: 5.9,
        sun_glow: 0.4,
        sun_rays: 1.8,
        sun_flare: 0.9,
        sun_size: 2.25,
        sun_halo_radius: 7.5,
        sun_horizon_boost: 4.5,
        sun_horizon_reach: 1.25,
        sun_horizon_depth: 0.75,
        sun_reddening: 0.4,
        sun_refraction: 1.85,
        atmo_sunrise_glow: 0.6,
        atmo_sunrise_width: 18.0,
        moon_brightness: 0.8,
        moon_size: 3.5,
        moon_earthshine: 0.17,
        moon_shadow: 0.44,
        moon_shadow_umbra: 0.08,
        moon_shadow_reach: 0.3,
        moon_shadow_falloff: 2.25,
        milky_way_intensity: 0.35,
        ..SceneParams::default()
    };
    ui_callbacks::apply_params_to_window(&window, &params);
    let CelestialSettings {
        sky,
        sun,
        moon,
        eclipse,
        stars,
    } = window.get_celestial();
    let sunrise = window.get_atmosphere().sunrise;
    approx::assert_relative_eq!(sky.fov, 75.0);
    approx::assert_relative_eq!(stars.intensity, 3.2);
    approx::assert_relative_eq!(stars.size, 2.1);
    approx::assert_relative_eq!(stars.glow_strength, 2.8);
    approx::assert_relative_eq!(stars.glow_radius, 29.0);
    approx::assert_relative_eq!(stars.contrast, -0.76);
    approx::assert_relative_eq!(stars.mag_limit, 5.9);
    approx::assert_relative_eq!(sun.glow, 0.4);
    approx::assert_relative_eq!(sun.rays, 1.8);
    approx::assert_relative_eq!(sun.flare, 0.9);
    approx::assert_relative_eq!(sun.size, 2.25);
    approx::assert_relative_eq!(sun.halo_radius, 7.5);
    approx::assert_relative_eq!(sun.horizon_boost, 4.5);
    approx::assert_relative_eq!(sun.horizon_reach, 1.25);
    approx::assert_relative_eq!(sun.horizon_depth, 0.75);
    approx::assert_relative_eq!(sun.reddening, 0.4);
    approx::assert_relative_eq!(sun.refraction, 1.85);
    approx::assert_relative_eq!(sunrise.glow, 0.6);
    approx::assert_relative_eq!(sunrise.width, 18.0);
    approx::assert_relative_eq!(moon.brightness, 0.8);
    approx::assert_relative_eq!(moon.size, 3.5);
    approx::assert_relative_eq!(moon.earthshine, 0.17);
    approx::assert_relative_eq!(eclipse.shadow, 0.44);
    approx::assert_relative_eq!(eclipse.umbra, 0.08);
    approx::assert_relative_eq!(eclipse.reach, 0.3);
    approx::assert_relative_eq!(eclipse.falloff, 2.25);
    approx::assert_relative_eq!(sky.milky_way, 0.35);
}
