//! The glint, the Fresnel shift and the sea ice, by day and by night.

use sunlit_core::renderer::uniforms::Uniforms;

use crate::context::{
    RenderContext, avg_luminance_non_clear, close, default_test_uniforms, looking_along,
    normal_under_pixel, render_ctx, render_frame, test_mvp_with_eye,
};

#[test]
fn the_water_effects_are_inert_while_their_gates_are_zero() {
    let ctx = render_ctx();
    let size = 128;

    // All-water texture (alpha=128): RGB can be ocean-like
    let water = [10, 30, 60, 128];
    let night = [5, 5, 10, 128];

    // Both gates are zero here, so neither the glint's exponent nor the
    // diffuse shift's Fresnel exponent may reach the frame.
    let closed = Uniforms {
        terminator_width: 0.15,
        flags: 1,
        ..default_test_uniforms(size)
    };
    let varied = Uniforms {
        spec_shininess: 8.0,
        fresnel_exp: 1.0,
        ..closed
    };
    let pixels_closed = render_frame(&ctx, &closed, water, night, size, size);
    let pixels_varied = render_frame(&ctx, &varied, water, night, size, size);
    assert_eq!(
        pixels_closed, pixels_varied,
        "spec_intensity and fresnel_mix at zero should skip both blocks, \
         so the parameters they read cannot change a pixel"
    );

    // The same two parameters through open gates, so the equality above is a
    // property of the gates rather than of parameters nothing reads.
    let open = Uniforms {
        spec_intensity: 0.5,
        fresnel_mix: 0.5,
        ..varied
    };
    let pixels_open = render_frame(&ctx, &open, water, night, size, size);
    assert_ne!(
        pixels_closed, pixels_open,
        "opening both gates should change the frame"
    );
}

/// The frame a sea ice case draws, looking down at `latitude` with the Sun
/// behind the camera, so its glint is centered there, without the water
/// effects and with them.
pub(crate) fn water_effects_at(latitude: f32, size: u32) -> (Uniforms, Uniforms) {
    let phi = latitude.to_radians();
    let axis = glam::Vec3::new(0.0, phi.sin(), phi.cos());
    let matte = Uniforms {
        terminator_width: 0.15,
        flags: 1,
        sun_dir: axis.into(),
        ..looking_along(size, axis)
    };
    let wet = Uniforms {
        spec_intensity: 0.5,
        spec_shininess: 8.0,
        fresnel_mix: 0.5,
        fresnel_exp: 1.0,
        ..matte
    };
    (matte, wet)
}

/// The RGB of the pixels of a square frame drawn with `uniforms` whose surface
/// lies at a latitude `keep` accepts, in degrees either side of the equator.
pub(crate) fn pixels_at_latitudes(
    frame: &[u8],
    uniforms: &Uniforms,
    size: u32,
    keep: impl Fn(f64) -> bool,
) -> Vec<[u8; 3]> {
    pixels_where(frame, uniforms, size, |n| keep(latitude_of(n)))
}

/// The latitude of the surface under the unit normal `n`, in degrees either
/// side of the equator.
fn latitude_of(n: glam::DVec3) -> f64 {
    n.y.clamp(-1.0, 1.0).asin().to_degrees().abs()
}

/// Poleward of the shader's ice gate by a degree. The shader reads the
/// latitude off the test sphere's flat triangles, which puts a pixel a fraction
/// of a degree from where the sphere under it lies, so a cut on the gate's
/// own edge leaves pixels inside its ramp.
pub(crate) fn poleward_of_the_gate(latitude: f64) -> bool {
    latitude >= 36.0
}

/// Equatorward of the shader's ice gate by a degree, as
/// [`poleward_of_the_gate`] is poleward of it.
pub(crate) fn equatorward_of_the_gate(latitude: f64) -> bool {
    latitude <= 29.0
}

/// The RGB of the pixels of a square frame drawn with `uniforms` whose surface
/// normal `keep` accepts.
pub(crate) fn pixels_where(
    frame: &[u8],
    uniforms: &Uniforms,
    size: u32,
    keep: impl Fn(glam::DVec3) -> bool,
) -> Vec<[u8; 3]> {
    let inverse = glam::Mat4::from_cols_array(&uniforms.mvp)
        .as_dmat4()
        .inverse();
    let mut kept = Vec::new();
    for y in 0..size {
        for x in 0..size {
            let Some(n) = normal_under_pixel(inverse, size, x, y) else {
                continue;
            };
            if keep(n) {
                let at = ((y * size + x) * 4) as usize;
                kept.push([frame[at], frame[at + 1], frame[at + 2]]);
            }
        }
    }
    kept
}

/// Sea ice the bake composited over open water takes neither the glint nor
/// the Fresnel shift, from the brightest winter pack down to a texel at the
/// darkest fully covered ice, while the fill beside it keeps both. Held
/// poleward of the caps' reach, over a frame centered at 60 degrees.
#[test]
fn sea_ice_over_open_water_takes_no_glint_and_no_fresnel_shift() {
    let ctx = render_ctx();
    let size = 128;
    let night = [5, 5, 10, 128];
    let (matte, wet) = water_effects_at(60.0, size);
    let poleward = |day: [u8; 4], uniforms: &Uniforms| {
        let frame = render_frame(&ctx, uniforms, day, night, size, size);
        pixels_at_latitudes(&frame, uniforms, size, poleward_of_the_gate)
    };
    for ice in [[240, 243, 247, 128], [80, 80, 80, 128]] {
        let seen = poleward(ice, &matte);
        assert!(seen.len() > 1_000, "{} pixels poleward of 36", seen.len());
        assert_eq!(
            seen,
            poleward(ice, &wet),
            "ice {ice:?} over open water should draw as if the water effects were off"
        );
    }
    let fill = [10, 30, 60, 128];
    assert_ne!(
        poleward(fill, &matte),
        poleward(fill, &wet),
        "the open water's fill should keep its glint and its shift"
    );
}

/// Equatorward of the caps there is no sea ice, so a bright texel over water
/// is a coast's land and its share of water keeps the glint and the Fresnel
/// shift: a light sand half over water, in a frame centered on the equator.
#[test]
fn a_bright_coast_texel_equatorward_of_the_caps_keeps_its_glint() {
    let ctx = render_ctx();
    let size = 128;
    let night = [5, 5, 10, 128];
    let (matte, wet) = water_effects_at(0.0, size);
    let sand_half_water = [200, 180, 140, 191];
    let equatorward = |uniforms: &Uniforms| {
        let frame = render_frame(&ctx, uniforms, sand_half_water, night, size, size);
        pixels_at_latitudes(&frame, uniforms, size, equatorward_of_the_gate)
    };
    let (dry, glinting) = (equatorward(&matte), equatorward(&wet));
    assert!(dry.len() > 1_000, "{} pixels equatorward of 29", dry.len());
    let brighter = dry
        .iter()
        .zip(&glinting)
        .filter(|(d, g)| g.iter().zip(d.iter()).all(|(g, d)| g > d))
        .count();
    assert!(
        brighter > dry.len() / 4,
        "only {brighter} of {} pixels equatorward of 29 degrees glint over a bright \
         coast texel's water",
        dry.len()
    );
}

/// The night's open water, the flat fill the Black Marble draws every sea in.
pub(crate) const NIGHT_FILL: [u8; 4] = [5, 5, 15, 255];

/// The frame a night ice case draws: looking down at `latitude` with the Sun
/// behind the globe, so all but a rim at the limb is night, and the night
/// pack's ocean color the fill.
pub(crate) fn night_side_at(latitude: f32, size: u32) -> Uniforms {
    let phi = latitude.to_radians();
    let axis = glam::Vec3::new(0.0, phi.sin(), phi.cos());
    Uniforms {
        terminator_width: 0.15,
        flags: 1,
        sun_dir: (-axis).into(),
        night_ocean: u32::from_le_bytes(NIGHT_FILL),
        ..looking_along(size, axis)
    }
}

/// The RGB of the pixels of a night ice frame past the terminator's ramp,
/// where nothing of the day is mixed in, at a latitude `keep` accepts.
fn night_pixels(
    frame: &[u8],
    uniforms: &Uniforms,
    size: u32,
    keep: impl Fn(f64) -> bool,
) -> Vec<[u8; 3]> {
    let sun = glam::Vec3::from(uniforms.sun_dir).as_dvec3();
    pixels_where(frame, uniforms, size, |n| {
        n.dot(sun) < -0.2 && keep(latitude_of(n))
    })
}

/// The night side of a frame drawn from `day` and `night` at `latitude`, held
/// to one color, which the cubes of one color draw everywhere `keep` accepts.
pub(crate) fn night_color(
    ctx: &RenderContext,
    latitude: f32,
    day: [u8; 4],
    night: [u8; 4],
    keep: impl Fn(f64) -> bool,
) -> [u8; 3] {
    night_color_shifted(ctx, latitude, day, night, keep, [0.0; 3])
}

/// [`night_color`] with the night's ocean color moved by `shift`.
pub(crate) fn night_color_shifted(
    ctx: &RenderContext,
    latitude: f32,
    day: [u8; 4],
    night: [u8; 4],
    keep: impl Fn(f64) -> bool,
    shift: [f32; 3],
) -> [u8; 3] {
    let size = 128;
    let uniforms = Uniforms {
        night_ocean_shift: shift,
        ..night_side_at(latitude, size)
    };
    let frame = render_frame(ctx, &uniforms, day, night, size, size);
    let seen = night_pixels(&frame, &uniforms, size, keep);
    assert!(seen.len() > 1_000, "{} night pixels", seen.len());
    let first = seen[0];
    assert!(
        seen.iter().all(|&p| close(p, first, 1)),
        "the night side of {day:?} over {night:?} at {latitude} degrees is not one color"
    );
    first
}

pub(crate) fn rgb(color: [u8; 4]) -> [u8; 3] {
    [color[0], color[1], color[2]]
}

/// Sea ice over open water is drawn on the night side, where the Black
/// Marble's sea is the fill whether it is frozen or not: the winter pack
/// brighter and bluer than the fill, and ice of half its luminance by day half
/// as bright by night. Held poleward of the caps' reach, at 60 degrees.
#[test]
fn sea_ice_on_the_night_side_is_drawn_by_its_day_luminance() {
    let ctx = render_ctx();
    let poleward = poleward_of_the_gate;
    let pack = night_color(&ctx, 60.0, [240, 243, 247, 128], NIGHT_FILL, poleward);
    let fill = rgb(NIGHT_FILL);
    assert!(
        pack.iter().zip(fill).all(|(&p, f)| p >= f + 20) && pack[2] > pack[0].max(pack[1]),
        "the winter pack draws {pack:?} by night over a fill of {fill:?}"
    );
    let half = night_color(&ctx, 60.0, [120, 122, 124, 128], NIGHT_FILL, poleward);
    assert!(
        half.iter()
            .zip(pack)
            .all(|(&h, p)| (f64::from(h) - f64::from(p) / 2.0).abs() <= 1.5),
        "ice of half the pack's luminance draws {half:?} by night, the pack {pack:?}"
    );
}

/// Open water's fill by day keeps the night's fill by night, poleward of the
/// caps' reach as everywhere else.
#[test]
fn open_water_on_the_night_side_keeps_the_night_fill() {
    let ctx = render_ctx();
    let drawn = night_color(
        &ctx,
        60.0,
        [10, 30, 60, 128],
        NIGHT_FILL,
        poleward_of_the_gate,
    );
    assert!(
        close(drawn, rgb(NIGHT_FILL), 1),
        "open water draws {drawn:?} by night"
    );
}

/// Equatorward of the caps a bright texel over water is a coast's land, so
/// the night keeps its own texel there: a light sand half over water, in a
/// frame centered on the equator.
#[test]
fn a_bright_coast_texel_equatorward_of_the_caps_keeps_its_night() {
    let ctx = render_ctx();
    let drawn = night_color(
        &ctx,
        0.0,
        [200, 180, 140, 191],
        NIGHT_FILL,
        equatorward_of_the_gate,
    );
    assert!(
        close(drawn, rgb(NIGHT_FILL), 1),
        "a bright coast texel equatorward of 29 degrees draws {drawn:?} by night"
    );
}

/// A texel half over water takes the ice in its water's share: the winter
/// pack half over water draws halfway between the night's fill and the pack.
#[test]
fn a_half_water_texel_takes_the_night_ice_by_its_share() {
    let ctx = render_ctx();
    let poleward = poleward_of_the_gate;
    let pack = night_color(&ctx, 60.0, [240, 243, 247, 128], NIGHT_FILL, poleward);
    let coast = night_color(&ctx, 60.0, [240, 243, 247, 191], NIGHT_FILL, poleward);
    assert!(
        !close(pack, rgb(NIGHT_FILL), 20),
        "the winter pack draws {pack:?} by night, as the fill"
    );
    assert!(
        coast
            .iter()
            .zip(pack)
            .zip(rgb(NIGHT_FILL))
            .all(
                |((&c, p), f)| (f64::from(c) - f64::midpoint(f64::from(p), f64::from(f))).abs()
                    <= 1.5
            ),
        "the pack half over water draws {coast:?} by night, over full water {pack:?}"
    );
}

/// The night's lights keep their color where the ice comes: at a coast half
/// over water, where they are the land's, and at sea, where the water is not
/// the fill.
#[test]
fn the_nights_lights_keep_their_color_over_sea_ice() {
    let ctx = render_ctx();
    let lights = [200, 160, 100, 255];
    for day in [[240, 243, 247, 191], [240, 243, 247, 128]] {
        let drawn = night_color(&ctx, 60.0, day, lights, poleward_of_the_gate);
        assert!(
            close(drawn, rgb(lights), 1),
            "lights of {lights:?} over ice {day:?} draw {drawn:?}"
        );
    }
}

#[test]
fn fresnel_specular_brighter_at_grazing() {
    let ctx = render_ctx();
    let size = 128;

    let water = [10, 30, 60, 128];
    let night = [5, 5, 10, 128];

    // The brightest pixel the glint adds, which is the highlight itself: the
    // two cameras see different amounts of the night side, so an average over
    // the frame would compare how much ocean is lit rather than how bright the
    // reflection is. An intensity of 0.1 keeps both highlights under the clip.
    let peak_glint = |eye: glam::Vec3| {
        let dark = Uniforms {
            mvp: test_mvp_with_eye(size, size, eye),
            terminator_width: 0.15,
            flags: 1,
            eye_pos: eye.into(),
            ..default_test_uniforms(size)
        };
        let lit = Uniforms {
            spec_intensity: 0.1,
            ..dark
        };
        let pixels_dark = render_frame(&ctx, &dark, water, night, size, size);
        let pixels_lit = render_frame(&ctx, &lit, water, night, size, size);
        let luminance = |px: &[u8]| {
            0.2126 * f64::from(px[0]) + 0.7152 * f64::from(px[1]) + 0.0722 * f64::from(px[2])
        };
        pixels_dark
            .chunks(4)
            .zip(pixels_lit.chunks(4))
            .map(|(before, after)| luminance(after) - luminance(before))
            .fold(f64::MIN, f64::max)
    };

    // Head-on the reflection sits where the water faces the camera and the
    // Schlick term is at its 0.02 floor. Swing the camera past the terminator
    // and the same highlight lands on water that turns away, where the term is
    // several times larger. Both cameras sit far enough back for the whole
    // globe to be in frame, because the grazing highlight is near the limb.
    let eye_at = |degrees: f32| {
        let angle = degrees.to_radians();
        glam::Vec3::new(12.0 * angle.sin(), 0.0, 12.0 * angle.cos())
    };
    let head_on = peak_glint(eye_at(0.0));
    let grazing = peak_glint(eye_at(140.0));

    assert!(
        grazing > head_on,
        "the highlight should be brighter where the water grazes the camera \
         ({grazing:.1}) than where it faces it ({head_on:.1})"
    );
}

#[test]
fn fresnel_diffuse_shift_brightens_grazing_water() {
    let ctx = render_ctx();
    let size = 128;

    let water = [10, 30, 60, 128];
    let night = [5, 5, 10, 128];

    let uniforms_no_shift = Uniforms {
        terminator_width: 0.15,
        flags: 1,
        ..default_test_uniforms(size)
    };
    let pixels_no_shift = render_frame(&ctx, &uniforms_no_shift, water, night, size, size);
    let lum_no_shift = avg_luminance_non_clear(&pixels_no_shift);

    // With Fresnel diffuse shift (the sky color is brighter than the ocean)
    let uniforms_with_shift = Uniforms {
        fresnel_mix: 0.5,
        ..uniforms_no_shift
    };
    let pixels_with_shift = render_frame(&ctx, &uniforms_with_shift, water, night, size, size);
    let lum_with_shift = avg_luminance_non_clear(&pixels_with_shift);

    // The diffuse color shift mixes toward a brighter sky color,
    // so the average luminance should increase.
    assert!(
        lum_with_shift > lum_no_shift,
        "Fresnel diffuse shift should brighten water: with_shift={lum_with_shift:.1}, \
         no_shift={lum_no_shift:.1}"
    );
}

#[test]
fn fresnel_diffuse_shift_absent_on_land() {
    let ctx = render_ctx();
    let size = 128;

    // All-land texture (alpha=255)
    let land = [50, 120, 50, 255];
    let night = [5, 5, 10, 255];

    // Without Fresnel diffuse shift
    let uniforms_base = Uniforms {
        terminator_width: 0.15,
        flags: 1,
        ..default_test_uniforms(size)
    };
    let pixels_base = render_frame(&ctx, &uniforms_base, land, night, size, size);

    // With Fresnel diffuse shift — should have no effect on land
    let uniforms_with_shift = Uniforms {
        fresnel_mix: 0.5,
        ..uniforms_base
    };
    let pixels_with_shift = render_frame(&ctx, &uniforms_with_shift, land, night, size, size);

    // Pixel-for-pixel comparison: land should be completely unaffected
    assert_eq!(
        pixels_base, pixels_with_shift,
        "Land pixels should be identical with and without fresnel_mix"
    );
}

#[test]
fn fresnel_diffuse_shift_absent_at_night() {
    let ctx = render_ctx();
    let size = 128;

    let water = [10, 30, 60, 128];
    let night = [5, 5, 10, 128];

    // Sun pointing away from camera (night side faces camera)
    let uniforms_base = Uniforms {
        sun_dir: [0.0, 0.0, -1.0],
        terminator_width: 0.15,
        flags: 1,
        ..default_test_uniforms(size)
    };
    let pixels_base = render_frame(&ctx, &uniforms_base, water, night, size, size);

    // With Fresnel diffuse shift — should have no effect on night side
    // because sky_color * result.blend = sky_color * 0 = 0
    let uniforms_with_shift = Uniforms {
        fresnel_mix: 0.5,
        ..uniforms_base
    };
    let pixels_with_shift = render_frame(&ctx, &uniforms_with_shift, water, night, size, size);

    // Night side: result.blend is 0, so sky_color * 0 = black.
    // The mix should be toward black which shouldn't change the dark night pixels.
    // Allow for minor floating-point differences near the terminator.
    let lum_base = avg_luminance_non_clear(&pixels_base);
    let lum_with_shift = avg_luminance_non_clear(&pixels_with_shift);

    let diff = (lum_with_shift - lum_base).abs();
    assert!(
        diff < 2.0,
        "Night-side water should be nearly identical with and without fresnel_mix: \
         base={lum_base:.1}, shift={lum_with_shift:.1}, diff={diff:.1}"
    );
}
