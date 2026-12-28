//! How much sunlight the Moon leaves at a point, and how that is drawn: the
//! half `eclipse.wgsl` has a twin of.

use std::f32::consts::PI;

use glam::Vec3;

use super::{MOON_RADIUS, SUN_RADIUS, ShadowAxis, narrow};
use crate::scene::disk_occlusion::overlap_area;

/// The share of sunlight that reaches `point`: the share of the Sun's light
/// the Moon's disk leaves uncovered, seen from there, with the Sun's limb
/// darkened as [`limb_rings`] puts it.
///
/// Measured in the frame of the axis, from differences of numbers the size
/// of the Moon's distance, so it holds in f32 where the angle between the two
/// directions would not. `eclipse.wgsl`'s `eclipse_light` is its twin.
#[must_use]
pub fn light_left(shadow: &ShadowAxis, point: Vec3) -> f32 {
    disks_seen_from(shadow, point).map_or(1.0, |(moon, separation)| {
        rings_left(&limb_rings(), moon, separation)
    })
}

/// The share of the Sun's disk the Moon's leaves uncovered at `point`, by
/// area: the obscuration, which is what "covered" means in the panel.
#[must_use]
pub fn area_left(shadow: &ShadowAxis, point: Vec3) -> f32 {
    disks_seen_from(shadow, point).map_or(1.0, |(moon, separation)| {
        (1.0 - overlap_area(1.0, moon, separation) / PI).clamp(0.0, 1.0)
    })
}

/// The Moon's angular radius and its center's angle from the Sun's, both in
/// the Sun's angular radii, seen from `point`; `None` behind the Moon.
fn disks_seen_from(shadow: &ShadowAxis, point: Vec3) -> Option<(f32, f32)> {
    let q = point - shadow.moon;
    let z = q.dot(shadow.axis);
    if z <= 0.0 {
        return None;
    }
    let r = (q - z * shadow.axis).length();
    let separation = (r / z).atan() - (r / (z + shadow.moon_to_sun)).atan();
    let moon_radius = (MOON_RADIUS / q.length()).asin();
    let sun_radius = (SUN_RADIUS / (q + shadow.moon_to_sun * shadow.axis).length()).asin();
    Some((moon_radius / sun_radius, separation / sun_radius))
}

/// The light a Moon of radius `moon` leaves of a Sun of radius 1 made of
/// `rings`, its center `separation` from the Sun's.
pub(super) fn rings_left(rings: &LimbRings, moon: f32, separation: f32) -> f32 {
    if separation >= 1.0 + moon {
        return 1.0;
    }
    let mut inner = (0.0, 0.0);
    let mut covered = 0.0;
    for (radius, weight) in rings.radii.into_iter().zip(rings.weights) {
        let overlap = overlap_area(radius, moon, separation);
        covered += weight * (overlap - inner.1) / (PI * (radius * radius - inner.0 * inner.0));
        inner = (radius, overlap);
    }
    (1.0 - covered).clamp(0.0, 1.0)
}

/// The Sun's disk as rings of uniform brightness: ring `i` reaches from the
/// ring before it, or the center, out to `radii[i]` of the Sun's radius, and
/// carries the share `weights[i]` of the disk's light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LimbRings {
    pub radii: [f32; 4],
    pub weights: [f32; 4],
}

/// Rings of equal width in `mu`, the cosine of the angle between the line of
/// sight and the Sun's surface normal, each weighted by the integral over it
/// of the limb darkening at 550 nm, `0.3 + 0.93 mu - 0.23 mu^2` (Allen's
/// Astrophysical Quantities). Four rings leave the light within 0.0053 of the
/// law's over the sizes the Moon takes against the Sun.
#[must_use]
pub fn limb_rings() -> LimbRings {
    // The law times mu, integrated from zero, as twice its value.
    let integral = |mu: f64| mu * mu * (0.3 + mu * (0.62 - 0.115 * mu));
    let edge = |ring: u8| 1.0 - f64::from(ring) / 4.0;
    let mut rings = LimbRings {
        radii: [0.0; 4],
        weights: [0.0; 4],
    };
    for ring in 0..4 {
        let (inner_mu, outer_mu) = (edge(ring), edge(ring + 1));
        rings.radii[usize::from(ring)] = narrow((1.0 - outer_mu * outer_mu).sqrt());
        rings.weights[usize::from(ring)] =
            narrow((integral(inner_mu) - integral(outer_mu)) / integral(1.0));
    }
    rings
}

/// How the light left is drawn: the four settings of the Moon's shadow and
/// the light at the eclipse's darkest place, which they are applied from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowLook {
    /// How much of the mapping is applied, 0 to 1.
    pub strength: f32,
    /// The brightness drawn at the darkest place.
    pub umbra: f32,
    /// How much more light than the darkest place's the shadow has faded out
    /// at.
    pub reach: f32,
    /// The exponent on the light left: 1 / 2.2 is the display's own encoding,
    /// higher keeps it dark farther.
    pub falloff: f32,
    /// The light left at the darkest place: zero under an umbra.
    pub darkest: f32,
}

impl ShadowLook {
    /// The settings' look for an eclipse that leaves `darkest` of the light at
    /// its darkest place: that place keeps the light's brightness in the
    /// display's encoding, over the umbra setting, and the reach is a share of
    /// the light between it and full daylight. An umbra changes nothing.
    #[must_use]
    pub fn adapted_to(self, darkest: f32) -> Self {
        let darkest = darkest.clamp(0.0, 1.0);
        Self {
            umbra: self.umbra + (1.0 - self.umbra) * darkest.powf(1.0 / 2.2),
            reach: (self.reach * (1.0 - darkest)).max(MIN_REACH),
            darkest,
            ..self
        }
    }

    /// The brightness drawn where `light_left` is left, before the strength.
    #[must_use]
    pub fn drawn(self, light_left: f32) -> f32 {
        let x = ((light_left - self.darkest) / self.reach.max(MIN_REACH)).clamp(0.0, 1.0);
        let curve = x * ((x + SOFT_START) / (1.0 + SOFT_START)).powf(self.falloff - 1.0);
        self.umbra + (1.0 - self.umbra) * curve
    }

    /// What multiplies every term that is sunlight where `light_left` is left.
    #[must_use]
    pub fn shade(self, light_left: f32) -> f32 {
        1.0 + (self.drawn(light_left) - 1.0) * self.strength
    }
}

/// The share of the reach over which the falloff's power curve starts as a
/// straight line, since its own start is vertical and draws the umbra a rim.
/// `eclipse.wgsl` has it as `ECLIPSE_SOFT_START`.
const SOFT_START: f32 = 0.03;

/// The smallest reach the mapping divides by, which keeps a reach of zero
/// from a config off a division by zero.
pub const MIN_REACH: f32 = 1e-3;
