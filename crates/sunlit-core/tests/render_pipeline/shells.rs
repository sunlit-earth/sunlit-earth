//! The shells over the globe.

use sunlit_core::renderer::Pipelines;
use sunlit_core::renderer::uniforms::Uniforms;

use crate::context::{
    CLEAR_COLOR, RenderContext, count_non_clear_pixels, create_solid_texture,
    default_test_uniforms, draw_mesh, render_ctx, test_bind_group, test_mvp_with_eye,
};

/// Bits 3 and 4 of `Uniforms::flags`, as `render_pass.rs` names them: the
/// shells lit as day, or as night, everywhere.
pub(crate) const FLAG_UNIFORM_DAY: u32 = 8;

const FLAG_UNIFORM_NIGHT: u32 = 16;

/// One of the four shells drawn over the globe.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Shell {
    Cloud,
    Rayleigh,
    NightglowOrange,
    NightglowGreen,
}

impl Shell {
    fn pipeline(self, pipelines: &Pipelines) -> &wgpu::RenderPipeline {
        match self {
            Self::Cloud => &pipelines.cloud,
            Self::Rayleigh => &pipelines.rayleigh,
            Self::NightglowOrange => &pipelines.nightglow_orange,
            Self::NightglowGreen => &pipelines.nightglow_green,
        }
    }
}

/// Draw `shell` alone over the clear color, with a solid white cloud map, and
/// return the RGBA8 pixel data.
fn render_shell(ctx: &RenderContext, shell: Shell, uniforms: &Uniforms, size: u32) -> Vec<u8> {
    let cloud_tex = create_solid_texture(&ctx.device, &ctx.queue, [255, 255, 255, 255]);
    let dummy_cube = &ctx.setup.placeholders.cube;
    let bind_group = test_bind_group(
        ctx,
        &cloud_tex,
        &ctx.setup.sampler,
        [dummy_cube, dummy_cube, dummy_cube],
    );
    render_shell_with(ctx, shell, uniforms, size, &bind_group)
}

/// Draw `shell` alone over the clear color from `bind_group`, and return the
/// RGBA8 pixel data.
pub(crate) fn render_shell_with(
    ctx: &RenderContext,
    shell: Shell,
    uniforms: &Uniforms,
    size: u32,
    bind_group: &wgpu::BindGroup,
) -> Vec<u8> {
    let pipeline = shell.pipeline(&ctx.setup.pipelines);
    draw_mesh(
        ctx,
        pipeline,
        uniforms,
        bind_group,
        CLEAR_COLOR,
        (size, size),
    )
}

#[test]
fn cloud_pipeline_renders_with_alpha() {
    let ctx = render_ctx();
    let size = 64;
    let uniforms = Uniforms {
        terminator_width: 0.15,
        cloud_opacity: 1.0,
        ..default_test_uniforms(size)
    };

    let pixels = render_shell(&ctx, Shell::Cloud, &uniforms, size);
    let visible = count_non_clear_pixels(&pixels);

    assert!(
        visible > 50,
        "Cloud pipeline should render visible pixels, got {visible}"
    );
}

/// The frame size of the shell lighting cases.
const SHELL_SIZE: u32 = 128;

/// Uniforms that put the whole globe in the frame, with every shell's
/// strength up and its rim widened, so each shell draws a hemisphere's worth
/// of pixels rather than a ring a pixel wide at the limb.
fn shell_case_uniforms(sun_dir: [f32; 3], flags: u32) -> Uniforms {
    let eye = glam::Vec3::new(0.0, 0.0, 8.0);
    Uniforms {
        mvp: test_mvp_with_eye(SHELL_SIZE, SHELL_SIZE, eye),
        eye_pos: eye.into(),
        sun_dir,
        flags,
        cloud_opacity: 1.0,
        rayleigh_intensity: 1.0,
        rayleigh_sharpness: 3.0,
        nightglow_intensity: 1.0,
        nightglow_falloff: 1.0,
        nightglow_balance: 0.5,
        ..default_test_uniforms(SHELL_SIZE)
    }
}

/// Mean of the three color channels over the left half of the frame and over
/// the right half. The camera looks down -z with +x to its right, so a Sun
/// along +x lights the right half.
#[allow(clippy::cast_precision_loss)]
fn half_means(pixels: &[u8], size: u32) -> (f64, f64) {
    let mut sums = [0u64; 2];
    for (index, px) in pixels.chunks(4).enumerate() {
        let x = u32::try_from(index).expect("a small frame") % size;
        let half = usize::from(x >= size / 2);
        sums[half] += u64::from(px[0]) + u64::from(px[1]) + u64::from(px[2]);
    }
    let count = f64::from(size / 2 * size * 3);
    (sums[0] as f64 / count, sums[1] as f64 / count)
}

const SUN_RIGHT: [f32; 3] = [1.0, 0.0, 0.0];

const SUN_LEFT: [f32; 3] = [-1.0, 0.0, 0.0];

/// How each shell differs between the hemispheres under the Sun, and what it
/// does in the two even modes.
///
/// In Day and Night the frame may not depend on where the Sun is at all, so
/// moving it to the other side changes no pixel, and the two halves of the
/// frame read alike. Under the Sun the same shell differs between the halves,
/// which is what says the even modes changed something. Day then has to read
/// nearer what the Sun gives the day half than what it gives the night half,
/// and Night the reverse. Not equal to it: the Sun's halves average a ramp
/// across the terminator, and the green nightglow is brightest at midnight,
/// which Night puts everywhere.
#[test]
fn the_even_modes_light_every_shell_the_same_on_both_hemispheres() {
    let ctx = render_ctx();
    for shell in [
        Shell::Cloud,
        Shell::Rayleigh,
        Shell::NightglowOrange,
        Shell::NightglowGreen,
    ] {
        let render = |sun_dir, flags| {
            render_shell(
                &ctx,
                shell,
                &shell_case_uniforms(sun_dir, flags),
                SHELL_SIZE,
            )
        };

        let (night_half, day_half) = half_means(&render(SUN_RIGHT, 0), SHELL_SIZE);
        let contrast = (day_half - night_half).abs();
        println!(
            "{shell:?} under the Sun: {night_half:.2} on the night half, {day_half:.2} on the day half"
        );
        assert!(
            contrast > 2.0,
            "{shell:?} reads {night_half:.2} on the night half and {day_half:.2} on the day \
             half under the Sun, so this case cannot tell the even modes from it"
        );

        let mut even = Vec::new();
        for (flags, mode) in [(FLAG_UNIFORM_DAY, "Day"), (FLAG_UNIFORM_NIGHT, "Night")] {
            let frame = render(SUN_RIGHT, flags);
            assert!(
                frame == render(SUN_LEFT, flags),
                "{shell:?} in {mode} changes when the Sun moves to the other side"
            );
            let (left, right) = half_means(&frame, SHELL_SIZE);
            println!("{shell:?} in {mode}: {left:.2} on the left half, {right:.2} on the right");
            assert!(
                (left - right).abs() < contrast * 0.05,
                "{shell:?} in {mode} reads {left:.2} on one half and {right:.2} on the other"
            );
            even.push(left);
        }

        let (day, night) = (even[0], even[1]);
        assert!(
            (day - day_half).abs() < (day - night_half).abs(),
            "{shell:?} in Day reads {day:.2} on each half, nearer the {night_half:.2} the \
             Sun gives the night half than the {day_half:.2} it gives the day half"
        );
        assert!(
            (night - night_half).abs() < (night - day_half).abs(),
            "{shell:?} in Night reads {night:.2} on each half, nearer the {day_half:.2} the \
             Sun gives the day half than the {night_half:.2} it gives the night half"
        );
    }
}

/// The Rayleigh shell's forward-scattering lobe is a terminator effect, so
/// neither even mode draws it, even where the Sun lighting would.
///
/// The lobe's gate reads the Sun's world direction and its angle reads the
/// Sun's view direction, two uniforms a case can set apart: lighting the
/// whole front of the shell opens the gate over all of it, and a view
/// direction straight ahead puts the lobe's peak in the middle of the frame.
/// Day lights every point as noon, which the gate alone would let through.
#[test]
fn the_even_modes_draw_no_sunrise_lobe() {
    let ctx = render_ctx();
    let render = |flags, glow| {
        let uniforms = Uniforms {
            sun_view_dir: [0.0, 0.0, -1.0],
            atmo_sunrise_glow: glow,
            ..shell_case_uniforms([0.0, 0.0, 1.0], flags)
        };
        render_shell(&ctx, Shell::Rayleigh, &uniforms, SHELL_SIZE)
    };

    let changed = |flags| {
        let without = render(flags, 0.0);
        let with = render(flags, 4.0);
        without
            .iter()
            .zip(&with)
            .filter(|(a, b)| a.abs_diff(**b) > 2)
            .count()
    };

    let under_the_sun = changed(0);
    assert!(
        under_the_sun > 100,
        "the lobe changes only {under_the_sun} channel values under the Sun, so this \
         camera does not show it"
    );
    for (flags, mode) in [(FLAG_UNIFORM_DAY, "Day"), (FLAG_UNIFORM_NIGHT, "Night")] {
        let lobe = changed(flags);
        assert_eq!(lobe, 0, "{mode} draws the lobe into {lobe} channel values");
    }
}
