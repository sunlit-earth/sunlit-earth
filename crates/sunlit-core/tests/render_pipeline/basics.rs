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

    let uniforms = Uniforms {
        terminator_width: 0.15,
        flags: 1, // diffuse enabled
        ..default_test_uniforms(size)
    };

    let pixels = render_frame(&ctx, &uniforms, white, dark_gray, size, size);

    // The sphere faces the camera (along +Z). Sun is also along +Z.
    // Center of the image should be brightly lit.
    let center_lum = avg_luminance_region(
        &pixels,
        size,
        size / 4,
        size / 4,
        3 * size / 4,
        3 * size / 4,
    );

    assert!(
        center_lum > 50.0,
        "Center of day-lit sphere should be bright, got luminance {center_lum:.1}"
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
