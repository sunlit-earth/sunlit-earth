//! The Moon's shadow on the Earth: how much sunlight it leaves at a point,
//! where its center falls, when it touches the Earth, and the solar eclipses
//! Astronomy Engine finds.
//!
//! The drawn globe is a sphere, but everything here is on the WGS84
//! ellipsoid. The cube faces put each place's geodetic latitude at the
//! direction whose elevation is that latitude, so every direction of the
//! sphere is the true surface normal of the place drawn there, and
//! [`surface_point`] takes it to where that place really is.

use std::f32::consts::PI;

use astronomy_engine_bindings::{
    Astronomy_NextGlobalSolarEclipse, Astronomy_SearchGlobalSolarEclipse,
    Astronomy_SearchLocalSolarEclipse, Astronomy_TimeFromDays, astro_eclipse_kind_t,
    astro_eclipse_kind_t_ECLIPSE_ANNULAR, astro_eclipse_kind_t_ECLIPSE_PARTIAL,
    astro_eclipse_kind_t_ECLIPSE_TOTAL, astro_observer_t, astro_status_t_ASTRO_SUCCESS,
    astro_time_t,
};
use glam::{DVec2, DVec3, Vec3};
use time::{Duration, OffsetDateTime, UtcOffset};

use super::disk_occlusion::overlap_area;
use super::scene_time::{EARLIEST, LATEST};
use super::sky::{self, EARTH_RADII_PER_AU};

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

/// How far the point the camera follows hangs back from the axis's ground
/// point, as the softening of the square root that would otherwise race
/// where the axis enters or leaves the Earth.
const FOLLOW_SOFTENING: f64 = 0.2;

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

/// The share of sunlight that reaches `point`: the share of the Sun's light
/// the Moon's disk leaves uncovered, seen from there, with the Sun's limb
/// darkened as [`limb_rings`] puts it.
///
/// Measured in the frame of the axis, from differences of numbers the size
/// of the Moon's distance, so it holds in f32 where the angle between the two
/// directions would not. `sphere.wgsl`'s `eclipse_light` is its twin.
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
fn rings_left(rings: &LimbRings, moon: f32, separation: f32) -> f32 {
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
/// `sphere.wgsl` has it as `ECLIPSE_SOFT_START`.
const SOFT_START: f32 = 0.03;

/// The smallest reach the mapping divides by, which keeps a reach of zero
/// from a config off a division by zero.
pub const MIN_REACH: f32 = 1e-3;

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
fn clearances(time: astro_time_t) -> (f64, f64) {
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

struct AxisPoint {
    latitude: f32,
    longitude: f32,
    /// Whether the axis meets the ellipsoid.
    #[cfg(test)]
    meets: bool,
}

/// The point of the axis nearest the ellipsoid's sunward side, worked in the
/// frame where the ellipsoid is a sphere of the equatorial radius: there the
/// axis stays a line, and the near intersection with that sphere, or the
/// point of the line nearest the center when it misses, comes back exactly.
fn axis_point(shadow: &ShadowAxis, softening: f64) -> AxisPoint {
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

/// The kind of a solar eclipse, as seen at its greatest point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EclipseKind {
    Partial,
    Annular,
    Total,
}

/// When the shadow first and last touches the Earth: the penumbra's first and
/// last contacts, and the umbra's or the antumbra's where it touches at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contacts {
    pub p1: OffsetDateTime,
    pub u1: Option<OffsetDateTime>,
    pub u4: Option<OffsetDateTime>,
    pub p4: OffsetDateTime,
}

/// Where the eclipse is greatest and how much of the Sun is covered there:
/// the library's point for a central eclipse, and for a partial one the
/// shadow's center at the peak, on the limb.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Greatest {
    pub latitude: f32,
    pub longitude: f32,
    /// The share of the Sun's disk covered, by area.
    pub covered: f32,
}

/// One solar eclipse.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Eclipse {
    pub kind: EclipseKind,
    /// The instant the axis passes nearest the Earth's center.
    pub peak: OffsetDateTime,
    pub contacts: Contacts,
    /// How long the total or the annular phase lasts at the greatest point.
    pub central_duration: Option<Duration>,
    pub greatest: Greatest,
}

impl Eclipse {
    /// Whether the penumbra is on the Earth at `at`.
    #[must_use]
    pub fn on_earth_at(&self, at: OffsetDateTime) -> bool {
        self.contacts.p1 <= at && at <= self.contacts.p4
    }
}

/// The first eclipse whose peak is after `at`, within the years the scene
/// accepts.
#[must_use]
pub fn next_after(at: OffsetDateTime) -> Option<Eclipse> {
    found_from(at - Duration::days(1))
        .find(|found| found.instant() > at)
        .filter(Found::in_range)
        .map(Found::eclipse)
}

/// The last eclipse whose peak is before `at`, within the years the scene
/// accepts. The library searches forward only, so this starts far enough
/// back to hold at least one: the longest gap between two solar eclipses of
/// 1900 to 2100 is 178.3 days.
#[must_use]
pub fn previous_before(at: OffsetDateTime) -> Option<Eclipse> {
    found_from(at - Duration::days(200))
        .take_while(|found| found.instant() < at)
        .last()
        .filter(Found::in_range)
        .map(Found::eclipse)
}

/// The eclipse whose peak is nearest `at`.
#[must_use]
pub fn nearest(at: OffsetDateTime) -> Option<Eclipse> {
    found_from(at - Duration::days(200))
        .take_while(|found| found.instant() < at + Duration::days(200))
        .filter(Found::in_range)
        .min_by_key(|found| (found.instant() - at).abs())
        .map(Found::eclipse)
}

/// The eclipse whose penumbra is on the Earth at `at`, if there is one.
#[must_use]
pub fn on_earth_at(at: OffsetDateTime) -> Option<Eclipse> {
    // The penumbra is on the Earth for at most 6.2 hours of 1900 to 2100.
    let reach = Duration::hours(7);
    found_from(at - Duration::days(1))
        .take_while(|found| found.instant() < at + reach)
        .filter(|found| found.instant() > at - reach && found.in_range())
        .map(Found::eclipse)
        .find(|eclipse| eclipse.on_earth_at(at))
}

/// The eclipses whose peak falls in `year` in the zone `offset_at` gives for
/// an instant, in order.
#[must_use]
pub fn in_year(year: i32, offset_at: impl Fn(OffsetDateTime) -> UtcOffset) -> Vec<Eclipse> {
    let Ok(first) = time::Date::from_ordinal_date(year, 1) else {
        return Vec::new();
    };
    let start = first.midnight().assume_utc() - Duration::days(2);
    let end = start + Duration::days(370);
    found_from(start)
        .take_while(|found| found.instant() < end)
        .filter(|found| {
            let peak = found.instant();
            found.in_range() && peak.to_offset(offset_at(peak)).year() == year
        })
        .map(Found::eclipse)
        .collect()
}

/// What the library's global search reports of one eclipse.
#[derive(Clone, Copy)]
struct Found {
    kind: EclipseKind,
    peak: astro_time_t,
    latitude: f64,
    longitude: f64,
    covered: f64,
}

impl Found {
    /// The peak to the whole second, which is what the time setting and the
    /// panel show.
    fn instant(&self) -> OffsetDateTime {
        let exact = sky::instant_of_time(self.peak);
        let second = exact.replace_nanosecond(0).unwrap_or(exact);
        if exact.nanosecond() >= 500_000_000 {
            second + Duration::SECOND
        } else {
            second
        }
    }

    fn in_range(&self) -> bool {
        (EARLIEST..=LATEST).contains(&self.instant())
    }

    /// The eclipse with its contacts and its greatest point, which cost a
    /// scan of the shadow over the twelve hours around the peak.
    fn eclipse(self) -> Eclipse {
        let peak = self.instant();
        let (greatest, central_duration) = if self.kind == EclipseKind::Partial {
            let (latitude, longitude) = shadow_center(&sky::shadow_at(peak));
            let local = local_eclipse(self.peak, f64::from(latitude), f64::from(longitude));
            let greatest = Greatest {
                latitude,
                longitude,
                covered: local.map_or(0.0, |local| narrow(local.obscuration)),
            };
            (greatest, None)
        } else {
            let greatest = Greatest {
                latitude: narrow(self.latitude),
                longitude: narrow(self.longitude),
                covered: narrow(self.covered),
            };
            let duration = local_eclipse(self.peak, self.latitude, self.longitude)
                .filter(|local| local.kind != astro_eclipse_kind_t_ECLIPSE_PARTIAL)
                .map(|local| {
                    Duration::seconds_f64(
                        (local.total_end.time.ut - local.total_begin.time.ut) * 86_400.0,
                    )
                });
            (greatest, duration)
        };
        Eclipse {
            kind: self.kind,
            peak,
            contacts: contacts_around(self.peak.ut),
            central_duration: central_duration.filter(|duration| duration.is_positive()),
            greatest,
        }
    }
}

/// Successive eclipses, the first the earliest the library finds after
/// `start`. It walks the new Moons from there, so an eclipse whose peak is
/// after `start` and whose new Moon is before it is not among them: callers
/// start a day early.
fn found_from(start: OffsetDateTime) -> impl Iterator<Item = Found> {
    // SAFETY: Astronomy_SearchGlobalSolarEclipse is a pure C function that
    // takes a time value and returns a value type.
    #[allow(unsafe_code)]
    let first = unsafe { Astronomy_SearchGlobalSolarEclipse(time_of(start)) };
    std::iter::successors(found(first).map(canonical), |previous| {
        // SAFETY: as above, from the previous eclipse's peak.
        #[allow(unsafe_code)]
        let next = unsafe { Astronomy_NextGlobalSolarEclipse(previous.peak) };
        found(next).map(canonical)
    })
}

/// The eclipse `found` is, as the search from two days before its peak's UTC
/// date finds it. The library refines a peak to instants microseconds apart
/// from different starts, so every search goes through this one start, which
/// makes the same eclipse the same peak to the bit whichever search found it.
fn canonical(found: Found) -> Found {
    let peak = sky::instant_of_time(found.peak);
    let start = peak.date().midnight().assume_utc() - Duration::days(2);
    // SAFETY: as in `found_from`.
    #[allow(unsafe_code)]
    let again = unsafe { Astronomy_SearchGlobalSolarEclipse(time_of(start)) };
    self::found(again)
        .filter(|again| (again.peak.ut - found.peak.ut).abs() < 1.0)
        .unwrap_or(found)
}

fn found(result: astronomy_engine_bindings::astro_global_solar_eclipse_t) -> Option<Found> {
    if result.status != astro_status_t_ASTRO_SUCCESS {
        return None;
    }
    Some(Found {
        kind: kind_of(result.kind)?,
        peak: result.peak,
        latitude: result.latitude,
        longitude: result.longitude,
        covered: result.obscuration,
    })
}

fn kind_of(kind: astro_eclipse_kind_t) -> Option<EclipseKind> {
    [
        (astro_eclipse_kind_t_ECLIPSE_PARTIAL, EclipseKind::Partial),
        (astro_eclipse_kind_t_ECLIPSE_ANNULAR, EclipseKind::Annular),
        (astro_eclipse_kind_t_ECLIPSE_TOTAL, EclipseKind::Total),
    ]
    .into_iter()
    .find_map(|(library, ours)| (library == kind).then_some(ours))
}

/// The eclipse an observer at sea level at the given place sees nearest the
/// global peak.
fn local_eclipse(
    peak: astro_time_t,
    latitude: f64,
    longitude: f64,
) -> Option<astronomy_engine_bindings::astro_local_solar_eclipse_t> {
    let observer = astro_observer_t {
        latitude,
        longitude,
        height: 0.0,
    };
    // SAFETY: Astronomy_SearchLocalSolarEclipse is a pure C function that
    // takes value types and returns one.
    #[allow(unsafe_code)]
    let local = unsafe { Astronomy_SearchLocalSolarEclipse(time_of_ut(peak.ut - 0.2), observer) };
    (local.status == astro_status_t_ASTRO_SUCCESS && (local.peak.time.ut - peak.ut).abs() < 0.2)
        .then_some(local)
}

/// The scan's reach either side of the peak and its step, in days.
const SCAN_REACH: f64 = 0.25;
const SCAN_STEP: f64 = 2.0 / 1440.0;
/// How finely a contact is bisected, in days.
const CONTACT_PRECISION: f64 = 0.1 / 86_400.0;

/// The four contacts of the eclipse peaking at `peak_ut`: a scan at two minute
/// steps brackets each root of the two clearances, and bisection refines it.
fn contacts_around(peak_ut: f64) -> Contacts {
    let start = peak_ut - SCAN_REACH;
    let steps = (2.0 * SCAN_REACH / SCAN_STEP).round();
    let mut penumbra = Vec::new();
    let mut umbra = Vec::new();
    let mut before = (start, clearances(time_of_ut(start)));
    let mut step = 1.0;
    while step <= steps {
        let ut = start + step * SCAN_STEP;
        let after = (ut, clearances(time_of_ut(ut)));
        if (before.1.0 > 0.0) != (after.1.0 > 0.0) {
            penumbra.push(bisect(before.0, ut, |time| clearances(time).0));
        }
        if (before.1.1 > 0.0) != (after.1.1 > 0.0) {
            umbra.push(bisect(before.0, ut, |time| clearances(time).1));
        }
        before = after;
        step += 1.0;
    }
    let instant = |ut: f64| sky::instant_of_time(time_of_ut(ut));
    Contacts {
        p1: instant(penumbra.first().copied().unwrap_or(start)),
        u1: umbra.first().copied().map(instant),
        u4: umbra.last().copied().map(instant),
        p4: instant(penumbra.last().copied().unwrap_or(start + 2.0 * SCAN_REACH)),
    }
}

/// The root of `clearance` between two instants it differs in sign at.
fn bisect(mut low: f64, mut high: f64, clearance: impl Fn(astro_time_t) -> f64) -> f64 {
    let outside_low = clearance(time_of_ut(low)) > 0.0;
    while high - low > CONTACT_PRECISION {
        let middle = f64::midpoint(low, high);
        if (clearance(time_of_ut(middle)) > 0.0) == outside_low {
            low = middle;
        } else {
            high = middle;
        }
    }
    f64::midpoint(low, high)
}

fn time_of(at: OffsetDateTime) -> astro_time_t {
    let noon_2000 = time::macros::datetime!(2000-01-01 12:00 UTC);
    time_of_ut((at - noon_2000).as_seconds_f64() / 86_400.0)
}

fn time_of_ut(ut: f64) -> astro_time_t {
    // SAFETY: Astronomy_TimeFromDays is a pure C function that builds a value
    // type from a day count.
    #[allow(unsafe_code)]
    unsafe {
        Astronomy_TimeFromDays(ut)
    }
}

#[cfg(test)]
mod tests;
