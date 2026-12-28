use approx::assert_relative_eq;

use super::*;

// --- wrap_longitude ---

/// The half-open range is what makes the wrap a normal form: 180 comes back
/// as -180 so that one angle has one spelling. `wrap_angle_180` answers the
/// same question and has to agree everywhere.
#[test]
fn an_angle_wraps_into_the_half_open_range_around_zero() {
    for (angle, wrapped) in [
        (0.0, 0.0),
        (-90.0, -90.0),
        (360.0, 0.0),
        (-360.0, 0.0),
        (540.0, -180.0),
        (-180.0, -180.0),
        (180.0, -180.0),
    ] {
        assert_relative_eq!(wrap_longitude(angle), wrapped);
        assert_relative_eq!(wrap_angle_180(angle), wrapped);
    }
}

// --- apply_globe_drag ---

#[test]
fn globe_drag_no_movement() {
    let (lon, lat) = apply_globe_drag(10.0, 20.0, 0.0, 0.5, 0.0, 0.0);
    assert_relative_eq!(lon, 10.0);
    assert_relative_eq!(lat, 20.0);
}

#[test]
fn globe_drag_horizontal_without_tilt() {
    let (lon, _lat) = apply_globe_drag(0.0, 0.0, 0.0, 0.5, 10.0, 0.0);
    assert!(lon < 0.0, "dragging right should decrease longitude");
}

#[test]
fn globe_drag_vertical_without_tilt() {
    let (_lon, lat) = apply_globe_drag(0.0, 0.0, 0.0, 0.5, 0.0, -10.0);
    assert!(lat < 0.0, "dragging up should decrease latitude");
}

/// A drag that would take the camera over a pole stops just short of it,
/// at either end. That the whole range is respected for any drag is
/// `globe_drag_latitude_always_in_range`.
#[test]
fn globe_drag_latitude_stops_at_both_poles() {
    let (_lon, north) = apply_globe_drag(0.0, 88.0, 0.0, 0.5, 0.0, 1000.0);
    assert_relative_eq!(north, 89.0);
    let (_lon, south) = apply_globe_drag(0.0, -88.0, 0.0, 0.5, 0.0, -1000.0);
    assert_relative_eq!(south, -89.0);
}

#[test]
fn globe_drag_tilt_correction_rotates_deltas() {
    let (_lon_tilted, lat_tilted) = apply_globe_drag(0.0, 0.0, 90.0, 0.5, 10.0, 0.0);
    let (_lon_normal, lat_normal) = apply_globe_drag(0.0, 0.0, 0.0, 0.5, 10.0, 0.0);

    assert!(
        lat_tilted.abs() > lat_normal.abs(),
        "90-degree tilt should redirect horizontal drag to latitude"
    );
}

#[test]
fn globe_drag_zoom_sensitivity() {
    let (lon_close, _) = apply_globe_drag(0.0, 0.0, 0.0, 0.0, 10.0, 0.0);
    let (lon_far, _) = apply_globe_drag(0.0, 0.0, 0.0, 1.0, 10.0, 0.0);
    assert!(
        lon_far.abs() > lon_close.abs(),
        "farther zoom should produce larger longitude change"
    );
}

// --- the speed-dependent gain ---

/// Where the sky lens puts a direction `theta` off the view axis, in
/// pixels from the frame's center.
///
/// Through `sky_lens_disc`, which is the projection the Sun's own image
/// goes through, so what this measures is where the Sun would be drawn
/// rather than a second spelling of the lens.
/// Where a direction `theta_deg` off the axis lands on a 16:9 frame whose
/// short edge is `short_edge` pixels, at a sky setting of `sky_fov_deg`.
fn image_pixels(theta_deg: f32, sky_fov_deg: f32, short_edge: f32) -> f32 {
    let viewport = glam::Vec2::new(short_edge * 16.0 / 9.0, short_edge);
    let horizontal = 4.0
        * ((sky_fov_deg.to_radians() * 0.25).tan() * 16.0 / 9.0)
            .atan()
            .to_degrees();
    let theta = theta_deg.to_radians();
    let direction = glam::Vec3::new(theta.sin(), 0.0, -theta.cos());
    let disc = sky_lens::sky_lens_disc(
        direction,
        0.001_f32.to_radians(),
        horizontal,
        glam::Vec2::ZERO,
        viewport,
    )
    .expect("a direction near the view axis has an image");
    disc.center.x - viewport.x * 0.5
}

#[test]
fn the_fine_gain_moves_the_suns_image_half_a_pixel() {
    // Measured across four degrees of sky rather than across one gain,
    // because recovering an angle of a hundredth of a degree from a
    // direction costs an `acos` of a cosine that is 1.0 in f32. Over four
    // degrees the lens is still linear to a part in ten thousand, so the
    // span holds one pixel for every two gains inside it.
    let short_edge = 1080.0;
    let half_span = 2.0_f32;
    for sky_fov in [30.0_f32, 86.0, 120.0] {
        let gain = fine_drag_gain(sky_fov, short_edge);
        let span = image_pixels(half_span, sky_fov, short_edge)
            - image_pixels(-half_span, sky_fov, short_edge);
        assert_relative_eq!(span, half_span / gain, max_relative = 0.001);
    }
}

/// On a 16:9 panel the short edge gain is the gain the width gave before
/// the settings moved to the short edge, at the default sky.
#[test]
fn the_fine_gain_on_a_16_9_panel_is_the_one_the_width_gave() {
    let width_gain = (2.0 * (140.0_f32.to_radians() * 0.25).tan() / 1920.0).to_degrees();
    assert_relative_eq!(
        fine_drag_gain(86.0, 1080.0),
        width_gain,
        max_relative = 2e-4
    );
}

#[test]
fn a_slow_hand_turns_the_globe_at_the_same_rate_at_every_zoom() {
    // The fine gain is a property of the sky lens rather than of the
    // camera, so the only thing that can make a slow drag differ between
    // two zooms is the cap against the coarse gain. Walking the whole
    // slider is what says where that cap is active.
    for (sky_fov, capped_somewhere) in [(86.0_f32, false), (120.0, true)] {
        let fine = fine_drag_gain(sky_fov, 1080.0);
        let mut capped = 0;
        for step in 0..=1000_u16 {
            let coarse = coarse_drag_gain(f32::from(step) / 1000.0);
            let gain = drag_gain(0.0, coarse, fine);
            if coarse < fine {
                capped += 1;
                assert_relative_eq!(gain, coarse);
            } else {
                assert_relative_eq!(gain, fine);
            }
        }
        assert_eq!(
            capped > 0,
            capped_somewhere,
            "at {sky_fov} degrees of sky the coarse gain capped the fine one                  at {capped} of 1001 zooms"
        );
    }
}

#[test]
fn the_fine_gain_never_exceeds_the_coarse_one() {
    // The nearest zoom against the widest sky is the one framing where a
    // deliberate hand would otherwise turn the globe faster than a sweeping
    // one.
    let coarse = coarse_drag_gain(0.0);
    let fine = fine_drag_gain(120.0, 1080.0);
    assert!(fine > coarse, "the two no longer cross at the nearest zoom");
    assert_relative_eq!(drag_gain(0.0, coarse, fine), coarse);
}

#[test]
fn a_slow_hand_gets_the_fine_gain_and_a_sweep_the_coarse_one() {
    let coarse = coarse_drag_gain(0.5);
    let fine = fine_drag_gain(86.0, 1080.0);
    assert_relative_eq!(drag_gain(0.0, coarse, fine), fine);
    assert_relative_eq!(drag_gain(FINE_DRAG_SPEED, coarse, fine), fine);
    assert_relative_eq!(drag_gain(COARSE_DRAG_SPEED, coarse, fine), coarse);
    assert_relative_eq!(drag_gain(10_000.0, coarse, fine), coarse);
}

#[test]
fn a_sweep_turns_the_globe_exactly_as_it_always_did() {
    // Every zoom the slider reaches, because the blend's own arithmetic is
    // where this could fail: `fine + (coarse - fine)` rounds away from
    // `coarse` at some of them, which is why the sweeping end returns the
    // coarse gain itself.
    let fine = fine_drag_gain(86.0, 1080.0);
    for step in 0..=1000_u16 {
        let zoom = f32::from(step) / 1000.0;
        let gain = drag_gain(COARSE_DRAG_SPEED, coarse_drag_gain(zoom), fine);
        let swept = apply_globe_drag_at(12.0, -5.0, 21.0, 9.0, -4.0, gain);
        let before = apply_globe_drag(12.0, -5.0, 21.0, zoom, 9.0, -4.0);
        assert_eq!(
            swept, before,
            "a sweep at zoom {zoom} turned the globe differently"
        );
    }
}

#[test]
fn the_speed_estimate_follows_a_constant_hand() {
    let mut speed = DragSpeed::default();
    let step = DRAG_SPEED_TIME_CONSTANT / 4.0;
    let target = 240.0;
    let mut estimate = 0.0;
    for _ in 0..12 {
        estimate = speed.observe(target * step, step);
    }
    assert_relative_eq!(estimate, target, max_relative = 0.05);
}

#[test]
fn a_pause_reads_as_a_slow_start() {
    // Ten pixels after two seconds of stillness is two pixels a second if
    // the interval is taken at face value, and twenty if it is capped.
    let mut capped = DragSpeed::default();
    let mut at_the_cap = DragSpeed::default();
    assert_relative_eq!(
        capped.observe(10.0, 2.0),
        at_the_cap.observe(10.0, DRAG_SPEED_MAX_INTERVAL)
    );
}

// --- apply_frame_drag ---

#[test]
fn frame_drag_no_movement() {
    let (x, y) = apply_frame_drag(1.0, 1.0, 0.5, 0.0, 0.0);
    assert_relative_eq!(x, 1.0);
    assert_relative_eq!(y, 1.0);
}

/// Both ends of the pan clamp. The range itself is `frame_drag_always_in_range`.
#[test]
fn frame_drag_clamps_at_both_ends() {
    use crate::camera_controls::{OFFSET_LIMIT_X, OFFSET_LIMIT_Y};

    let (x, y) = apply_frame_drag(2.9, 2.9, 0.5, -10000.0, 10000.0);
    assert_relative_eq!(x, OFFSET_LIMIT_X);
    assert_relative_eq!(y, OFFSET_LIMIT_Y);
    let (x, y) = apply_frame_drag(-2.9, -2.9, 0.5, 10000.0, -10000.0);
    assert_relative_eq!(x, -OFFSET_LIMIT_X);
    assert_relative_eq!(y, -OFFSET_LIMIT_Y);
}

#[test]
fn frame_drag_zoom_sensitivity() {
    let (x_close, _) = apply_frame_drag(0.0, 0.0, 0.0, 100.0, 0.0);
    let (x_far, _) = apply_frame_drag(0.0, 0.0, 1.0, 100.0, 0.0);
    assert!(
        x_far.abs() > x_close.abs(),
        "farther zoom should produce larger offset change"
    );
}

// --- apply_orient_drag ---

#[test]
fn orient_drag_no_movement() {
    let (yaw, pitch) = apply_orient_drag(10.0, 20.0, 0.0, 0.0);
    assert_relative_eq!(yaw, 10.0);
    assert_relative_eq!(pitch, 20.0);
}

/// Both ends of the orientation clamp. The range itself is
/// `orient_drag_always_in_range`.
#[test]
fn orient_drag_clamps_at_both_ends() {
    let (yaw, pitch) = apply_orient_drag(89.0, 89.0, 100.0, -100.0);
    assert_relative_eq!(yaw, 90.0);
    assert_relative_eq!(pitch, 90.0);
    let (yaw, pitch) = apply_orient_drag(-89.0, -89.0, -100.0, 100.0);
    assert_relative_eq!(yaw, -90.0);
    assert_relative_eq!(pitch, -90.0);
}

// --- apply_tilt_drag ---

#[test]
fn tilt_drag_no_movement() {
    assert_relative_eq!(apply_tilt_drag(45.0, 0.0), 45.0);
}

#[test]
fn tilt_drag_wraps_positive() {
    // 170 + 30 * 0.5 = 185, wraps to -175
    let result = apply_tilt_drag(170.0, 30.0);
    assert_relative_eq!(result, -175.0);
}

#[test]
fn tilt_drag_wraps_negative() {
    // -170 - 30 * 0.5 = -185, wraps to 175
    let result = apply_tilt_drag(-170.0, -30.0);
    assert_relative_eq!(result, 175.0);
}

// --- apply_zoom_scroll ---

#[test]
fn zoom_scroll_no_delta() {
    assert_relative_eq!(apply_zoom_scroll(0.5, 0.0), 0.5);
}

/// Both ends of the zoom clamp. The range itself is
/// `zoom_scroll_always_in_unit_range`.
#[test]
fn zoom_scroll_clamps_at_both_ends() {
    assert_relative_eq!(apply_zoom_scroll(0.01, 10000.0), 0.0);
    assert_relative_eq!(apply_zoom_scroll(0.99, -10000.0), 1.0);
}

#[test]
fn zoom_scroll_up_decreases() {
    // Positive delta (scroll up) should decrease zoom (zoom in)
    let result = apply_zoom_scroll(0.5, 100.0);
    assert!(result < 0.5, "scroll up should decrease zoom");
}

// --- proptests ---

mod proptests {
    use proptest::prelude::*;

    use super::super::*;

    proptest! {
        #[test]
        fn wrap_longitude_always_in_range(lon in -1000.0f32..1000.0) {
            let wrapped = wrap_longitude(lon);
            prop_assert!(wrapped >= -180.0, "wrapped longitude {wrapped} < -180");
            prop_assert!(wrapped < 180.0, "wrapped longitude {wrapped} >= 180");
        }

        #[test]
        fn zoom_scroll_always_in_unit_range(
            zoom in 0.0f32..=1.0,
            delta in -10000.0f32..10000.0,
        ) {
            let result = apply_zoom_scroll(zoom, delta);
            prop_assert!(result >= 0.0, "zoom {result} < 0");
            prop_assert!(result <= 1.0, "zoom {result} > 1");
        }

        #[test]
        fn globe_drag_latitude_always_in_range(
            lat in -89.0f32..=89.0,
            tilt in -180.0f32..180.0,
            zoom in 0.0f32..=1.0,
            dx in -500.0f32..500.0,
            dy in -500.0f32..500.0,
        ) {
            let (_lon, new_lat) = apply_globe_drag(0.0, lat, tilt, zoom, dx, dy);
            prop_assert!(new_lat >= -89.0, "latitude {new_lat} < -89");
            prop_assert!(new_lat <= 89.0, "latitude {new_lat} > 89");
        }

        #[test]
        fn globe_drag_longitude_always_in_range(
            lon in -180.0f32..180.0,
            tilt in -180.0f32..180.0,
            zoom in 0.0f32..=1.0,
            dx in -500.0f32..500.0,
            dy in -500.0f32..500.0,
        ) {
            let (new_lon, _lat) = apply_globe_drag(lon, 0.0, tilt, zoom, dx, dy);
            prop_assert!(new_lon >= -180.0, "longitude {new_lon} < -180");
            prop_assert!(new_lon < 180.0, "longitude {new_lon} >= 180");
        }

        #[test]
        fn drag_gain_stays_between_its_two_ends(
            speed in 0.0f32..5000.0,
            coarse in 0.001f32..1.0,
            fine in 0.001f32..1.0,
        ) {
            let gain = drag_gain(speed, coarse, fine);
            let low = fine.min(coarse);
            prop_assert!(gain >= low - 1e-6, "gain {gain} below its fine end {low}");
            prop_assert!(gain <= coarse + 1e-6, "gain {gain} above its coarse end {coarse}");
        }

        #[test]
        fn drag_gain_rises_with_the_cursors_speed(
            slower in 0.0f32..5000.0,
            faster in 0.0f32..5000.0,
            coarse in 0.001f32..1.0,
            fine in 0.001f32..1.0,
        ) {
            let (slower, faster) = (slower.min(faster), slower.max(faster));
            let at_slower = drag_gain(slower, coarse, fine);
            let at_faster = drag_gain(faster, coarse, fine);
            prop_assert!(
                at_faster >= at_slower - 1e-6,
                "{faster} px/s gave {at_faster}, less than the {at_slower} of {slower}"
            );
        }

        #[test]
        fn drag_gain_is_continuous_in_the_speed(
            speed in 0.0f32..5000.0,
            coarse in 0.001f32..1.0,
            fine in 0.001f32..1.0,
        ) {
            // A percent of the speed either side of any point moves the
            // gain by a small part of the distance between its two ends,
            // which is what says there is no step anywhere in the blend.
            let span = (coarse - fine.min(coarse)).abs();
            let below = drag_gain(speed * 0.99, coarse, fine);
            let above = drag_gain(speed * 1.01, coarse, fine);
            prop_assert!(
                (above - below).abs() <= span * 0.02 + 1e-6,
                "the gain stepped from {below} to {above} over a percent of {speed} px/s"
            );
        }

        #[test]
        fn the_speed_estimate_is_never_negative_or_wild(
            delta in -2000.0f32..2000.0,
            seconds in -1.0f32..10.0,
        ) {
            let mut speed = DragSpeed::default();
            let estimate = speed.observe(delta, seconds);
            prop_assert!(estimate >= 0.0, "speed {estimate} is negative");
            prop_assert!(estimate.is_finite(), "speed {estimate} is not finite");
        }

        #[test]
        fn frame_drag_always_in_range(
            ox in -5.5f32..=5.5,
            oy in -3.0f32..=3.0,
            zoom in 0.0f32..=1.0,
            dx in -500.0f32..500.0,
            dy in -500.0f32..500.0,
        ) {
            let (new_x, new_y) = apply_frame_drag(ox, oy, zoom, dx, dy);
            let (limit_x, limit_y) = (
                crate::camera_controls::OFFSET_LIMIT_X,
                crate::camera_controls::OFFSET_LIMIT_Y,
            );
            prop_assert!((-limit_x..=limit_x).contains(&new_x), "offset_x {new_x} out of range");
            prop_assert!((-limit_y..=limit_y).contains(&new_y), "offset_y {new_y} out of range");
        }

        #[test]
        fn orient_drag_always_in_range(
            yaw in -90.0f32..=90.0,
            pitch in -90.0f32..=90.0,
            dx in -500.0f32..500.0,
            dy in -500.0f32..500.0,
        ) {
            let (new_yaw, new_pitch) = apply_orient_drag(yaw, pitch, dx, dy);
            prop_assert!((-90.0..=90.0).contains(&new_yaw), "yaw {new_yaw} out of range");
            prop_assert!((-90.0..=90.0).contains(&new_pitch), "pitch {new_pitch} out of range");
        }
    }
}
