use approx::assert_relative_eq;

use super::*;

#[test]
fn the_zoom_curve_spans_the_whole_distance_range() {
    assert_relative_eq!(zoom_to_distance(0.0), ZOOM_DISTANCE_MIN, epsilon = 1e-5);
    assert_relative_eq!(zoom_to_distance(1.0), ZOOM_DISTANCE_MAX, epsilon = 1e-3);
    // Halfway along the slider is the geometric mean of the two ends,
    // which is what makes the curve exponential rather than linear.
    assert_relative_eq!(
        zoom_to_distance(0.5),
        (ZOOM_DISTANCE_MIN * ZOOM_DISTANCE_MAX).sqrt(),
        epsilon = 0.1
    );
}

#[test]
fn zoom_to_distance_monotonic() {
    let t_values = [0.0, 0.25, 0.5, 0.75, 1.0];
    let distances: Vec<f32> = t_values.iter().map(|&t| zoom_to_distance(t)).collect();
    for i in 1..distances.len() {
        assert!(
            distances[i] > distances[i - 1],
            "distance at t={} ({}) should be > distance at t={} ({})",
            t_values[i],
            distances[i],
            t_values[i - 1],
            distances[i - 1]
        );
    }
}

#[test]
fn distance_to_zoom_roundtrip() {
    for d in [ZOOM_DISTANCE_MIN, 3.0, 8.0, 20.0, 50.0, ZOOM_DISTANCE_MAX] {
        let t = distance_to_zoom(d);
        let roundtrip = zoom_to_distance(t);
        assert_relative_eq!(roundtrip, d, epsilon = 1e-3);
    }
}

#[test]
fn mvp_with_positive_x_offset_shifts_left() {
    let aspect = 16.0 / 9.0;
    let mut cam_no_offset = OrbitalCamera::new(0.0, 0.0, 5.0);
    cam_no_offset.offset_x = 0.0;
    let mut cam_offset = OrbitalCamera::new(0.0, 0.0, 5.0);
    cam_offset.offset_x = 0.5;

    // Transform the origin point
    let point = glam::Vec4::new(0.0, 0.0, 0.0, 1.0);
    let clip_no = cam_no_offset.mvp_matrix(aspect) * point;
    let clip_yes = cam_offset.mvp_matrix(aspect) * point;

    // Offset is inverted: positive offset_x shifts the image left (negative clip X)
    assert!(
        clip_yes.x < clip_no.x,
        "clip_yes.x ({}) should be < clip_no.x ({})",
        clip_yes.x,
        clip_no.x
    );
}

#[test]
fn mvp_with_offset_preserves_depth() {
    let aspect = 16.0 / 9.0;
    let cam_no_offset = OrbitalCamera::new(0.0, 0.0, 5.0);
    let mut cam_offset = OrbitalCamera::new(0.0, 0.0, 5.0);
    cam_offset.offset_x = 0.5;

    let point = glam::Vec4::new(0.0, 0.0, 0.0, 1.0);
    let clip_no = cam_no_offset.mvp_matrix(aspect) * point;
    let clip_yes = cam_offset.mvp_matrix(aspect) * point;

    assert_relative_eq!(clip_no.z, clip_yes.z, epsilon = 1e-6);
}

#[test]
fn view_with_180_tilt_flips_vertical() {
    let cam_no_tilt = OrbitalCamera::new(0.0, 0.0, 5.0);
    let mut cam_tilt = OrbitalCamera::new(0.0, 0.0, 5.0);
    cam_tilt.tilt_deg = 180.0;

    let point = glam::Vec4::new(0.0, 1.0, 0.0, 1.0);
    let v_no = cam_no_tilt.view_matrix() * point;
    let v_yes = cam_tilt.view_matrix() * point;

    // Y components should have opposite signs (flipped)
    assert!(
        v_no.y * v_yes.y < 0.0,
        "Y should flip: no_tilt.y={}, tilt_180.y={}",
        v_no.y,
        v_yes.y
    );
}

#[test]
fn tilt_360_equals_zero() {
    let cam_0 = OrbitalCamera::new(10.0, 20.0, 5.0);
    let mut cam_360 = OrbitalCamera::new(10.0, 20.0, 5.0);
    cam_360.tilt_deg = 360.0;
    let v_0 = cam_0.view_matrix();
    let v_360 = cam_360.view_matrix();
    assert_relative_eq!(
        v_0.to_cols_array().as_slice(),
        v_360.to_cols_array().as_slice(),
        epsilon = 1e-4
    );
}

/// Yaw swings the camera about the frame's vertical and pitch about its
/// horizontal, so each one brings a point on its own axis toward the middle
/// of the frame and the opposite sign takes it the other way.
#[test]
fn yaw_and_pitch_turn_the_camera_toward_their_own_axis() {
    type Turn = fn(&mut OrbitalCamera, f32);
    type Component = fn(glam::Vec4) -> f32;
    let axes: [(&str, Turn, glam::Vec4, Component); 2] = [
        (
            "yaw",
            |cam, degrees| cam.yaw_deg = degrees,
            glam::Vec4::new(0.5, 0.0, 0.0, 1.0),
            |v| v.x,
        ),
        (
            "pitch",
            |cam, degrees| cam.pitch_deg = degrees,
            glam::Vec4::new(0.0, 0.5, 0.0, 1.0),
            |v| v.y,
        ),
    ];

    for (name, turn, point, component) in axes {
        let seen_at = |degrees: f32| {
            let mut cam = OrbitalCamera::new(0.0, 0.0, 5.0);
            turn(&mut cam, degrees);
            component(cam.view_matrix() * point)
        };
        let straight = seen_at(0.0);
        let toward = seen_at(30.0);
        let away = seen_at(-30.0);

        assert!(
            toward.abs() < straight.abs(),
            "a {name} of 30 degrees should centre the point: {toward} against {straight}"
        );
        assert!(
            (toward - straight) * (away - straight) < 0.0,
            "reversing the {name} should move the point the other way: \
             {toward} and {away} against {straight}"
        );
    }
}

#[test]
fn all_rotations_zero_equals_no_rotation() {
    let cam_base = OrbitalCamera::new(15.0, 25.0, 6.0);
    let mut cam_zero = OrbitalCamera::new(15.0, 25.0, 6.0);
    cam_zero.tilt_deg = 0.0;
    cam_zero.yaw_deg = 0.0;
    cam_zero.pitch_deg = 0.0;
    assert_relative_eq!(
        cam_base.view_matrix().to_cols_array().as_slice(),
        cam_zero.view_matrix().to_cols_array().as_slice(),
        epsilon = 1e-6
    );
}

#[test]
fn every_rotation_keeps_the_view_invertible() {
    for tilt in [0.0, 45.0, 90.0, 135.0, 180.0] {
        for yaw in [-90.0, -45.0, 0.0, 45.0, 90.0] {
            for pitch in [-90.0, -45.0, 0.0, 45.0, 90.0] {
                let mut cam = OrbitalCamera::new(10.0, 20.0, 5.0);
                cam.tilt_deg = tilt;
                cam.yaw_deg = yaw;
                cam.pitch_deg = pitch;
                let det = cam.view_matrix().determinant();
                assert!(
                    det.abs() > 0.5,
                    "tilt={tilt}, yaw={yaw}, pitch={pitch} gave a determinant of {det}"
                );
            }
        }
    }
}

#[test]
fn the_eye_sits_where_its_longitude_and_latitude_put_it() {
    // The pole is clamped short of 90 degrees to avoid gimbal lock, so the
    // camera lands near the +Y axis rather than on it.
    // One tolerance per component: the two that are exactly zero or
    // exactly the distance carry a float error near 1e-7, and only the
    // components a rotation actually works on need room.
    for (longitude, latitude, expected, tolerance) in [
        (0.0, 0.0, glam::Vec3::new(0.0, 0.0, 5.0), [1e-5, 1e-5, 1e-5]),
        (
            90.0,
            0.0,
            glam::Vec3::new(5.0, 0.0, 0.0),
            [1e-4, 1e-5, 1e-4],
        ),
        (
            0.0,
            90.0,
            glam::Vec3::new(0.0, 5.0, 0.0),
            [0.01, 0.01, 0.02],
        ),
    ] {
        let eye = OrbitalCamera::new(longitude, latitude, 5.0).eye_position();
        for (component, (actual, expected)) in [
            (eye.x, expected.x),
            (eye.y, expected.y),
            (eye.z, expected.z),
        ]
        .into_iter()
        .enumerate()
        {
            assert_relative_eq!(actual, expected, epsilon = tolerance[component]);
        }
    }
}

/// A Sun on the equator at `longitude` degrees east, tipped to
/// `declination` degrees north.
fn sun_at(longitude: f32, declination: f32) -> glam::Vec3 {
    let (lon, dec) = (longitude.to_radians(), declination.to_radians());
    glam::Vec3::new(dec.cos() * lon.sin(), dec.sin(), dec.cos() * lon.cos())
}

/// The signed angle from `from` to `to` about the north pole, in degrees,
/// positive to the east.
fn east_of(from: glam::Vec3, to: glam::Vec3) -> f32 {
    let turned = to.x.atan2(to.z) - from.x.atan2(from.z);
    wrap180(turned.to_degrees())
}

/// Both conversions undo each other wherever the Sun stands, across the
/// date line and across midnight, which are the two wraps.
#[test]
fn longitude_and_solar_time_round_trip_across_both_wraps() {
    for sun_longitude in [-179.5, -120.0, -0.25, 0.0, 33.0, 179.5] {
        let sun = sun_at(sun_longitude, 17.0);
        for hours in [0.0, 0.01, 5.5, 11.99, 12.0, 18.0, 23.75, 23.99] {
            let longitude = longitude_of(hours, sun);
            assert!(
                (-180.0..180.0).contains(&longitude),
                "{hours} h with the Sun at {sun_longitude} gave {longitude}"
            );
            let back = solar_time_of(longitude, sun);
            let error = (back - hours + 12.0).rem_euclid(24.0) - 12.0;
            assert!(
                error.abs() < 1e-3,
                "{hours} h with the Sun at {sun_longitude} came back as {back}"
            );
        }
        for longitude in [-180.0, -179.9, -45.0, 0.0, 90.0, 179.9] {
            let hours = solar_time_of(longitude, sun);
            assert!(
                (0.0..24.0).contains(&hours),
                "{longitude} with the Sun at {sun_longitude} gave {hours} h"
            );
            let back = longitude_of(hours, sun);
            assert!(
                wrap180(back - longitude).abs() < 1e-2,
                "{longitude} with the Sun at {sun_longitude} came back as {back}"
            );
        }
    }
}

/// Noon looks down the Sun's own direction, midnight from the far side of
/// the axis, and six in the evening from a quarter turn east, which is
/// where the evening terminator is.
#[test]
fn the_time_of_day_places_the_eye_against_the_sun() {
    for (sun_longitude, declination) in [(0.0, 0.0), (-75.0, 23.0), (140.0, -21.0)] {
        let sun = sun_at(sun_longitude, declination);
        let eye = |hours: f32| {
            OrbitalCamera::new(longitude_of(hours, sun), declination, 5.0)
                .eye_position()
                .normalize()
        };
        let noon = eye(12.0).angle_between(sun).to_degrees();
        assert!(noon < 0.01, "noon is {noon} degrees off the Sun");
        assert_relative_eq!(east_of(sun, eye(18.0)), 90.0, epsilon = 0.01);
        assert_relative_eq!(east_of(sun, eye(6.0)), -90.0, epsilon = 0.01);
        assert_relative_eq!(east_of(sun, eye(0.0)).abs(), 180.0, epsilon = 0.01);
    }
}

proptest::proptest! {
    #[test]
    fn zoom_range_proptest(t in 0.0_f32..=1.0) {
        let d = zoom_to_distance(t);
        proptest::prop_assert!(
            (ZOOM_DISTANCE_MIN..=ZOOM_DISTANCE_MAX).contains(&d),
            "zoom_to_distance({t}) = {d}, expected in [{}, {}]",
            ZOOM_DISTANCE_MIN, ZOOM_DISTANCE_MAX
        );
        let back = distance_to_zoom(d);
        proptest::prop_assert!(
            (back - t).abs() < 1e-4,
            "distance_to_zoom(zoom_to_distance({t})) = {back}"
        );
    }
}

/// The lens is what decides how much of the frame the globe fills, so the
/// invariant is a comparison rather than a number: the same point on the
/// limb, seen through a wider lens, lands closer to the middle.
#[test]
fn a_wider_lens_puts_the_limb_closer_to_the_centre() {
    let aspect = 16.0 / 9.0;
    let limb = glam::Vec4::new(0.0, 1.0, 0.0, 1.0);

    let mut narrow = OrbitalCamera::new(0.0, 0.0, 5.0);
    narrow.fov_deg = CAMERA_FOV_MIN;
    let mut wide = OrbitalCamera::new(0.0, 0.0, 5.0);
    wide.fov_deg = CAMERA_FOV_MAX;

    let narrow_clip = narrow.mvp_matrix(aspect) * limb;
    let wide_clip = wide.mvp_matrix(aspect) * limb;
    assert!(
        (wide_clip.y / wide_clip.w).abs() < (narrow_clip.y / narrow_clip.w).abs(),
        "wide {} should sit closer to the centre than narrow {}",
        wide_clip.y / wide_clip.w,
        narrow_clip.y / narrow_clip.w
    );
}

/// Both ends of the slider, because the projection divides by
/// `tan(fov / 2)` and that is what the range exists to stay away from.
#[test]
fn every_lens_the_slider_offers_projects_finitely() {
    let aspect = 16.0 / 9.0;
    let mut fov = CAMERA_FOV_MIN;
    while fov <= CAMERA_FOV_MAX {
        let mut cam = OrbitalCamera::new(10.0, 20.0, 5.0);
        cam.fov_deg = fov;
        let mvp = cam.mvp_matrix(aspect);
        assert!(
            mvp.to_cols_array().iter().all(|v| v.is_finite()),
            "a {fov} degree lens produced a non-finite MVP"
        );
        assert!(
            mvp.determinant().abs() > f32::EPSILON,
            "a {fov} degree lens collapsed the projection"
        );
        fov += 5.0;
    }
}

#[test]
fn all_presets_produce_valid_mvp() {
    let aspect = 16.0 / 9.0;
    for (i, p) in PRESETS.iter().enumerate() {
        let mut cam = OrbitalCamera::new(p.longitude, p.latitude, zoom_to_distance(p.zoom));
        cam.offset_x = p.offset_x;
        cam.offset_y = p.offset_y;
        cam.tilt_deg = p.tilt_deg;
        cam.yaw_deg = p.yaw_deg;
        cam.pitch_deg = p.pitch_deg;
        cam.fov_deg = p.fov_deg;

        let mvp = cam.mvp_matrix(aspect);
        assert!(
            mvp.to_cols_array().iter().all(|v| v.is_finite()),
            "Preset {i} produced non-finite MVP"
        );
        assert!(
            cam.view_matrix().determinant().abs() > 0.5,
            "Preset {i} produced degenerate view matrix"
        );
    }
}
