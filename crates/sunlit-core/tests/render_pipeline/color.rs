//! Color correction: gamma, saturation, and the two sides apart.

use sunlit_core::renderer::uniforms::Uniforms;

use crate::context::{
    CLEAR_COLOR, avg_luminance_non_clear, default_test_uniforms, render_ctx, render_frame,
};

#[test]
fn gamma_moves_midtones_in_both_directions() {
    let ctx = render_ctx();
    let size = 128;

    let mid_gray = [128, 128, 128, 255];
    let black = [0, 0, 0, 255];

    let uniforms_base = default_test_uniforms(size);
    let pixels_base = render_frame(&ctx, &uniforms_base, mid_gray, black, size, size);
    let lum_base = avg_luminance_non_clear(&pixels_base);

    let uniforms_bright = Uniforms {
        day_gamma: 2.0,
        ..uniforms_base
    };
    let pixels_bright = render_frame(&ctx, &uniforms_bright, mid_gray, black, size, size);
    let lum_bright = avg_luminance_non_clear(&pixels_bright);

    let uniforms_dark = Uniforms {
        day_gamma: 0.5,
        ..uniforms_base
    };
    let pixels_dark = render_frame(&ctx, &uniforms_dark, mid_gray, black, size, size);
    let lum_dark = avg_luminance_non_clear(&pixels_dark);

    assert!(
        lum_bright > lum_base,
        "Gamma > 1.0 should brighten midtones: gamma_2.0={lum_bright:.1}, gamma_1.0={lum_base:.1}"
    );
    assert!(
        lum_dark < lum_base,
        "Gamma < 1.0 should darken midtones: gamma_0.5={lum_dark:.1}, gamma_1.0={lum_base:.1}"
    );
}

#[test]
fn consecutive_renders_are_identical() {
    let ctx = render_ctx();
    let size = 128;

    let colorful = [200, 100, 50, 255];
    let black = [0, 0, 0, 255];

    let uniforms = default_test_uniforms(size);

    let pixels_a = render_frame(&ctx, &uniforms, colorful, black, size, size);
    let pixels_b = render_frame(&ctx, &uniforms, colorful, black, size, size);

    assert_eq!(
        pixels_a, pixels_b,
        "the same uniforms and the same textures should give the same pixels, \
         which is what every pixel-equality case in this file rests on"
    );
}

#[test]
fn saturation_zero_produces_greyscale() {
    let ctx = render_ctx();
    let size = 128;

    let red = [255, 0, 0, 255];
    let black = [0, 0, 0, 255];

    let uniforms = Uniforms {
        day_saturation: 0.0,
        ..default_test_uniforms(size)
    };

    let pixels = render_frame(&ctx, &uniforms, red, black, size, size);

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let clear_r = (CLEAR_COLOR.r * 255.0) as u8;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let clear_g = (CLEAR_COLOR.g * 255.0) as u8;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let clear_b = (CLEAR_COLOR.b * 255.0) as u8;

    let mut non_grey_count = 0;
    for px in pixels.chunks(4) {
        let dr = px[0].abs_diff(clear_r);
        let dg = px[1].abs_diff(clear_g);
        let db = px[2].abs_diff(clear_b);
        if dr > 1 || dg > 1 || db > 1 {
            let max_ch = px[0].max(px[1]).max(px[2]);
            let min_ch = px[0].min(px[1]).min(px[2]);
            if max_ch - min_ch > 2 {
                non_grey_count += 1;
            }
        }
    }

    assert_eq!(
        non_grey_count, 0,
        "Saturation 0.0 should produce greyscale: found {non_grey_count} non-grey pixels"
    );
}

#[test]
fn saturation_above_one_increases_chroma() {
    let ctx = render_ctx();
    let size = 128;

    let colorful = [200, 100, 50, 255];
    let black = [0, 0, 0, 255];

    let uniforms_base = default_test_uniforms(size);
    let pixels_base = render_frame(&ctx, &uniforms_base, colorful, black, size, size);

    let uniforms_saturated = Uniforms {
        day_saturation: 2.0,
        ..uniforms_base
    };
    let pixels_saturated = render_frame(&ctx, &uniforms_saturated, colorful, black, size, size);

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let clear_r = (CLEAR_COLOR.r * 255.0) as u8;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let clear_g = (CLEAR_COLOR.g * 255.0) as u8;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let clear_b = (CLEAR_COLOR.b * 255.0) as u8;

    let avg_chroma = |pixels: &[u8]| -> f64 {
        let mut sum = 0.0_f64;
        let mut count = 0u64;
        for px in pixels.chunks(4) {
            let dr = px[0].abs_diff(clear_r);
            let dg = px[1].abs_diff(clear_g);
            let db = px[2].abs_diff(clear_b);
            if dr > 1 || dg > 1 || db > 1 {
                let max_ch = px[0].max(px[1]).max(px[2]);
                let min_ch = px[0].min(px[1]).min(px[2]);
                sum += f64::from(max_ch - min_ch);
                count += 1;
            }
        }
        if count == 0 {
            return 0.0;
        }
        #[allow(clippy::cast_precision_loss)]
        {
            sum / count as f64
        }
    };

    let chroma_base = avg_chroma(&pixels_base);
    let chroma_saturated = avg_chroma(&pixels_saturated);

    assert!(
        chroma_saturated > chroma_base,
        "Saturation > 1.0 should increase chroma: sat_2.0={chroma_saturated:.1}, sat_1.0={chroma_base:.1}"
    );
}

#[test]
fn day_and_night_corrections_independent() {
    let ctx = render_ctx();
    let size = 128;

    // Use mid-tones so gamma correction produces a visible difference
    // (pure white and pure black are fixed points of pow)
    let mid_gray = [128, 128, 128, 255];
    let dark_gray = [64, 64, 64, 255];

    let uniforms_day_bright = Uniforms {
        terminator_width: 0.15,
        flags: 1,
        day_gamma: 2.0,
        ..default_test_uniforms(size)
    };
    let pixels_day_bright =
        render_frame(&ctx, &uniforms_day_bright, mid_gray, dark_gray, size, size);

    let uniforms_night_bright = Uniforms {
        day_gamma: 1.0,
        night_gamma: 2.0,
        ..uniforms_day_bright
    };
    let pixels_night_bright = render_frame(
        &ctx,
        &uniforms_night_bright,
        mid_gray,
        dark_gray,
        size,
        size,
    );

    assert_ne!(
        pixels_day_bright, pixels_night_bright,
        "Day and night corrections should produce different output when targeting different textures"
    );
}
