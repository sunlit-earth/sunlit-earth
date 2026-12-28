use approx::assert_relative_eq;

use super::*;
use crate::scene::camera::OrbitalCamera;
use crate::scene::sky_lens::sky_lens_edge_radius;

// --- the flux the visible disk delivers ---

/// A disk clear of the band delivers all of its light and is white doing
/// it, and both have to be exact: the goldens with a Sun well above the
/// limb come back byte for byte only if nothing here rounds.
#[test]
fn a_disk_clear_of_the_band_carries_all_of_its_light() {
    let (tint, transmission) = integrate_disk(400.0, 4.0, 100.0, 100.0, 8.0, 95.565, 1.0, 1.0);
    assert_eq!(transmission, 1.0);
    assert_eq!(tint, Vec3::ONE);
}

/// Half the disk behind the limb with the visible half in the lowest tenth
/// of the band: the area says a half and the light says far less, which is
/// the whole reason the glare is a function of flux and not of area.
#[test]
fn a_disk_half_behind_the_limb_in_the_red_carries_almost_nothing() {
    let (tint, transmission) = integrate_disk(100.0, 5.0, 100.0, 100.0, 50.0, 95.565, 1.0, 1.0);
    assert!(
        transmission < 0.05,
        "the visible half is in the red, so it cannot carry {transmission} of the light"
    );
    assert!(
        tint.z < tint.y && tint.y < tint.x,
        "and what it carries is red, got {tint}"
    );
}

// --- the exposure gain ---

#[test]
fn the_glare_peaks_where_the_disk_clears_the_zone_and_settles_above_it() {
    assert_relative_eq!(exposure_gain(-2.0, 3.0, 4.0), 3.0);
    assert_relative_eq!(exposure_gain(1.0, 3.0, 4.0), 3.0);
    assert!(exposure_gain(2.0, 3.0, 4.0) < 3.0);
    assert!(exposure_gain(2.0, 3.0, 4.0) > exposure_gain(4.0, 3.0, 4.0));
    assert_relative_eq!(exposure_gain(5.0, 3.0, 4.0), 1.0);
    assert_relative_eq!(exposure_gain(80.0, 3.0, 4.0), 1.0);
}

#[test]
fn a_boost_of_one_is_the_physical_answer_at_every_height() {
    for height in [-3.0, 0.0, 1.0, 2.5, 40.0] {
        assert_relative_eq!(exposure_gain(height, 1.0, 4.0), 1.0);
    }
}

// --- refraction ---

#[test]
fn no_refraction_leaves_the_disk_exactly_where_it_is() {
    for height in [-9.0, -0.46, 0.0, 0.3, 7.0] {
        let (apparent, squash) = refract(height, 0.0);
        assert_eq!(apparent, height);
        assert_eq!(squash, 1.0);
    }
}

/// The derived figures: a seventh of the vertical size at the horizon, and
/// most of it back by a third of the way up the band.
#[test]
fn the_flattening_matches_the_orbital_measurements() {
    let (apparent, squash) = refract(-0.46, 1.0);
    assert_relative_eq!(apparent, 0.0, epsilon = 1e-5);
    assert_relative_eq!(squash, 0.137, epsilon = 0.002);
    let one_third = 1.0 / 3.0 - 0.46 * (-REFRACTION_EXPONENT / 3.0).exp();
    let (apparent, squash) = refract(one_third, 1.0);
    assert_relative_eq!(apparent, 1.0 / 3.0, epsilon = 1e-4);
    assert_relative_eq!(squash, 0.94, epsilon = 0.002);
}

#[test]
fn the_newton_solve_inverts_the_map_it_is_solving() {
    for step in 0..60 {
        #[expect(clippy::cast_precision_loss, reason = "the loop counter is sixty")]
        let apparent = step as f32 * 0.05;
        let geometric = apparent - 0.46 * (-REFRACTION_EXPONENT * apparent).exp();
        let (solved, _) = refract(geometric, 1.0);
        assert_relative_eq!(solved, apparent, epsilon = 1e-4);
    }
}

#[test]
fn the_lift_is_monotonic_and_never_more_than_the_whole_atmosphere() {
    let mut previous = f32::NEG_INFINITY;
    for step in -40..60 {
        #[expect(clippy::cast_precision_loss, reason = "the loop counter is a hundred")]
        let geometric = step as f32 * 0.05;
        let (apparent, squash) = refract(geometric, 1.0);
        assert!(
            apparent > previous,
            "the map has to be monotonic at {geometric}"
        );
        assert!(
            apparent - geometric <= REFRACTION_LIFT_ZONES + 1e-5,
            "a lift of {} at {geometric} is more than the atmosphere is worth",
            apparent - geometric
        );
        assert!((0.1..=1.0).contains(&squash));
        previous = apparent;
    }
}

/// Flattening the disk about its own center and moving the limb it is cut
/// by are the same thing in area fractions, which is what lets `visibility`
/// stay circle against circle. Checked against the ellipse itself, sampled.
///
/// The identity is exact where the limb is a straight line, and the limb is
/// a circle: scaling one axis takes a circle to an ellipse, so the pulled
/// back limb agrees with the moved circle where the disk sits and curves
/// away from it to either side. What that costs is a function of how large
/// the disk is against the globe, and it is worst where the disk is deepest
/// in the band, which is where its light is nearly gone, so a glare already
/// down to a hundredth is what carries the error. `docs/rendering.md` has
/// the error measured at each disk size; it leaves little room under this
/// case's tolerance, so the sampling density below is not free to fall.
#[test]
fn a_squashed_disk_against_the_limb_is_a_round_one_against_a_moved_limb() {
    let globe_radius = 120.0_f32;
    let disk_radius = 5.0_f32;
    for squash in [0.15_f32, 0.4, 0.75, 1.0] {
        for offset in [-4.0_f32, -2.0, 0.0, 3.0, 4.5] {
            let center = globe_radius + offset;
            let spread = 1.0 / squash - 1.0;
            let moved = globe_radius + spread * (globe_radius - center);
            let reported = visibility(
                ScreenCircle {
                    center: Vec2::new(center, 0.0),
                    radius: disk_radius,
                },
                ScreenCircle {
                    center: Vec2::ZERO,
                    radius: moved,
                },
                None,
            )
            .visible_fraction;

            // The ellipse the shader actually draws, sampled on a grid.
            let steps: i16 = 400;
            let mut inside = 0_u32;
            let mut clear = 0_u32;
            for row in 0..steps {
                for column in 0..steps {
                    let u = (f32::from(row) + 0.5) / f32::from(steps) * 2.0 - 1.0;
                    let v = (f32::from(column) + 0.5) / f32::from(steps) * 2.0 - 1.0;
                    if u * u + v * v > 1.0 {
                        continue;
                    }
                    inside += 1;
                    let drawn = center + squash * u * disk_radius;
                    let across = v * disk_radius;
                    if (drawn * drawn + across * across).sqrt() > globe_radius {
                        clear += 1;
                    }
                }
            }
            let sampled = f64::from(clear) / f64::from(inside);
            assert!(
                (f64::from(reported) - sampled).abs() < 0.03,
                "squash {squash} at offset {offset}: the identity says {reported} and the \
                 ellipse itself {sampled}"
            );
        }
    }
}

// --- the forward lobe's width ---

#[test]
fn the_asymmetry_puts_the_lobe_at_half_where_the_slider_says() {
    for width in [10.0_f32, 30.0, 60.0, 90.0] {
        let g = henyey_greenstein_asymmetry(width);
        let cosine = width.to_radians().cos();
        let lobe = ((1.0 - g) * (1.0 - g) / (1.0 + g * g - 2.0 * g * cosine)).powf(1.5);
        assert_relative_eq!(lobe, 0.5, epsilon = 1e-3);
    }
    assert!(
        henyey_greenstein_asymmetry(10.0) > henyey_greenstein_asymmetry(90.0),
        "a narrower band is a more forward-scattering one"
    );
}

/// The aspect ratio at which the two lenses agree about angular scale.
///
/// The sky lens maps a small angle to `theta * W / (4 * edge)` pixels and
/// the Earth lens maps one to `alpha * H / (2 * tan(fov / 2))`. Setting
/// those equal fixes the aspect ratio once both fields of view are chosen,
/// and 60 degrees is the sky slider's own minimum rather than a number from
/// outside the product's range.
const AGREEING_SKY_FOV: f32 = 60.0;
const CAMERA_FOV: f32 = crate::scene::camera::DEFAULT_CAMERA_FOV;

fn agreeing_viewport() -> Vec2 {
    let aspect =
        2.0 * sky_lens_edge_radius(AGREEING_SKY_FOV) / (CAMERA_FOV * 0.5).to_radians().tan();
    Vec2::new(500.0 * aspect, 500.0)
}

#[test]
fn the_screen_space_fraction_matches_the_ephemeris_where_the_lenses_agree() {
    let viewport = agreeing_viewport();
    let camera = OrbitalCamera::new(0.0, 0.0, 80.0);
    let eye = camera.eye_position();
    let limb = (1.0_f32 / 80.0).asin();
    let mut worst = 0.0_f32;
    for step in 0..=40 {
        #[expect(clippy::cast_precision_loss, reason = "the loop counter is forty")]
        let separation = limb * 2.0 * step as f32 / 40.0;
        // The eye sits on +Z looking at the origin, so a direction tilted
        // out of the view axis by `separation` is a rotation about X.
        let sun = Vec3::new(0.0, separation.sin(), -separation.cos());
        let placement = place_sun(&SunPlacementInputs {
            sun_world_direction: sun,
            view: camera.view_matrix(),
            mvp: camera.mvp_matrix(viewport.x / viewport.y),
            eye_distance: camera.distance,
            sky_fov_deg: AGREEING_SKY_FOV,
            camera_fov_deg: CAMERA_FOV,
            atmosphere_radius: crate::params::RAYLEIGH_RADIUS,
            screen_offset: Vec2::ZERO,
            viewport,
            moon_disc: None,
            horizon: SunHorizonParams::GEOMETRIC,
        });
        let reference = angular_visible_fraction(sun, eye, 1.0);
        worst = worst.max((placement.visibility.visible_fraction - reference).abs());
    }
    assert!(
        worst < 0.01,
        "the screen-space fraction and the ephemeris one differ by {worst} at worst"
    );
}

/// `place_sun` hands the Moon's circle on to [`visibility`].
#[test]
fn place_sun_measures_the_sun_against_the_moon_it_was_given() {
    let viewport = agreeing_viewport();
    let camera = OrbitalCamera::new(0.0, 0.0, 80.0);
    // Thirty degrees off the view axis, where the painted globe is a few
    // degrees wide: nothing but the Moon can hide the disk here.
    let off_axis = 30.0_f32.to_radians();
    let sun = Vec3::new(0.0, off_axis.sin(), -off_axis.cos());
    let inputs = |moon_disc| SunPlacementInputs {
        sun_world_direction: sun,
        view: camera.view_matrix(),
        mvp: camera.mvp_matrix(viewport.x / viewport.y),
        eye_distance: camera.distance,
        sky_fov_deg: AGREEING_SKY_FOV,
        camera_fov_deg: CAMERA_FOV,
        atmosphere_radius: crate::params::RAYLEIGH_RADIUS,
        screen_offset: Vec2::ZERO,
        viewport,
        moon_disc,
        horizon: SunHorizonParams::GEOMETRIC,
    };
    let clear = place_sun(&inputs(None));
    assert_relative_eq!(clear.visibility.visible_fraction, 1.0);

    let view_direction = (camera.view_matrix() * sun.extend(0.0))
        .truncate()
        .normalize();
    let disk = sky_lens_disc(
        view_direction,
        SUN_ANGULAR_RADIUS_DEGREES.to_radians(),
        AGREEING_SKY_FOV,
        Vec2::ZERO,
        viewport,
    )
    .expect("the sun has an image at this framing");
    let eclipsed = place_sun(&inputs(Some(ScreenCircle {
        center: disk.center,
        radius: clear.disk_radius_pixels * 2.0,
    })));
    assert_relative_eq!(eclipsed.visibility.visible_fraction, 0.0);
}

#[test]
fn panning_the_frame_moves_the_sun_and_the_globe_together() {
    let viewport = Vec2::new(512.0, 256.0);
    let aspect = viewport.x / viewport.y;
    // The pan the renderer applies to the globe and the one it hands the
    // sky lens are the same pan with opposite signs, so a sign error in
    // either one separates the Sun from the silhouette it is measured
    // against.
    let (offset_x, offset_y) = (0.3_f32, -0.15_f32);
    let fraction = |tilt: f32, panned: bool| {
        let mut camera = OrbitalCamera::new(0.0, 0.0, 8.0);
        if panned {
            camera.offset_x = offset_x;
            camera.offset_y = offset_y;
        }
        let screen_offset = if panned {
            Vec2::new(-offset_x, -offset_y)
        } else {
            Vec2::ZERO
        };
        place_sun(&SunPlacementInputs {
            sun_world_direction: Vec3::new(tilt.sin(), 0.0, -tilt.cos()),
            view: camera.view_matrix(),
            mvp: camera.mvp_matrix(aspect),
            eye_distance: camera.distance,
            sky_fov_deg: 60.0,
            camera_fov_deg: CAMERA_FOV,
            atmosphere_radius: crate::params::RAYLEIGH_RADIUS,
            screen_offset,
            viewport,
            moon_disc: None,
            horizon: SunHorizonParams::GEOMETRIC,
        })
        .visibility
        .visible_fraction
    };
    let mut seen_partial = false;
    for step in 0..=40 {
        #[expect(clippy::cast_precision_loss, reason = "the loop counter is forty")]
        let tilt = (step as f32 / 40.0) * 40.0_f32.to_radians();
        let centered = fraction(tilt, false);
        let panned = fraction(tilt, true);
        assert_relative_eq!(centered, panned, epsilon = 1e-4);
        if centered > 0.01 && centered < 0.99 {
            seen_partial = true;
        }
    }
    assert!(seen_partial, "the sweep never crossed the painted limb");
}

#[test]
fn a_sub_pixel_disk_is_floored_rather_than_lost() {
    let viewport = Vec2::new(512.0, 256.0);
    let camera = OrbitalCamera::new(0.0, 0.0, 8.0);
    let tilt = 20.0_f32.to_radians();
    let placement = place_sun(&SunPlacementInputs {
        // Well clear of the globe but near enough to the view axis that
        // the lens is not stretching the disk: at 140 degrees on a 512
        // pixel frame the true disk is under a pixel across.
        sun_world_direction: Vec3::new(tilt.sin(), 0.0, -tilt.cos()),
        view: camera.view_matrix(),
        mvp: camera.mvp_matrix(2.0),
        eye_distance: camera.distance,
        sky_fov_deg: 140.0,
        camera_fov_deg: CAMERA_FOV,
        atmosphere_radius: crate::params::RAYLEIGH_RADIUS,
        screen_offset: Vec2::ZERO,
        viewport,
        moon_disc: None,
        horizon: SunHorizonParams::GEOMETRIC,
    });
    assert_relative_eq!(placement.disk_radius_pixels, MIN_BODY_DISK_RADIUS_PIXELS);
}

#[test]
fn a_sun_behind_the_globe_reports_nothing_visible() {
    let viewport = Vec2::new(1920.0, 1080.0);
    let camera = OrbitalCamera::new(0.0, 0.0, 8.0);
    let placement = place_sun(&SunPlacementInputs {
        // Straight through the globe, away from the eye.
        sun_world_direction: Vec3::NEG_Z,
        view: camera.view_matrix(),
        mvp: camera.mvp_matrix(viewport.x / viewport.y),
        eye_distance: camera.distance,
        sky_fov_deg: 140.0,
        camera_fov_deg: CAMERA_FOV,
        atmosphere_radius: crate::params::RAYLEIGH_RADIUS,
        screen_offset: Vec2::ZERO,
        viewport,
        moon_disc: None,
        horizon: SunHorizonParams::GEOMETRIC,
    });
    assert_relative_eq!(placement.visibility.visible_fraction, 0.0);
}
