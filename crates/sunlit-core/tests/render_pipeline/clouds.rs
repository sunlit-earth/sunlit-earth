//! The cloud shell over land and water, and the haze removal.

use sunlit_core::renderer::uniforms::Uniforms;

use crate::context::{
    RenderContext, cloud_bind_group, count_non_clear_pixels, create_solid_cube,
    create_solid_texture, default_test_uniforms, draw_mesh, render_ctx, test_mvp_with_eye,
};
use crate::shells::{FLAG_UNIFORM_DAY, Shell, render_shell_with};

/// Under the umbra the cloud deck keeps the opacity it has without the
/// shadow, and only its brightness is darkened, as the ground under it is.
#[test]
fn under_the_umbra_the_clouds_keep_their_opacity_and_darken() {
    use sunlit_core::scene::{eclipse, sky};

    let ctx = render_ctx();
    let found =
        eclipse::nearest(time::macros::datetime!(2024-04-08 12:00 UTC)).expect("an eclipse");
    let shadow = sky::shadow_at(found.peak);
    let (latitude, longitude) = eclipse::shadow_center(&shadow);
    let (lat, lon) = (latitude.to_radians(), longitude.to_radians());
    let center = glam::Vec3::new(lat.cos() * lon.sin(), lat.sin(), lat.cos() * lon.cos());
    let eye = 1.5 * center;
    let plain = Uniforms {
        mvp: test_mvp_with_eye(CLOUD_CASE_SIZE, CLOUD_CASE_SIZE, eye),
        eye_pos: eye.into(),
        cloud_opacity: 0.6,
        eclipse_moon: shadow.moon.into(),
        eclipse_moon_to_sun: shadow.moon_to_sun,
        eclipse_axis: shadow.axis.into(),
        eclipse_strength: 1.0,
        ..cloud_surface_uniforms((0.0, 1.0), (0.0, 1.0))
    };
    let shadowed = Uniforms {
        flags: plain.flags | 32,
        ..plain
    };
    let solid = |value| create_solid_texture(&ctx.device, &ctx.queue, [value, value, value, 255]);
    let mask = create_solid_cube(&ctx.device, &ctx.queue, [[255, 255, 255, 255]; 6]);
    let group = cloud_bind_group(&ctx, &solid(200), &solid(0), &mask);
    // Over nothing at all, the blended alpha is the shell's own and its color
    // is weighted by it.
    let size = (CLOUD_CASE_SIZE, CLOUD_CASE_SIZE);
    let pipeline = &ctx.setup.pipelines.cloud;
    let frame = |uniforms| {
        draw_mesh(
            &ctx,
            pipeline,
            uniforms,
            &group,
            wgpu::Color::TRANSPARENT,
            size,
        )
    };
    let (lit, dark) = (frame(&plain), frame(&shadowed));

    let middle = ((CLOUD_CASE_SIZE / 2 * CLOUD_CASE_SIZE + CLOUD_CASE_SIZE / 2) * 4) as usize;
    assert!(
        lit[middle + 3] > 0 && u32::from(lit[middle]) * 255 > 200 * u32::from(lit[middle + 3]),
        "no lit cloud under the camera: {:?}",
        &lit[middle..middle + 4]
    );
    assert!(
        dark[middle] < lit[middle] / 4,
        "the cloud under the umbra is drawn at {} against {} in the light",
        dark[middle],
        lit[middle]
    );
    for (index, (lit, dark)) in lit.chunks(4).zip(dark.chunks(4)).enumerate() {
        assert_eq!(
            lit[3], dark[3],
            "the shadow moves the opacity of pixel {index}"
        );
    }
}

/// The two masks the land and ocean cloud cases draw over: every texel open
/// water, which reads 255, or every texel land.
#[derive(Clone, Copy, Debug)]
enum Ground {
    Water,
    Land,
}

/// Draw the cloud shell from a solid map of `map` and a solid clear-sky
/// background of `background` over a mask that is all `ground`.
fn render_clouds_over(
    ctx: &RenderContext,
    uniforms: &Uniforms,
    map: u8,
    background: u8,
    ground: Ground,
) -> Vec<u8> {
    let solid = |value| create_solid_texture(&ctx.device, &ctx.queue, [value, value, value, 255]);
    let water = match ground {
        Ground::Water => 255,
        Ground::Land => 0,
    };
    let mask = create_solid_cube(&ctx.device, &ctx.queue, [[water, water, water, 255]; 6]);
    let group = cloud_bind_group(ctx, &solid(map), &solid(background), &mask);
    render_shell_with(ctx, Shell::Cloud, uniforms, CLOUD_CASE_SIZE, &group)
}

/// Uniforms for the land and ocean cloud cases: the whole globe in the frame,
/// day everywhere, full day opacity, no haze removal, and the land and ocean
/// settings given as (floor, gamma).
fn cloud_surface_uniforms(land: (f32, f32), ocean: (f32, f32)) -> Uniforms {
    let eye = glam::Vec3::new(0.0, 0.0, 8.0);
    Uniforms {
        mvp: test_mvp_with_eye(CLOUD_CASE_SIZE, CLOUD_CASE_SIZE, eye),
        eye_pos: eye.into(),
        flags: FLAG_UNIFORM_DAY,
        cloud_opacity: 1.0,
        cloud_haze_equator: 0.0,
        cloud_haze_pole: 0.0,
        cloud_floor_land: land.0,
        cloud_gamma_land: land.1,
        cloud_floor_ocean: ocean.0,
        cloud_gamma_ocean: ocean.1,
        ..default_test_uniforms(CLOUD_CASE_SIZE)
    }
}

/// Uniforms for the haze cases: day everywhere, full day opacity, no floor, a
/// gamma of 1, and the haze removal toward the equator and toward the poles
/// of `latitude`, blended over 20 degrees.
fn cloud_haze_uniforms(equator: f32, pole: f32, latitude: f32) -> Uniforms {
    Uniforms {
        cloud_haze_equator: equator,
        cloud_haze_pole: pole,
        cloud_haze_latitude: latitude,
        cloud_haze_band: 20.0,
        ..cloud_surface_uniforms((0.0, 1.0), (0.0, 1.0))
    }
}

/// The frame size of the cloud cases.
const CLOUD_CASE_SIZE: u32 = 64;

/// The cloud pixels in each row of a frame of the cloud cases.
fn cloud_pixels_by_row(pixels: &[u8]) -> Vec<usize> {
    pixels
        .chunks(CLOUD_CASE_SIZE as usize * 4)
        .map(count_non_clear_pixels)
        .collect()
}

/// With no haze removal and the same values over land and ocean, the mask
/// cannot be seen in the frame. The one case of the three a swap of land and
/// water in `fs_cloud` cannot fail, since nothing tells the two apart.
#[test]
fn equal_land_and_ocean_settings_hide_the_mask() {
    let ctx = render_ctx();
    let uniforms = cloud_surface_uniforms((0.2, 0.8), (0.2, 0.8));
    let water = render_clouds_over(&ctx, &uniforms, 180, 120, Ground::Water);
    let land = render_clouds_over(&ctx, &uniforms, 180, 120, Ground::Land);
    assert!(count_non_clear_pixels(&water) > 50, "no cloud was drawn");
    assert_eq!(water, land);
}

/// The land's floor applies over land and the ocean's over water.
#[test]
fn the_land_floor_applies_over_land_and_the_ocean_floor_over_water() {
    let ctx = render_ctx();
    let uniforms = cloud_surface_uniforms((1.0, 1.0), (0.0, 1.0));
    let water = render_clouds_over(&ctx, &uniforms, 200, 0, Ground::Water);
    let land = render_clouds_over(&ctx, &uniforms, 200, 0, Ground::Land);
    assert!(
        count_non_clear_pixels(&water) > 50,
        "the ocean's floor of 0 must leave the cloud over water"
    );
    assert_eq!(
        count_non_clear_pixels(&land),
        0,
        "the land's floor of 1 must leave no cloud over land"
    );
}

/// A background equal to the map is all haze: removing all of it removes the
/// cloud, and removing none of it leaves the cloud, over either surface.
#[test]
fn haze_removal_takes_the_background_off_the_map() {
    let ctx = render_ctx();
    for ground in [Ground::Land, Ground::Water] {
        let all = render_clouds_over(&ctx, &cloud_haze_uniforms(1.0, 1.0, 60.0), 150, 150, ground);
        let none = render_clouds_over(&ctx, &cloud_haze_uniforms(0.0, 0.0, 60.0), 150, 150, ground);
        assert_eq!(
            count_non_clear_pixels(&all),
            0,
            "{ground:?}: removing all the haze must remove the cloud"
        );
        assert!(
            count_non_clear_pixels(&none) > 50,
            "{ground:?}: removing none of the haze must leave the cloud"
        );
    }
}

/// A background above the cap is taken off only up to the cap at a haze
/// removal of 1, and entirely at 2, which lifts the cap to full brightness.
#[test]
fn haze_removal_beyond_one_lifts_the_cap() {
    let ctx = render_ctx();
    let at_one = render_clouds_over(
        &ctx,
        &cloud_haze_uniforms(1.0, 1.0, 60.0),
        240,
        240,
        Ground::Land,
    );
    let at_two = render_clouds_over(
        &ctx,
        &cloud_haze_uniforms(2.0, 2.0, 60.0),
        240,
        240,
        Ground::Land,
    );
    assert!(
        count_non_clear_pixels(&at_one) > 50,
        "a haze removal of 1 must leave what is above the cap"
    );
    assert_eq!(
        count_non_clear_pixels(&at_two),
        0,
        "a haze removal of 2 must take off the whole background"
    );
}

/// The equatorward value applies around the equator, which is the frame's
/// middle row, and the poleward one at the poles, its first and last rows
/// with cloud in them.
#[test]
fn the_haze_removal_follows_the_latitude() {
    let ctx = render_ctx();
    let rows = |equator, pole| {
        cloud_pixels_by_row(&render_clouds_over(
            &ctx,
            &cloud_haze_uniforms(equator, pole, 45.0),
            150,
            150,
            Ground::Land,
        ))
    };
    let all = rows(0.0, 0.0);
    let first = all.iter().position(|&n| n > 0).expect("no cloud was drawn");
    let last = all
        .iter()
        .rposition(|&n| n > 0)
        .expect("no cloud was drawn");
    let middle = CLOUD_CASE_SIZE as usize / 2;

    let kept_at_the_equator = rows(0.0, 1.0);
    assert!(
        kept_at_the_equator[middle] > 0,
        "the equator lost its cloud"
    );
    assert_eq!(kept_at_the_equator[first], 0, "the north kept its cloud");
    assert_eq!(kept_at_the_equator[last], 0, "the south kept its cloud");

    let kept_at_the_poles = rows(1.0, 0.0);
    assert_eq!(kept_at_the_poles[middle], 0, "the equator kept its cloud");
    assert!(kept_at_the_poles[first] > 0, "the north lost its cloud");
    assert!(kept_at_the_poles[last] > 0, "the south lost its cloud");
}

/// Above 1 the amount taken off stops growing once the lifted cap passes the
/// level, so the change has to be spread over the whole band rather than
/// finished where the cap passes it. With the band from the equator to the
/// pole and a level of 235 between the cap at 1 and the one at 2, the cloud
/// thins toward the poles but is still there in the first and last rows the
/// globe reaches, about 83 degrees, where blending the strengths instead
/// would have emptied everything poleward of about 44 degrees.
#[test]
fn a_haze_above_one_changes_across_the_whole_band() {
    let ctx = render_ctx();
    let rows = |equator, pole| {
        let uniforms = Uniforms {
            cloud_haze_band: 90.0,
            ..cloud_haze_uniforms(equator, pole, 45.0)
        };
        cloud_pixels_by_row(&render_clouds_over(&ctx, &uniforms, 235, 235, Ground::Land))
    };
    let all = rows(0.0, 0.0);
    let first = all.iter().position(|&n| n > 0).expect("no cloud was drawn");
    let last = all
        .iter()
        .rposition(|&n| n > 0)
        .expect("no cloud was drawn");
    let middle = CLOUD_CASE_SIZE as usize / 2;

    let blended = rows(1.0, 2.0);
    for (row, name) in [(first, "north"), (middle, "equator"), (last, "south")] {
        assert!(blended[row] > 0, "the {name} lost its cloud");
    }
}
