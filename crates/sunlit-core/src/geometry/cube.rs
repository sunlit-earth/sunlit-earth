//! The equi-angular cube the surface textures are baked on.
//!
//! The cube is the world frame with no rotation about the pole: +Y north, +Z
//! longitude 0, +X longitude 90 E. Faces follow the OpenGL and Direct3D cube map
//! table and are numbered in cube layer order, +X, -X, +Y, -Y, +Z, -Z. A face is
//! addressed by warped coordinates `s` along a row and `t` down a column, each
//! -1 to 1 across the face; the tangent warp `tan(s * pi / 4)` turns them into
//! the plain cube face coordinates the table combines into a direction, so
//! every texel spans the same angle along a face's axes.
//!
//! Warped coordinates beyond -1 to 1 keep their meaning up to 2, where the
//! angle from the face center reaches 90 degrees: the direction continues onto
//! the neighboring face, which is how a tile's gutter finds its texels there.

use std::f64::consts::FRAC_PI_4;

use glam::DVec3;

/// The faces of a cube.
pub const FACES: usize = 6;

/// The direction through warped coordinates `(s, t)` of `face`, not normalized.
///
/// # Panics
///
/// If `face` is not below [`FACES`].
#[must_use]
pub fn direction(face: usize, s: f64, t: f64) -> DVec3 {
    let u = (s * FRAC_PI_4).tan();
    let v = (t * FRAC_PI_4).tan();
    match face {
        0 => DVec3::new(1.0, -v, -u),
        1 => DVec3::new(-1.0, -v, u),
        2 => DVec3::new(u, 1.0, v),
        3 => DVec3::new(u, -1.0, -v),
        4 => DVec3::new(u, -v, 1.0),
        5 => DVec3::new(-u, -v, -1.0),
        _ => panic!("a cube has {FACES} faces, not {}", face + 1),
    }
}

/// The face a direction lands on, and its warped coordinates there.
///
/// A direction exactly on an edge between two faces takes the first of them in
/// the order X, Y, Z, as the table's selection does. `dir` must not be zero.
#[must_use]
pub fn locate(dir: DVec3) -> (usize, f64, f64) {
    let a = dir.abs();
    let (face, sc, tc, major) = if a.x >= a.y && a.x >= a.z {
        if dir.x > 0.0 {
            (0, -dir.z, -dir.y, a.x)
        } else {
            (1, dir.z, -dir.y, a.x)
        }
    } else if a.y >= a.z {
        if dir.y > 0.0 {
            (2, dir.x, dir.z, a.y)
        } else {
            (3, dir.x, -dir.z, a.y)
        }
    } else if dir.z > 0.0 {
        (4, dir.x, -dir.y, a.z)
    } else {
        (5, -dir.x, -dir.y, a.z)
    };
    (
        face,
        (sc / major).atan() / FRAC_PI_4,
        (tc / major).atan() / FRAC_PI_4,
    )
}

/// The warped coordinate of the center of texel `index` on a face `size`
/// texels wide. An index outside the face gives a coordinate beyond -1 to 1.
#[must_use]
pub fn texel_center(index: i64, size: u32) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a texel index is far inside the f64 mantissa"
    )]
    let index = index as f64;
    (index + 0.5) / f64::from(size) * 2.0 - 1.0
}

/// The continuous texel coordinate of warped coordinate `w` on a face `size`
/// texels wide, with texel centers at whole numbers: the inverse of
/// [`texel_center`].
#[must_use]
pub fn texel_coordinate(w: f64, size: u32) -> f64 {
    f64::midpoint(w, 1.0) * f64::from(size) - 0.5
}
