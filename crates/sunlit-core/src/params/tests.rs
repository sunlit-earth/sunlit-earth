use approx::assert_relative_eq;

use super::*;

/// Params with distinctive values so quantization is observable.
fn params() -> SceneParams {
    SceneParams {
        camera: CameraParams {
            longitude: 10.0,
            latitude: 20.0,
            zoom: 0.35,
            ..CameraParams::default()
        },
        terminator_width: 0.15,
        diffuse_floor: 0.1,
        diffuse_ramp: 0.6,
        spec_shininess: 150.0,
        spec_intensity: 0.4,
        fresnel_mix: 0.5,
        cloud_opacity: 0.75,
        cloud_floor_land: 0.196,
        cloud_gamma_land: 0.3,
        day_gamma: 1.5,
        day_saturation: 0.5,
        rayleigh_intensity: 0.5,
        rayleigh_sharpness: 50.0,
        nightglow_intensity: 0.25,
        nightglow_falloff: 15.0,
        nightglow_balance: 0.37,
        ..SceneParams::default()
    }
}

// --- config bridge ---

#[test]
fn default_params_match_default_config() {
    let config = AppConfig::default();
    let params = SceneParams::from_config(&config);
    assert_eq!(params, SceneParams::default());
    assert_relative_eq!(params.camera.longitude, config.longitude);
    assert_eq!(params.sample_count, config.sample_count);
}

#[test]
fn config_round_trip_preserves_scene_values() {
    let mut config = AppConfig::default();
    let original = params();
    original.write_to_config(&mut config);
    assert_eq!(SceneParams::from_config(&config), original);
}

#[test]
fn write_to_config_leaves_non_scene_fields_alone() {
    let mut config = AppConfig {
        auto_refresh_enabled: true,
        auto_refresh_interval_minutes: 42,
        window_x: Some(7),
        window_width: Some(1234),
        ..AppConfig::default()
    };
    params().write_to_config(&mut config);
    assert!(config.auto_refresh_enabled);
    assert_eq!(config.auto_refresh_interval_minutes, 42);
    assert_eq!(config.window_x, Some(7));
    assert_eq!(config.window_width, Some(1234));
}

// --- quantization ---

/// The display plan is a setting, not a shader parameter.
#[test]
fn the_display_plan_is_not_a_shader_parameter() {
    let mut config = crate::config::AppConfig::default();
    let before = SceneParams::from_config(&config);
    config.display_mode = sunlit_platform::display::layout::DisplayMode::AcrossScreens;
    config.anchor_monitor = "DP-2".to_owned();
    let after = SceneParams::from_config(&config);
    assert_eq!(before.digest(), after.digest());
    assert_eq!(before, after, "the plan reached SceneParams");
}

#[test]
fn digest_quantizes_to_thousandths() {
    let d = params().digest();
    assert_eq!(d.terminator_width, 150);
    assert_eq!(d.diffuse_floor, 100);
    assert_eq!(d.diffuse_ramp, 600);
    assert_eq!(d.fresnel_mix, 500);
    assert_eq!(d.cloud_opacity, 750);
    assert_eq!(d.cloud_floor_land, 196);
    assert_eq!(d.cloud_gamma_land, 300);
    assert_eq!(d.day_gamma, 1500);
    assert_eq!(d.day_saturation, 500);
    assert_eq!(d.rayleigh_intensity, 500);
    assert_eq!(d.rayleigh_sharpness, 50_000);
    assert_eq!(d.nightglow_intensity, 250);
    assert_eq!(d.nightglow_falloff, 15_000);
    assert_eq!(d.nightglow_balance, 370);
}

#[test]
fn sub_threshold_change_compares_equal() {
    let a = SceneParams {
        terminator_width: 0.150_1,
        ..params()
    };
    let b = SceneParams {
        terminator_width: 0.150_4,
        ..params()
    };
    assert_eq!(a.digest(), b.digest());
}

#[test]
fn at_threshold_change_compares_different() {
    let a = SceneParams {
        terminator_width: 0.150,
        ..params()
    };
    let b = SceneParams {
        terminator_width: 0.151,
        ..params()
    };
    assert_ne!(a.digest(), b.digest());
}

/// The switch gates the draw whichever hemisphere's opacity is up, and with
/// it on either one alone draws the layer.
#[test]
fn the_cloud_switch_gates_the_draw_whatever_the_opacities() {
    for (day, night) in [(0.5, 0.0), (0.0, 0.5), (0.5, 0.5)] {
        let on = SceneParams {
            clouds_enabled: true,
            cloud_opacity: day,
            cloud_opacity_night: night,
            ..params()
        };
        assert!(on.draws_clouds(), "day {day}, night {night}");
        let off = SceneParams {
            clouds_enabled: false,
            ..on
        };
        assert!(!off.draws_clouds(), "day {day}, night {night}");
    }
    let neither = SceneParams {
        clouds_enabled: true,
        cloud_opacity: 0.0,
        cloud_opacity_night: 0.0,
        ..params()
    };
    assert!(!neither.draws_clouds());
}

#[test]
fn direction_quantization_uses_milliradians() {
    let q = quantize_direction(glam::Vec3::new(0.1234, -0.5678, 0.9012));
    assert_eq!(q, [123, -567, 901]);
}

/// Every field that reaches the shader must make the digest differ.
///
/// The rows come from the `scene_digest!` list, so a parameter declared
/// there is exercised here without a second edit, and a parameter added to
/// `SceneParams` and to no group there does not compile.
#[test]
fn every_shader_parameter_triggers_dirty() {
    let base = params();
    assert!(
        base.atmo_enabled,
        "the gated rows only move the digest with the atmosphere switched on"
    );
    for (name, mutated) in digest_mutations(base) {
        assert_ne!(
            base.digest(),
            mutated.digest(),
            "{name} must trigger a redraw"
        );
    }
}

#[test]
fn disabling_the_atmosphere_zeroes_both_shells() {
    let off = SceneParams {
        atmo_enabled: false,
        ..params()
    };
    assert_relative_eq!(off.effective_rayleigh_intensity(), 0.0);
    assert_relative_eq!(off.effective_nightglow_intensity(), 0.0);
    assert_eq!(off.digest().rayleigh_intensity, 0);
    assert_eq!(off.digest().nightglow_intensity, 0);
}

#[test]
fn the_time_is_not_part_of_the_digest() {
    let a = params();
    let b = SceneParams {
        time: SceneTime::fixed(time::macros::datetime!(2026-01-01 03:00 UTC)),
        ..a
    };
    assert_ne!(a, b, "the params themselves differ");
    assert_eq!(
        a.digest(),
        b.digest(),
        "the digest tracks the derived sun direction instead"
    );
}

// --- the Sun-fixed camera ---

fn sky_at(hour: i32, minute: i32) -> SkyState {
    crate::scene::sky::compute_sky_state_from_time(crate::scene::sun::make_time(
        2026, 10, 16, hour, minute, 0.0,
    ))
}

fn sun_fixed_at(solar_time: f32) -> SceneParams {
    SceneParams {
        sun_fixed: true,
        solar_time,
        ..params()
    }
}

/// The signed hour angle of the Sun seen from the camera's meridian, in
/// degrees: how far east of the eye the Sun stands about the pole.
fn sun_east_of_the_eye(camera: &CameraParams, sky: &SkyState) -> f32 {
    let eye = crate::scene::camera::OrbitalCamera::from_params(camera).eye_position();
    let sun = sky.sun_direction;
    let turned = (sun.x.atan2(sun.z) - eye.x.atan2(eye.z)).to_degrees();
    (turned + 180.0).rem_euclid(360.0) - 180.0
}

/// Hours apart on one day, the Sun stands at one hour angle from the eye:
/// the camera kept its place against the Sun while the Earth turned.
#[test]
fn the_sun_keeps_its_hour_angle_from_the_eye_through_a_day() {
    let params = sun_fixed_at(15.0);
    let angles: Vec<f32> = [(4, 0), (10, 0), (16, 0)]
        .into_iter()
        .map(|(hour, minute)| {
            let sky = sky_at(hour, minute);
            sun_east_of_the_eye(&params.camera_at(&sky), &sky)
        })
        .collect();
    for angle in &angles {
        assert_relative_eq!(*angle, angles[0], epsilon = 0.01);
    }
    // Three in the afternoon puts the Sun three hours west of the eye.
    assert_relative_eq!(angles[0], -45.0, epsilon = 0.01);
}

/// The Sun crosses the sky westward at 15 degrees an hour, and the camera
/// follows it.
#[test]
fn an_hour_later_the_camera_hangs_fifteen_degrees_further_west() {
    let params = sun_fixed_at(9.5);
    let before = params.camera_at(&sky_at(7, 20)).longitude;
    let after = params.camera_at(&sky_at(8, 20)).longitude;
    let moved = (after - before + 180.0).rem_euclid(360.0) - 180.0;
    assert_relative_eq!(moved, -15.0, epsilon = 0.05);
}

/// The Earth-fixed mode draws exactly the camera the settings hold, under
/// any sky, which is what keeps every existing frame bit for bit.
#[test]
fn the_earth_fixed_mode_resolves_to_the_camera_itself() {
    let params = SceneParams {
        sun_fixed: false,
        solar_time: 3.0,
        ..params()
    };
    for (hour, minute) in [(0, 0), (6, 45), (13, 10), (23, 59)] {
        assert_eq!(params.camera_at(&sky_at(hour, minute)), params.camera);
    }
    assert_eq!(params.held_camera(), params.camera);
}

/// The mode only ever reads one of the two keys, so the other one cannot
/// move the digest.
#[test]
fn the_digest_follows_the_key_the_mode_reads() {
    let earth = params();
    let moved_longitude = |p: SceneParams| SceneParams {
        camera: CameraParams {
            longitude: p.camera.longitude + 20.0,
            ..p.camera
        },
        ..p
    };
    let moved_time = |p: SceneParams| SceneParams {
        solar_time: p.solar_time + 1.5,
        ..p
    };
    assert_ne!(earth.digest(), moved_longitude(earth).digest());
    assert_eq!(earth.digest(), moved_time(earth).digest());

    let sun = sun_fixed_at(10.0);
    assert_eq!(sun.digest(), moved_longitude(sun).digest());
    assert_ne!(sun.digest(), moved_time(sun).digest());
}

/// Both keys travel through a config and back.
#[test]
fn the_camera_mode_and_its_time_of_day_round_trip_through_a_config() {
    let mut config = AppConfig::default();
    let original = sun_fixed_at(20.75);
    original.write_to_config(&mut config);
    assert!(config.sun_fixed);
    assert_relative_eq!(config.solar_time, 20.75);
    assert_eq!(SceneParams::from_config(&config), original);
}

/// A config written before the mode existed draws what it always drew.
#[test]
fn a_config_without_the_new_keys_draws_the_earth_fixed_camera() {
    let config: AppConfig = toml::from_str("longitude = 42.0\nlatitude = -7.0").unwrap();
    let params = SceneParams::from_config(&config);
    for (hour, minute) in [(2, 0), (14, 30)] {
        let camera = params.camera_at(&sky_at(hour, minute));
        assert_relative_eq!(camera.longitude, 42.0);
        assert_relative_eq!(camera.latitude, -7.0);
    }
}

/// Switched on with the time of day a fresh config holds, the camera looks
/// at the sunlit side.
#[test]
fn the_default_time_of_day_looks_at_the_day_side() {
    let params = SceneParams {
        sun_fixed: true,
        ..SceneParams::default()
    };
    for (hour, minute) in [(1, 0), (9, 0), (17, 0)] {
        let sky = sky_at(hour, minute);
        let eye = crate::scene::camera::OrbitalCamera::from_params(&params.camera_at(&sky))
            .eye_position();
        assert!(
            eye.normalize().dot(sky.sun_direction) > 0.5,
            "{hour}:{minute:02}"
        );
    }
}

// --- eclipse mode ---

/// A camera with every field away from its default, so a case can see
/// which of them the mode replaced.
fn turned_camera() -> CameraParams {
    CameraParams {
        longitude: 40.0,
        latitude: -12.0,
        zoom: 0.31,
        offset_x: 0.12,
        offset_y: -0.07,
        tilt_deg: 14.0,
        yaw_deg: -6.0,
        pitch_deg: 4.0,
        fov_deg: 27.0,
    }
}

/// Skies inside the 2024-04-08 eclipse and on an ordinary day, where the
/// axis misses the Earth by far.
fn eclipse_skies() -> Vec<SkyState> {
    [
        (2024, 4, 8, 17, 0),
        (2024, 4, 8, 19, 30),
        (2026, 10, 16, 9, 0),
    ]
    .into_iter()
    .map(|(year, month, day, hour, minute)| {
        crate::scene::sky::compute_sky_state_from_time(crate::scene::sun::make_time(
            year, month, day, hour, minute, 0.0,
        ))
    })
    .collect()
}

/// The mode hangs the camera over the point it follows under any sky and
/// keeps the distance, the orientation and the framing the settings hold.
#[test]
fn eclipse_mode_hangs_the_camera_over_the_point_it_follows() {
    let following = SceneParams {
        camera: turned_camera(),
        eclipse_follow: true,
        ..params()
    };
    for sky in eclipse_skies() {
        let (latitude, longitude) = eclipse::followed_point(&sky.shadow);
        assert_eq!(
            following.camera_at(&sky),
            CameraParams {
                longitude,
                latitude,
                ..turned_camera()
            }
        );
    }
}

/// Off, the two other modes resolve exactly the cameras they did before
/// the mode existed.
#[test]
fn without_eclipse_mode_the_cameras_are_the_other_modes_own() {
    for sky in eclipse_skies() {
        let earth = SceneParams {
            camera: turned_camera(),
            ..params()
        };
        assert_eq!(earth.camera_at(&sky), turned_camera());
        let sun = SceneParams {
            sun_fixed: true,
            solar_time: 7.5,
            ..earth
        };
        assert_eq!(
            sun.camera_at(&sky),
            CameraParams {
                longitude: longitude_of(7.5, sky.sun_direction),
                ..turned_camera()
            }
        );
    }
}

/// Eclipse mode comes ahead of the Sun-fixed mode, and the held camera,
/// which the digest and the drag watch take, does not see it.
#[test]
fn eclipse_mode_comes_ahead_of_the_sun_fixed_mode_and_not_into_the_held_camera() {
    for sun_fixed in [false, true] {
        let held = SceneParams {
            camera: turned_camera(),
            sun_fixed,
            solar_time: 15.0,
            ..params()
        };
        let following = SceneParams {
            eclipse_follow: true,
            ..held
        };
        for sky in eclipse_skies() {
            let (latitude, longitude) = eclipse::followed_point(&sky.shadow);
            let camera = following.camera_at(&sky);
            assert_eq!((camera.latitude, camera.longitude), (latitude, longitude));
        }
        assert_eq!(following.held_camera(), held.held_camera());
    }
}

/// The mode's key travels through a config and back, and a config
/// written before it existed loads with the mode off.
#[test]
fn the_eclipse_mode_round_trips_and_an_older_config_leaves_it_off() {
    let mut config = AppConfig::default();
    let original = SceneParams {
        eclipse_follow: true,
        ..params()
    };
    original.write_to_config(&mut config);
    assert!(config.eclipse_follow);
    assert_eq!(SceneParams::from_config(&config), original);
    let older: AppConfig = toml::from_str("longitude = 42.0\nsun_fixed = true").unwrap();
    assert!(!SceneParams::from_config(&older).eclipse_follow);
    assert!(
        digest_mutations(params())
            .iter()
            .any(|(name, _)| *name == "eclipse_follow"),
        "the digest's mutation table has no row for the mode"
    );
}

/// The three settings of the shadow's look travel through a config and
/// back, a config written before they existed loads them where tuning
/// starts, and the digest watches each.
#[test]
fn the_shadows_look_round_trips_and_an_older_config_starts_it_at_the_defaults() {
    let mut config = AppConfig::default();
    let original = SceneParams {
        moon_shadow_umbra: 0.2,
        moon_shadow_reach: 0.4,
        moon_shadow_falloff: 2.0,
        ..params()
    };
    original.write_to_config(&mut config);
    assert_eq!(SceneParams::from_config(&config), original);
    let older: AppConfig = toml::from_str("moon_shadow = 0.5").unwrap();
    let defaults = AppConfig::default();
    assert_relative_eq!(older.moon_shadow_umbra, defaults.moon_shadow_umbra);
    assert_relative_eq!(older.moon_shadow_reach, defaults.moon_shadow_reach);
    assert_relative_eq!(older.moon_shadow_falloff, defaults.moon_shadow_falloff);
    let mutations = digest_mutations(params());
    for setting in [
        "moon_shadow_umbra",
        "moon_shadow_reach",
        "moon_shadow_falloff",
    ] {
        assert!(
            mutations.iter().any(|(name, _)| *name == setting),
            "the digest's mutation table has no row for {setting}"
        );
    }
}

// --- gamma slider mapping ---

/// The slider's three anchors, against the range's own constants rather
/// than the numbers they hold today.
#[test]
fn the_gamma_slider_spans_its_range_around_the_identity() {
    assert_relative_eq!(gamma_slider_to_value(0.0), GAMMA_MIN, epsilon = 1e-5);
    assert_relative_eq!(gamma_slider_to_value(0.5), 1.0, epsilon = 1e-5);
    assert_relative_eq!(gamma_slider_to_value(1.0), GAMMA_MAX, epsilon = 1e-5);
    assert_relative_eq!(gamma_value_to_slider(1.0), 0.5, epsilon = 1e-5);
}

#[test]
fn gamma_slider_monotonic() {
    #[expect(clippy::cast_precision_loss, reason = "the loop counter is ten")]
    let values: Vec<f32> = (0..=10)
        .map(|i| gamma_slider_to_value(i as f32 / 10.0))
        .collect();
    for pair in values.windows(2) {
        assert!(
            pair[1] > pair[0],
            "expected {:.3} > {:.3}",
            pair[1],
            pair[0]
        );
    }
}

#[test]
fn gamma_roundtrip() {
    for gamma in [GAMMA_MIN, 0.5, 1.0, 2.0, GAMMA_MAX] {
        let t = gamma_value_to_slider(gamma);
        assert_relative_eq!(gamma_slider_to_value(t), gamma, epsilon = 1e-5);
    }
}
