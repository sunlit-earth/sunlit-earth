use super::*;

#[test]
fn preview_size_below_the_cap_comes_back_as_asked() {
    for tier in [QualityTier::Low, QualityTier::Medium, QualityTier::High] {
        let widest = tier.max_preview_width().min(3841);
        for size in [(1, 1), (widest / 3, 200), (widest - 1, 641), (widest, 2161)] {
            assert_eq!(preview_target_size(size, tier), size, "{tier:?}");
        }
    }
}

#[test]
fn preview_size_above_the_cap_keeps_the_aspect_at_the_caps_width() {
    for tier in [QualityTier::Low, QualityTier::Medium] {
        let cap = tier.max_preview_width();
        for (rw, rh) in [
            (cap * 3, cap * 2 - 1),
            (cap + 641, 1439),
            (cap * 4, 917),
            (cap + 1, 3),
        ] {
            let (w, h) = preview_target_size((rw, rh), tier);
            assert_eq!(w, cap, "{rw}x{rh} at {tier:?}");
            let ideal = f64::from(rh) * f64::from(cap) / f64::from(rw);
            assert!(
                (f64::from(h) - ideal).abs() <= 0.5,
                "{rw}x{rh} at {tier:?} came back {w}x{h}, ideal height {ideal}"
            );
        }
    }
}

#[test]
fn preview_size_is_never_zero() {
    for tier in [QualityTier::Low, QualityTier::Medium, QualityTier::High] {
        assert_eq!(preview_target_size((0, 0), tier), (1, 1));
        assert_eq!(preview_target_size((0, 300), tier), (1, 300));
        assert_eq!(preview_target_size((300, 0), tier), (300, 1));
    }
    assert_eq!(preview_target_size((100_000, 1), QualityTier::Low).1, 1);
}

#[test]
fn preview_size_cap_grows_with_the_tier() {
    let low = preview_target_size((3840, 2160), QualityTier::Low);
    let medium = preview_target_size((3840, 2160), QualityTier::Medium);
    let high = preview_target_size((3840, 2160), QualityTier::High);
    assert!(low.0 < medium.0);
    assert!(medium.0 < high.0);
    assert_eq!(high.0, QualityTier::High.max_preview_width().min(3840));
}

fn sun_fixed_live(zoom: f32) -> SceneParams {
    let mut params = SceneParams {
        sun_fixed: true,
        ..SceneParams::default()
    };
    params.camera.zoom = zoom;
    params.time = crate::scene::scene_time::SceneTime::Live;
    params
}

/// One pixel of the turn at the camera's own lens and distance, by the
/// geometry: the point beneath the camera moves `EARTH_TURN` radii a
/// second at `distance - 1` from the eye.
#[test]
fn a_shown_sun_fixed_preview_redraws_once_a_pixel_of_the_turn() {
    let params = sun_fixed_live(crate::scene::camera::distance_to_zoom(8.0));
    let short_edge = 1080.0;
    let focal = short_edge / (2.0 * (params.camera.fov_deg.to_radians() / 2.0).tan());
    let expected = 7.0 / (focal * EARTH_TURN);
    let interval = sky_interval(&params, false, short_edge, true);
    approx::assert_relative_eq!(interval.as_secs_f32(), expected, max_relative = 1e-3);
    assert!(SKY_FLOOR < interval && interval < SKY_INTERVAL);
}

/// A closer camera and a taller preview both move the surface faster
/// across the frame, down to the floor and never below it.
#[test]
fn the_interval_shortens_with_the_zoom_and_the_preview_down_to_the_floor() {
    let far = sky_interval(&sun_fixed_live(0.5), false, 720.0, true);
    let near = sky_interval(&sun_fixed_live(0.3), false, 720.0, true);
    let taller = sky_interval(&sun_fixed_live(0.5), false, 1440.0, true);
    assert!(near < far, "{near:?} against {far:?}");
    assert!(taller < far, "{taller:?} against {far:?}");
    assert_eq!(
        sky_interval(&sun_fixed_live(0.0), false, 2160.0, true),
        SKY_FLOOR
    );
    assert_eq!(
        sky_interval(&sun_fixed_live(1.0), false, 64.0, true),
        SKY_INTERVAL
    );
}

/// Hidden, Earth-fixed, or at an overridden instant, the picture has no
/// reason to be redrawn more often than the Sun and the stars need.
#[test]
fn only_a_shown_sun_fixed_camera_at_live_time_shortens_the_interval() {
    let live = sun_fixed_live(0.0);
    assert!(sky_interval(&live, false, 1080.0, true) < SKY_INTERVAL);
    assert_eq!(sky_interval(&live, false, 1080.0, false), SKY_INTERVAL);
    let earth = SceneParams {
        sun_fixed: false,
        ..live
    };
    assert_eq!(sky_interval(&earth, false, 1080.0, true), SKY_INTERVAL);
    let mut overridden = live;
    overridden.time = crate::scene::scene_time::SceneTime::fixed(time::OffsetDateTime::UNIX_EPOCH);
    assert_eq!(sky_interval(&overridden, false, 1080.0, true), SKY_INTERVAL);
    assert_eq!(
        sky_interval(&live, true, 1080.0, true),
        SKY_INTERVAL,
        "an excursion counts as a fixed time"
    );
    assert_eq!(sky_interval(&live, false, 0.0, true), SKY_INTERVAL);
}
