use approx::assert_relative_eq;
use glam::{Vec2, Vec3};
use sunlit_core::scene::sky_lens::*;

#[test]
fn a_cone_around_the_view_axis_images_as_a_disc_on_the_center() {
    let viewport = Vec2::new(800.0, 400.0);
    let disc = sky_lens_disc(
        Vec3::NEG_Z,
        10.0_f32.to_radians(),
        140.0,
        Vec2::ZERO,
        viewport,
    )
    .expect("a cone about the view axis has a finite image");
    assert_relative_eq!(disc.center.x, 400.0, epsilon = 1e-3);
    assert_relative_eq!(disc.center.y, 200.0, epsilon = 1e-3);
    assert!(disc.radius > 0.0);
}

#[test]
fn a_cone_reaching_the_antipode_has_no_finite_image() {
    assert!(
        sky_lens_disc(
            Vec3::Z,
            10.0_f32.to_radians(),
            140.0,
            Vec2::ZERO,
            Vec2::new(800.0, 400.0),
        )
        .is_none()
    );
}

#[test]
fn the_imaged_disc_is_the_same_size_along_both_screen_axes() {
    let viewport = Vec2::new(1600.0, 400.0);
    let half_angle = 0.267_f32.to_radians();
    let tilt = 25.0_f32.to_radians();
    let horizontal = sky_lens_disc(
        Vec3::new(tilt.sin(), 0.0, -tilt.cos()),
        half_angle,
        140.0,
        Vec2::ZERO,
        viewport,
    )
    .expect("finite image");
    let vertical = sky_lens_disc(
        Vec3::new(0.0, tilt.sin(), -tilt.cos()),
        half_angle,
        140.0,
        Vec2::ZERO,
        viewport,
    )
    .expect("finite image");
    assert_relative_eq!(horizontal.radius, vertical.radius, epsilon = 1e-5);
}

#[test]
fn a_pan_moves_the_imaged_disc_by_exactly_the_pan() {
    let viewport = Vec2::new(800.0, 400.0);
    let tilt = 25.0_f32.to_radians();
    let direction = Vec3::new(tilt.sin(), 0.0, -tilt.cos());
    let pan = Vec2::new(0.35, -0.2);
    let disc = |offset| {
        sky_lens_disc(direction, 0.267_f32.to_radians(), 140.0, offset, viewport)
            .expect("finite image")
    };
    let centered = disc(Vec2::ZERO);
    let panned = disc(pan);
    // NDC y runs up and pixel y runs down, which is the whole reason the
    // sign of this is worth a test.
    assert_relative_eq!(
        panned.center.x - centered.center.x,
        pan.x * 0.5 * viewport.x,
        epsilon = 1e-3
    );
    assert_relative_eq!(
        panned.center.y - centered.center.y,
        -pan.y * 0.5 * viewport.y,
        epsilon = 1e-3
    );
    assert_relative_eq!(panned.radius, centered.radius, epsilon = 1e-5);
}
