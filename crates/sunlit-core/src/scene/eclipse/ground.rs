//! Where the shadow falls: whether it reaches the Earth, how far the Earth
//! stands clear of its cones, and the place its center is at.

use astronomy_engine_bindings::astro_time_t;
use glam::{DVec2, DVec3, Vec3};

use super::{
    EQUATORIAL_RADIUS_F64, MOON_RADIUS_F64, POLAR_RATIO, SUN_RADIUS_F64, ShadowAxis, area_left,
    light_left, narrow, surface_point,
};
use crate::scene::sky;

/// How far the point the camera follows hangs back from the axis's ground
/// point, as the softening of the square root that would otherwise race
/// where the axis enters or leaves the Earth.
const FOLLOW_SOFTENING: f64 = 0.2;

/// Whether the penumbra reaches the sphere of `radius` about the Earth's
/// center, which is what decides whether a frame draws the shadow at all.
///
/// The Earth has to be past the Moon along the axis: at a full Moon near a
/// node it stands on the axis on the Sun's side, inside the cone's other
/// nappe, where the Moon casts nothing on it.
#[must_use]
pub fn penumbra_reaches(shadow: &ShadowAxis, radius: f32) -> bool {
    let moon = DVec3::from(shadow.moon);
    let axis = DVec3::from(shadow.axis).normalize();
    let past_the_moon = -moon.dot(axis) > 0.0;
    past_the_moon
        && Cone::penumbra(moon, axis, f64::from(shadow.moon_to_sun)).distance_from_center()
            < f64::from(radius)
}

/// One of the shadow's two cones, tangent to the Sun and the Moon.
struct Cone {
    /// The half angle.
    half_angle: f64,
    /// How far past the apex the Earth's center is along the axis; negative
    /// on the umbra's far nappe, the antumbra.
    depth: f64,
    /// The center's distance from the axis.
    off_axis: f64,
}

impl Cone {
    /// The penumbral cone, its apex between the Moon and the Sun.
    fn penumbra(moon: DVec3, axis: DVec3, moon_to_sun: f64) -> Self {
        let half_angle = ((SUN_RADIUS_F64 + MOON_RADIUS_F64) / moon_to_sun).asin();
        Self::with_apex(
            moon - axis * (MOON_RADIUS_F64 / half_angle.sin()),
            axis,
            half_angle,
        )
    }

    /// The umbral cone, its apex past the Moon.
    fn umbra(moon: DVec3, axis: DVec3, moon_to_sun: f64) -> Self {
        let half_angle = ((SUN_RADIUS_F64 - MOON_RADIUS_F64) / moon_to_sun).asin();
        Self::with_apex(
            moon + axis * (MOON_RADIUS_F64 / half_angle.sin()),
            axis,
            half_angle,
        )
    }

    fn with_apex(apex: DVec3, axis: DVec3, half_angle: f64) -> Self {
        let center = -apex;
        let depth = center.dot(axis);
        Self {
            half_angle,
            depth,
            off_axis: (center - depth * axis).length(),
        }
    }

    /// The Earth's center's distance from the cone's surface, outside it
    /// positive, which a sphere about the center touches at its radius.
    fn distance_from_center(&self) -> f64 {
        self.off_axis * self.half_angle.cos() - self.depth.abs() * self.half_angle.sin()
    }

    /// How far the ellipsoid stands clear of the cone, zero where they touch,
    /// given how far outside the ellipsoid's outline in the fundamental plane
    /// the axis passes. The sphere's test with the outline in place of the
    /// circle, its opening carried the same way.
    fn clearance(&self, outside_outline: f64) -> f64 {
        let (sin, cos) = self.half_angle.sin_cos();
        outside_outline * cos - self.depth.abs() * sin + EQUATORIAL_RADIUS_F64 * (cos - 1.0)
    }
}

/// The signed distance from `point` to the ellipse of semi-axes `a` along x
/// and `b` along y, outside positive: the nearest point's parameter by
/// Newton's method, which for an ellipse as round as the Earth's outline
/// settles in a few steps from the point's own angle.
fn distance_to_ellipse(point: DVec2, a: f64, b: f64) -> f64 {
    let p = point.abs();
    let mut t = (a * p.y).atan2(b * p.x);
    for _ in 0..8 {
        let (sin, cos) = t.sin_cos();
        let slope = (b * b - a * a) * sin * cos + a * p.x * sin - b * p.y * cos;
        let curve = (b * b - a * a) * (cos * cos - sin * sin) + a * p.x * cos + b * p.y * sin;
        if curve.abs() < f64::EPSILON {
            break;
        }
        t = (t - slope / curve).clamp(0.0, std::f64::consts::FRAC_PI_2);
    }
    let nearest = DVec2::new(a * t.cos(), b * t.sin());
    let distance = (p - nearest).length();
    if (p.x / a).powi(2) + (p.y / b).powi(2) > 1.0 {
        distance
    } else {
        -distance
    }
}

/// How far the ellipsoid stands clear of the penumbra and of the umbra at
/// `time`, each zero at a contact: the Besselian projection of the ellipsoid
/// along the axis onto the plane through the Earth's center, an ellipse whose
/// semi-axes are the equatorial radius and the radius the axis's declination
/// leaves of the polar flattening.
pub(super) fn clearances(time: astro_time_t) -> (f64, f64) {
    let (moon, axis, moon_to_sun) = sky::shadow_f64(time);
    let across = DVec3::Y.cross(axis).normalize();
    let up = axis.cross(across);
    let nearest = moon - moon.dot(axis) * axis;
    let in_plane = DVec2::new(nearest.dot(across), nearest.dot(up));
    let sin_declination = axis.y;
    let cos_squared = 1.0 - sin_declination * sin_declination;
    let projected_polar = EQUATORIAL_RADIUS_F64
        * (sin_declination * sin_declination + POLAR_RATIO * POLAR_RATIO * cos_squared).sqrt();
    let outside = distance_to_ellipse(in_plane, EQUATORIAL_RADIUS_F64, projected_polar);
    (
        Cone::penumbra(moon, axis, moon_to_sun).clearance(outside),
        Cone::umbra(moon, axis, moon_to_sun).clearance(outside),
    )
}

/// The latitude and the longitude of the shadow's center: the axis's
/// intersection with the ellipsoid, or the point of its outline nearest the
/// axis when the axis misses, in degrees, the latitude geodetic.
#[must_use]
pub fn shadow_center(shadow: &ShadowAxis) -> (f32, f32) {
    let point = axis_point(shadow, 0.0);
    (point.latitude, point.longitude)
}

/// The latitude and the longitude the camera follows in eclipse mode: the
/// shadow's center with the square root softened, so the point moves at a
/// bounded speed where the axis enters and leaves the Earth.
#[must_use]
pub fn followed_point(shadow: &ShadowAxis) -> (f32, f32) {
    let point = axis_point(shadow, FOLLOW_SOFTENING);
    (point.latitude, point.longitude)
}

/// The share of the Sun covered at the shadow's center, by area.
#[must_use]
pub fn covered_at_center(shadow: &ShadowAxis) -> f32 {
    1.0 - area_left(shadow, center_on_the_ground(shadow))
}

/// The share of sunlight left at the shadow's center, the darkest place of
/// the eclipse on the ground.
#[must_use]
pub fn darkest_light(shadow: &ShadowAxis) -> f32 {
    light_left(shadow, center_on_the_ground(shadow))
}

fn center_on_the_ground(shadow: &ShadowAxis) -> Vec3 {
    let (latitude, longitude) = shadow_center(shadow);
    let (lat, lon) = (latitude.to_radians(), longitude.to_radians());
    let normal = Vec3::new(lat.cos() * lon.sin(), lat.sin(), lat.cos() * lon.cos());
    surface_point(normal, 0.0)
}

pub(super) struct AxisPoint {
    latitude: f32,
    longitude: f32,
    /// Whether the axis meets the ellipsoid.
    #[cfg(test)]
    pub(super) meets: bool,
}

/// The point of the axis nearest the ellipsoid's sunward side, worked in the
/// frame where the ellipsoid is a sphere of the equatorial radius: there the
/// axis stays a line, and the near intersection with that sphere, or the
/// point of the line nearest the center when it misses, comes back exactly.
pub(super) fn axis_point(shadow: &ShadowAxis, softening: f64) -> AxisPoint {
    let stretch = |v: DVec3| DVec3::new(v.x, v.y / POLAR_RATIO, v.z);
    let moon = stretch(DVec3::from(shadow.moon));
    let axis = stretch(DVec3::from(shadow.axis)).normalize();
    let nearest = moon - moon.dot(axis) * axis;
    let inside = EQUATORIAL_RADIUS_F64 * EQUATORIAL_RADIUS_F64 - nearest.length_squared();
    let back = (inside.max(0.0) + softening * softening).sqrt();
    let stretched = nearest - back * axis;
    let point = DVec3::new(stretched.x, stretched.y * POLAR_RATIO, stretched.z);
    let latitude = point
        .y
        .atan2(POLAR_RATIO * POLAR_RATIO * point.x.hypot(point.z))
        .to_degrees();
    let longitude = point.x.atan2(point.z).to_degrees();
    AxisPoint {
        latitude: narrow(latitude),
        longitude: narrow(longitude),
        #[cfg(test)]
        meets: inside > 0.0,
    }
}
