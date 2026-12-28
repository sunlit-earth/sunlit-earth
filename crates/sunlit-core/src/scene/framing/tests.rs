use approx::assert_relative_eq;

use super::*;
use crate::params::SceneParams;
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

/// Two 1920x1080 monitors side by side, the left one primary.
fn side_by_side() -> Vec<Monitor> {
    vec![
        monitor("DP-1", 0, 0, 1920, 1080, true),
        monitor("DP-2", 1920, 0, 1920, 1080, false),
    ]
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
fn a_landscape_output_keeps_the_earth_lens_it_was_given() {
    for (width, height) in [(1920, 1080), (3440, 1440), (1024, 768), (1080, 1080)] {
        let framing = screen_framing(settings(), width, height);
        assert_relative_eq!(framing.camera_fov, settings().camera_fov, epsilon = 1e-4);
        assert!(!framing.clamped(), "{width}x{height}: {framing:?}");
    }
}

#[test]
fn a_portrait_output_gets_the_horizontal_extent_the_vertical_one_has_at_square() {
    let portrait = screen_framing(settings(), 1080, 1920);
    let square = screen_framing(settings(), 1080, 1080);
    let half = |fov: f32| (fov.to_radians() * 0.5).tan();
    let aspect = 1080.0 / 1920.0;
    assert_relative_eq!(
        half(portrait.camera_fov) * aspect,
        half(square.camera_fov),
        max_relative = 1e-5
    );
    assert!(
        portrait.camera_fov > settings().camera_fov,
        "containing a portrait screen widens the lens"
    );
}

#[test]
fn the_contain_rule_is_monotonic_in_the_lens_it_is_given() {
    let lens = |camera_fov| {
        screen_framing(
            Framing {
                camera_fov,
                ..settings()
            },
            1080,
            1920,
        )
        .camera_fov
    };
    assert!(lens(15.0) < lens(40.0));
    // A degenerate output is left alone rather than divided by zero.
    assert_relative_eq!(screen_framing(settings(), 0, 1080).camera_fov, 20.0);
    assert_relative_eq!(screen_framing(settings(), 1080, 0).camera_fov, 20.0);
}

/// The preview's short edge: the anchor screen's rectangle as tall as the
/// frame, whatever shape the panel is.
#[test]
fn the_previews_short_edge_puts_the_screen_at_the_frames_height() {
    // A landscape screen: the frame's height, in a wide panel and a narrow
    // one alike.
    assert_relative_eq!(preview_short_edge(600, Some((2560, 1440))), 600.0);
    // A portrait screen: its rectangle is the frame's height tall, so its
    // width, the short edge, is the height times its aspect ratio.
    assert_relative_eq!(
        preview_short_edge(600, Some((1080, 1920))),
        600.0 * 1080.0 / 1920.0
    );
    assert_relative_eq!(preview_short_edge(600, None), 600.0);
    assert_relative_eq!(preview_short_edge(600, Some((0, 1080))), 600.0);
}

/// Where the globe's center lands and how large it is, and where one sky
/// direction lands, measured from the output's center in units of its
/// short edge.
fn positions_in_short_edges(
    settings: Framing,
    yaw_deg: f32,
    direction: glam::Vec3,
    width: u32,
    height: u32,
    short_edge: f32,
) -> [f32; 5] {
    use crate::scene::camera::{CameraParams, OrbitalCamera};
    use crate::scene::sky_lens::{globe_screen_circle, sky_lens_disc};

    let framing = output_framing(settings, width, height, short_edge);
    assert!(!framing.clamped(), "{width}x{height} on {short_edge}");
    let mut params = SceneParams::default();
    params.camera = CameraParams {
        yaw_deg,
        ..params.camera
    };
    let output = framing.applied_to(&params);
    let camera = OrbitalCamera::from_params(&output.camera);
    let viewport = glam::Vec2::new(width as f32, height as f32);
    let center = viewport * 0.5;
    let globe = globe_screen_circle(
        camera.mvp_matrix(viewport.x / viewport.y),
        camera.distance,
        1.0,
        camera.fov_deg,
        viewport,
    );
    let sky = sky_lens_disc(
        direction,
        0.0,
        output.sky_fov,
        glam::Vec2::new(-output.camera.offset_x, -output.camera.offset_y),
        viewport,
    )
    .expect("a direction in front of the lens has an image");
    let globe_at = (globe.center - center) / short_edge;
    let sky_at = (sky.center - center) / short_edge;
    [
        globe_at.x,
        globe_at.y,
        globe.radius / short_edge,
        sky_at.x,
        sky_at.y,
    ]
}

proptest::proptest! {
    /// Success criterion 1: any two outputs, the preview at any panel size
    /// for any screen, a screen or an export of any size, put a sky
    /// direction and the globe at the same place relative to their
    /// centers in units of their short edges.
    #[test]
    fn every_output_is_the_same_picture_in_short_edges(
        screen_height in 600_u32..2400,
        screen_eighths in 4_u32..24,
        panel_height in 200_u32..1500,
        panel_eighths in 2_u32..32,
        export_height in 100_u32..2000,
        export_eighths in 2_u32..32,
        sky_fov in 30.0_f32..120.0,
        camera_fov in 10.0_f32..60.0,
        offset_x in -1.0_f32..1.0,
        offset_y in -1.0_f32..1.0,
        yaw_deg in -20.0_f32..20.0,
        azimuth in 0.0_f32..std::f32::consts::TAU,
        off_axis in 0.0_f32..0.4,
    ) {
        // Widths in eighths of the height: screens from 1:2 to 3:1, panels
        // and exports from 1:4 to 4:1, which keeps every lens in range.
        let screen_width = screen_height * screen_eighths / 8;
        let panel_width = panel_height * panel_eighths / 8;
        let export_width = export_height * export_eighths / 8;
        let settings = Framing { camera_fov, sky_fov, offset_x, offset_y };
        let direction = glam::Vec3::new(
            off_axis.sin() * azimuth.cos(),
            off_axis.sin() * azimuth.sin(),
            -off_axis.cos(),
        );
        let place = |width: u32, height: u32, short_edge: f32| {
            positions_in_short_edges(settings, yaw_deg, direction, width, height, short_edge)
        };
        let screen = place(screen_width, screen_height, screen_width.min(screen_height) as f32);
        let export = place(export_width, export_height, export_width.min(export_height) as f32);
        let preview = place(
            panel_width,
            panel_height,
            preview_short_edge(panel_height, Some((screen_width, screen_height))),
        );
        for (index, ((screen, export), preview)) in
            screen.iter().zip(&export).zip(&preview).enumerate()
        {
            proptest::prop_assert!((screen - export).abs() < 1e-3, "{index}: {screen} {export}");
            proptest::prop_assert!((screen - preview).abs() < 1e-3, "{index}: {screen} {preview}");
        }
    }
}

#[test]
fn a_pan_moves_the_scene_by_the_same_share_of_the_short_edge_everywhere() {
    let direction = glam::Vec3::new(0.2, -0.1, -0.97).normalize();
    let panned = Framing {
        offset_x: 0.6,
        offset_y: -0.3,
        ..settings()
    };
    for (width, height, short_edge) in [
        (1920, 1080, 1080.0),
        (1080, 1920, 1080.0),
        (3440, 1440, 1440.0),
        (400, 900, 900.0),
    ] {
        let still = positions_in_short_edges(settings(), 0.0, direction, width, height, short_edge);
        let moved = positions_in_short_edges(panned, 0.0, direction, width, height, short_edge);
        // NDC y runs up and pixel y down, and the pan moves the scene the
        // other way from its sign, as `mvp_matrix` applies it.
        for (still, moved, shift) in [
            (still[0], moved[0], -0.3),
            (still[1], moved[1], -0.15),
            (still[3], moved[3], -0.3),
            (still[4], moved[4], -0.15),
        ] {
            assert_relative_eq!(moved - still, shift, epsilon = 1e-4);
        }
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

/// The invariant that gives the span mode its meaning.
///
/// Asserted through the pixel scale each lens produces rather than through
/// the angles, because the angles are only equal in the degenerate case and
/// the scales are what the identity is actually about.
#[test]
fn the_anchors_framing_survives_being_put_on_a_canvas() {
    let monitors = side_by_side();
    let canvas = bounds_of(&monitors).unwrap();
    let anchor = monitors[0].rect();
    let own = screen_framing(settings(), anchor.width, anchor.height);
    // The Earth lens and the principal point. The sky lens has its own
    // case below, because the two are anchored to different axes and a
    // canvas that is wider rather than taller moves only one of them.
    let derived = canvas_framing(settings(), anchor, canvas);

    let camera_scale = |fov: f32, height: u32| height as f32 / (fov.to_radians() * 0.5).tan();
    assert_relative_eq!(
        camera_scale(derived.camera_fov, canvas.height),
        camera_scale(own.camera_fov, anchor.height),
        max_relative = 1e-5
    );
    // These two screens are the same height, so the canvas height cancels
    // and the identity above reduces to the lens being left alone outright.
    assert_relative_eq!(derived.camera_fov, own.camera_fov);

    // The anchor's center lands where its crop's center is.
    assert_relative_eq!(derived.offset_x, 0.5, epsilon = 1e-6);
    assert_relative_eq!(derived.offset_y, 0.0, epsilon = 1e-6);
}

/// The pixels the anchor's own render puts in one unit of lens radius.
fn sky_scale(fov: f32, width: u32) -> f32 {
    width as f32 / (fov.to_radians() * 0.25).tan()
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
fn a_span_of_ordinary_screens_keeps_the_sky_scale_too() {
    // Every width a desk holds, two screens to six. The canvas's pixels per
    // unit of lens radius equal the anchor's, which is the half of the span
    // identity the sky lens owns.
    for screens in 2..=6_i32 {
        let monitors: Vec<Monitor> = (0..screens)
            .map(|i| monitor(&format!("DP-{i}"), i * 1920, 0, 1920, 1080, i == 0))
            .collect();
        let canvas = bounds_of(&monitors).unwrap();
        let derived = canvas_framing(settings(), monitors[0].rect(), canvas);
        assert!(!derived.sky_clamped, "{screens} screens: {derived:?}");
        assert_relative_eq!(
            sky_scale(derived.sky_fov, canvas.width),
            sky_scale(anchor_sky(), monitors[0].width),
            max_relative = 1e-5
        );
        assert!(
            derived.sky_fov > 180.0,
            "a canvas {screens} times the anchor's width needs a sky past the \
             slider's own maximum, and this one derived {}",
            derived.sky_fov
        );
    }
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

#[test]
fn a_taller_canvas_widens_the_earth_lens() {
    let monitors = vec![
        monitor("DP-1", 0, 0, 1920, 1080, true),
        monitor("DP-2", 1920, 0, 1920, 2160, false),
    ];
    let canvas = bounds_of(&monitors).unwrap();
    let derived = canvas_framing(settings(), monitors[0].rect(), canvas);
    let scale = |fov: f32, height: u32| height as f32 / (fov.to_radians() * 0.5).tan();
    assert_relative_eq!(
        scale(derived.camera_fov, canvas.height),
        scale(settings().camera_fov, 1080),
        max_relative = 1e-5
    );
}

#[test]
fn the_users_own_pan_survives_the_canvas() {
    let monitors = side_by_side();
    let canvas = bounds_of(&monitors).unwrap();
    let panned = Framing {
        offset_x: 0.4,
        offset_y: -0.2,
        ..settings()
    };
    let own = screen_framing(panned, 1920, 1080);
    let derived = canvas_framing(panned, monitors[1].rect(), canvas);
    // The anchor here is the right-hand screen, whose center sits at NDC
    // +0.5, and its own pan is carried in at the ratio of the two widths.
    assert_relative_eq!(derived.offset_x, -0.5 + own.offset_x * 0.5, epsilon = 1e-6);
    assert_relative_eq!(derived.offset_y, own.offset_y, epsilon = 1e-6);
}

#[test]
fn a_span_over_one_monitor_is_that_monitors_own_framing() {
    let monitors = vec![monitor("DP-1", 0, 0, 2560, 1440, true)];
    let canvas = bounds_of(&monitors).unwrap();
    let own = screen_framing(settings(), 2560, 1440);
    let derived = canvas_framing(settings(), monitors[0].rect(), canvas);
    assert_relative_eq!(derived.camera_fov, own.camera_fov);
    assert_relative_eq!(derived.sky_fov, own.sky_fov);
    assert_relative_eq!(derived.offset_x, 0.0, epsilon = 1e-6);
    assert_relative_eq!(derived.offset_y, 0.0, epsilon = 1e-6);
}
