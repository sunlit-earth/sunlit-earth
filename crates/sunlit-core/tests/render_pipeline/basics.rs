//! The first things a frame of the globe has to get right.

use sunlit_core::renderer::uniforms::Uniforms;

use crate::context::{
    avg_luminance_region, count_non_clear_pixels, default_test_uniforms, render_ctx, render_frame,
};

#[test]
fn sphere_renders_visible_pixels() {
    let ctx = render_ctx();
    let size = 128;

    let white = [255, 255, 255, 255];
    let black = [0, 0, 0, 255];

    let uniforms = default_test_uniforms(size);

    let pixels = render_frame(&ctx, &uniforms, white, black, size, size);
    let visible = count_non_clear_pixels(&pixels);

    assert!(
        visible > 100,
        "Expected many visible (non-clear) pixels, got {visible}"
    );
}

#[test]
fn day_side_brighter_than_night_side() {
    let ctx = render_ctx();
    let size = 128;

    let white = [255, 255, 255, 255];
    let dark_gray = [30, 30, 30, 255];

    // The Sun stands to the right, so the terminator runs down the middle of
    // the frame, which the globe fills.
    let uniforms = Uniforms {
        sun_dir: [1.0, 0.0, 0.0],
        terminator_width: 0.15,
        flags: 1, // diffuse enabled
        ..default_test_uniforms(size)
    };

    let pixels = render_frame(&ctx, &uniforms, white, dark_gray, size, size);
    let column = |x0, x1| avg_luminance_region(&pixels, size, x0, size / 4, x1, 3 * size / 4);
    let night = column(0, size / 8);
    let day = column(size - size / 8, size);

    assert!(
        night > 20.0 && night < 40.0,
        "the night side should show the night texture's 30, got {night:.1}"
    );
    assert!(
        day > 2.0 * night,
        "the day side is drawn at {day:.1} against {night:.1} on the night side"
    );
}

#[test]
fn single_texture_mode_ignores_the_night_side() {
    let ctx = render_ctx();
    let size = 128;

    let red = [255, 0, 0, 255];
    let green = [0, 255, 0, 255];
    let black = [0, 0, 0, 255];

    // A negative terminator width is single-texture mode, where the fragment
    // shader returns before it reaches the night binding.
    let uniforms = default_test_uniforms(size);
    let pixels_green_night = render_frame(&ctx, &uniforms, red, green, size, size);

    let extreme = Uniforms {
        night_gamma: 0.3,
        night_saturation: 0.0,
        ..uniforms
    };
    let pixels_black_night = render_frame(&ctx, &extreme, red, black, size, size);

    assert_eq!(
        pixels_green_night, pixels_black_night,
        "neither the night texture nor its color correction may reach the frame \
         in single-texture mode"
    );
}
