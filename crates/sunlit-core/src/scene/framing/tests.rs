use super::*;
use approx::assert_relative_eq;
use sunlit_platform::display::Monitor;
use sunlit_platform::display::layout::bounds_of;

fn monitor(id: &str, x: i32, y: i32, width: u32, height: u32, primary: bool) -> Monitor {
    Monitor {
        id: id.to_owned(),
        label: id.to_owned(),
        x,
        y,
        width,
        height,
        primary,
    }
}

fn settings() -> Framing {
    Framing {
        camera_fov: 20.0,
        sky_fov: 86.0,
        offset_x: 0.0,
        offset_y: 0.0,
    }
}

#[test]
fn a_lens_the_output_cannot_take_says_it_was_clamped() {
    // The Earth lens: a setting at the slider's top on a strongly portrait
    // output.
    let tall = screen_framing(
        Framing {
            camera_fov: crate::scene::camera::CAMERA_FOV_MAX,
            ..settings()
        },
        100,
        2000,
    );
    assert!(tall.camera_clamped && !tall.sky_clamped, "{tall:?}");
    assert_relative_eq!(tall.camera_fov, CAMERA_FOV_OUTPUT_MAX);

    // The sky lens, at both ends: an output far wider than its short edge,
    // and one far narrower.
    let wide = output_framing(settings(), 20_000, 1000, 1000.0);
    assert!(wide.sky_clamped && !wide.camera_clamped, "{wide:?}");
    assert_relative_eq!(wide.sky_fov, SKY_FOV_MAX);
    let narrow = output_framing(settings(), 2, 1000, 1000.0);
    assert!(narrow.sky_clamped, "{narrow:?}");
    assert_relative_eq!(narrow.sky_fov, SKY_FOV_MIN);

    assert!(!screen_framing(settings(), 1920, 1080).clamped());
}

/// The horizontal sky a 1920x1080 anchor draws at these cases' settings.
fn anchor_sky() -> f32 {
    screen_framing(settings(), 1920, 1080).sky_fov
}

/// How many times the anchor's width a canvas has to be before the sky
/// saturates, at the framing these cases use.
fn widths_the_sky_reaches() -> f32 {
    (SKY_FOV_MAX.to_radians() * 0.25).tan() / (anchor_sky().to_radians() * 0.25).tan()
}

#[test]
#[expect(
    clippy::cast_possible_truncation,
    reason = "a screen count a ceil already made whole"
)]
fn a_canvas_wider_than_the_sky_reaches_says_the_sky_was_clamped() {
    // One screen beyond the reach, which at the default sky is a wall of
    // twelve. Nobody has this layout; what the case is for is that the
    // derivation reports the one number it could not honor instead of
    // handing back a crop that no longer matches.
    let screens = widths_the_sky_reaches().ceil() as i32 + 1;
    let monitors: Vec<Monitor> = (0..screens)
        .map(|i| monitor(&format!("DP-{i}"), i * 1920, 0, 1920, 1080, i == 0))
        .collect();
    let canvas = bounds_of(&monitors).unwrap();
    let derived = canvas_framing(settings(), monitors[0].rect(), canvas);
    assert!(derived.sky_clamped, "{screens} screens: {derived:?}");
    assert_relative_eq!(derived.sky_fov, SKY_FOV_MAX);
}
