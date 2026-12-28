//! The Moon's shadow on the Earth: how much sunlight it leaves at a point,
//! where its center falls, when it touches the Earth, and the solar eclipses
//! Astronomy Engine finds.
//!
//! The drawn globe is a sphere, but everything here is on the WGS84
//! ellipsoid. The cube faces put each place's geodetic latitude at the
//! direction whose elevation is that latitude, so every direction of the
//! sphere is the true surface normal of the place drawn there, and
//! [`surface_point`] takes it to where that place really is.

use glam::Vec3;

use super::sky::EARTH_RADII_PER_AU;

mod ground;
mod light;
mod search;

pub use ground::{
    covered_at_center, darkest_light, followed_point, penumbra_reaches, shadow_center,
};
pub use light::{LimbRings, MIN_REACH, ShadowLook, area_left, light_left, limb_rings};
pub use search::{
    Contacts, Eclipse, EclipseKind, Greatest, in_year, nearest, next_after, on_earth_at,
    previous_before,
};

/// Kilometers in the scene's unit of length, the Earth's equatorial radius as
/// [`EARTH_RADII_PER_AU`] counts it.
const KM_PER_EARTH_RADIUS: f64 = 149_597_870.7 / EARTH_RADII_PER_AU as f64;

/// The Moon's mean radius and the Sun's, Astronomy Engine's, in Earth radii.
const MOON_RADIUS_F64: f64 = 1737.4 / KM_PER_EARTH_RADIUS;
const SUN_RADIUS_F64: f64 = 695_700.0 / KM_PER_EARTH_RADIUS;
/// WGS84's equatorial radius in Earth radii, and its flattening.
const EQUATORIAL_RADIUS_F64: f64 = 6378.137 / KM_PER_EARTH_RADIUS;
const FLATTENING: f64 = 1.0 / 298.257_223_563;
/// The polar radius over the equatorial one.
const POLAR_RATIO: f64 = 1.0 - FLATTENING;
const ECCENTRICITY_SQUARED_F64: f64 = FLATTENING * (2.0 - FLATTENING);

#[expect(
    clippy::cast_possible_truncation,
    reason = "the constants at the renderer's precision"
)]
const fn narrow(value: f64) -> f32 {
    value as f32
}

pub const MOON_RADIUS: f32 = narrow(MOON_RADIUS_F64);
pub const SUN_RADIUS: f32 = narrow(SUN_RADIUS_F64);
pub const EQUATORIAL_RADIUS: f32 = narrow(EQUATORIAL_RADIUS_F64);
pub const ECCENTRICITY_SQUARED: f32 = narrow(ECCENTRICITY_SQUARED_F64);

/// The Moon's shadow at one instant, in world space in Earth radii.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowAxis {
    /// The Moon's center.
    pub moon: Vec3,
    /// The unit direction from the Sun's center through the Moon's.
    pub axis: Vec3,
    /// The distance from the Moon's center to the Sun's.
    pub moon_to_sun: f32,
}

impl ShadowAxis {
    /// A full Moon's: the axis points from the Moon away from the Earth.
    #[cfg(test)]
    pub(crate) fn away_from_the_earth() -> Self {
        Self {
            moon: Vec3::new(0.0, 0.0, 60.0),
            axis: Vec3::Z,
            moon_to_sun: 23_400.0,
        }
    }
}

/// The place on the ellipsoid whose surface normal is `n`, raised `height`
/// along it: where a fragment of the sphere at `n`, or of a shell `height`
/// above it, stands for.
#[must_use]
pub fn surface_point(n: Vec3, height: f32) -> Vec3 {
    let normal_radius = EQUATORIAL_RADIUS / (1.0 - ECCENTRICITY_SQUARED * n.y * n.y).sqrt();
    normal_radius * Vec3::new(n.x, (1.0 - ECCENTRICITY_SQUARED) * n.y, n.z) + height * n
}

#[cfg(test)]
mod tests;
