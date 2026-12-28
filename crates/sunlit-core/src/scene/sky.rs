//! Per-frame astronomical state shared by sky renderers.

use astronomy_engine_bindings::{
    Astronomy_GeoMoon, Astronomy_GeoVector, Astronomy_Illumination, Astronomy_Rotation_EQJ_EQD,
    Astronomy_RotationAxis, Astronomy_SiderealTime, astro_aberration_t_ABERRATION, astro_body_t,
    astro_body_t_BODY_JUPITER, astro_body_t_BODY_MARS, astro_body_t_BODY_MERCURY,
    astro_body_t_BODY_MOON, astro_body_t_BODY_SATURN, astro_body_t_BODY_SUN,
    astro_body_t_BODY_VENUS, astro_status_t, astro_status_t_ASTRO_SUCCESS, astro_time_t,
    astro_vector_t,
};
use glam::{DMat3, DVec3, Mat3, Vec3};

use super::eclipse::ShadowAxis;
use super::scene_time::SceneTime;
use super::sun::make_time;

/// A naked eye planet rendered by the sky sprite pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanetKind {
    Mercury,
    Venus,
    Mars,
    Jupiter,
    Saturn,
}

/// The apparent state of a planet at one observation time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlanetState {
    pub kind: PlanetKind,
    /// Geocentric direction in the renderer's world frame.
    pub direction: Vec3,
    /// Apparent visual magnitude as seen from Earth.
    pub magnitude: f32,
}

/// Astronomy values that are computed together for one rendered frame.
#[derive(Clone, Debug, PartialEq)]
pub struct SkyState {
    /// Rotation from the J2000 mean equatorial frame into renderer world space.
    pub world_from_eqj: Mat3,
    /// Geocentric sun direction in renderer world space.
    pub sun_direction: Vec3,
    /// The five naked eye planets in stable display order.
    pub planets: [PlanetState; 5],
    /// Geocentric moon position in renderer world space, in Earth radii.
    ///
    /// A position rather than a direction, because the Moon is the one thing in
    /// the sky near enough for the camera's own displacement to matter: every
    /// frame measures its direction and its apparent size from the eye, which
    /// is what makes parallax and apparent size exact for free.
    pub moon_position: Vec3,
    /// Rotation from the Moon's IAU body-fixed frame into renderer world space.
    pub moon_rotation: Mat3,
    /// The Moon's shadow: its axis from the Sun through the Moon, in the
    /// same frame and units as `moon_position`.
    pub shadow: ShadowAxis,
}

const PLANETS: [(PlanetKind, astro_body_t); 5] = [
    (PlanetKind::Mercury, astro_body_t_BODY_MERCURY),
    (PlanetKind::Venus, astro_body_t_BODY_VENUS),
    (PlanetKind::Mars, astro_body_t_BODY_MARS),
    (PlanetKind::Jupiter, astro_body_t_BODY_JUPITER),
    (PlanetKind::Saturn, astro_body_t_BODY_SATURN),
];

/// Compute all astronomy inputs for a scene at an injected UTC time.
pub fn compute_sky_state_at(scene_time: &SceneTime, now_utc: time::OffsetDateTime) -> SkyState {
    compute_sky_state_for(scene_time.instant(now_utc))
}

/// Compute all astronomy inputs for one instant.
pub fn compute_sky_state_for(at: time::OffsetDateTime) -> SkyState {
    compute_sky_state_from_time(time_for_instant(at))
}

/// The Sun's direction alone at `at`, in the renderer's world frame, for
/// whoever needs the light and not the sky: the time bar shades its day from
/// it, 48 times per redraw.
#[must_use]
pub fn sun_direction_at(at: time::OffsetDateTime) -> Vec3 {
    let mut time = time_for_instant(at);
    let world_from_eqj = rotation_world_from_eqj(&mut time);
    body_direction(astro_body_t_BODY_SUN, time, world_from_eqj)
}

/// The March equinox, the June solstice, the September equinox and the
/// December solstice of `year`, in that order, or `None` for a year the
/// ephemeris does not answer for.
#[must_use]
pub fn seasons(year: i32) -> Option<[time::OffsetDateTime; 4]> {
    // SAFETY: Astronomy_Seasons is a pure C function that searches the Sun's
    // ecliptic longitude for one year and returns a value type.
    #[allow(unsafe_code)]
    let found = unsafe { astronomy_engine_bindings::Astronomy_Seasons(year) };
    if found.status != astronomy_engine_bindings::astro_status_t_ASTRO_SUCCESS {
        return None;
    }
    Some(
        [
            found.mar_equinox,
            found.jun_solstice,
            found.sep_equinox,
            found.dec_solstice,
        ]
        .map(instant_of_time),
    )
}

/// An Astronomy Engine time as an instant: its `ut` counts days from noon
/// on the first of January 2000.
pub(crate) fn instant_of_time(time: astro_time_t) -> time::OffsetDateTime {
    let noon_2000 = time::macros::datetime!(2000-01-01 12:00 UTC);
    noon_2000 + time::Duration::seconds_f64(time.ut * 86_400.0)
}

/// Compute all astronomy inputs for a scene using the current UTC time.
pub fn compute_sky_state(scene_time: &SceneTime) -> SkyState {
    compute_sky_state_at(scene_time, time::OffsetDateTime::now_utc())
}

/// Compute the sky state from an Astronomy Engine time value.
pub(crate) fn compute_sky_state_from_time(mut time: astro_time_t) -> SkyState {
    let world_from_eqj = rotation_world_from_eqj(&mut time);
    let sun = geo_vector(astro_body_t_BODY_SUN, time);
    let moon = geo_moon(time);
    let sun_direction = direction_in_world(sun, world_from_eqj);
    let planets = PLANETS.map(|(kind, body)| PlanetState {
        kind,
        direction: body_direction(body, time, world_from_eqj),
        magnitude: body_magnitude(body, time),
    });
    let moon_position = moon_position_in_world(moon, world_from_eqj);

    SkyState {
        world_from_eqj,
        sun_direction,
        planets,
        moon_position,
        moon_rotation: moon_rotation(&mut time, world_from_eqj),
        shadow: shadow_in_world(sun, moon, moon_position, world_from_eqj),
    }
}

/// The Moon's shadow alone at `at`, as [`SkyState::shadow`] has it, for
/// whoever needs where the shadow is and not the sky.
#[must_use]
pub fn shadow_at(at: time::OffsetDateTime) -> ShadowAxis {
    let mut time = time_for_instant(at);
    let world_from_eqj = rotation_world_from_eqj(&mut time);
    let sun = geo_vector(astro_body_t_BODY_SUN, time);
    let moon = geo_moon(time);
    shadow_in_world(
        sun,
        moon,
        moon_position_in_world(moon, world_from_eqj),
        world_from_eqj,
    )
}

/// The shadow's axis taken in f64 from the Sun's vector before it is
/// normalized and the Moon's, and turned into world space with the rest.
fn shadow_in_world(
    sun: astro_vector_t,
    moon: astro_vector_t,
    moon_position: Vec3,
    world_from_eqj: Mat3,
) -> ShadowAxis {
    let sun_to_moon = (dvec3_of(moon) - dvec3_of(sun)) * f64::from(EARTH_RADII_PER_AU);
    let axis = sun_to_moon.normalize();
    ShadowAxis {
        moon: moon_position,
        axis: (world_from_eqj * Vec3::new(f32_of(axis.x), f32_of(axis.y), f32_of(axis.z)))
            .normalize(),
        moon_to_sun: f32_of(sun_to_moon.length()),
    }
}

/// The Moon's shadow axis at `time` in f64 throughout, for the contact
/// search, whose roots the f32 frame would blur: the Moon's center and the
/// axis's direction in world space in Earth radii, and the distance from the
/// Moon to the Sun.
pub(crate) fn shadow_f64(mut time: astro_time_t) -> (DVec3, DVec3, f64) {
    let world_from_eqj = rotation_world_from_eqj_f64(&mut time);
    let sun = dvec3_of(geo_vector(astro_body_t_BODY_SUN, time)) * f64::from(EARTH_RADII_PER_AU);
    let moon = dvec3_of(geo_moon(time)) * f64::from(EARTH_RADII_PER_AU);
    let sun_to_moon = moon - sun;
    (
        world_from_eqj * moon,
        world_from_eqj * sun_to_moon.normalize(),
        sun_to_moon.length(),
    )
}

/// Earth radii per astronomical unit.
///
/// The scene's unit of length is the Earth's equatorial radius (6378.137 km),
/// which is what the camera distances and the atmosphere shells are in, so this
/// is 1 AU expressed in those.
pub(crate) const EARTH_RADII_PER_AU: f32 = 23_454.8;

/// Fail with the entry point's own name when a call reports one.
///
/// Every function below can only report a failure for a body it was not given
/// one of, and every body here is a compile-time constant, so this is
/// unreachable in practice. Naming the call is what would make it findable.
///
/// `#[track_caller]` so the panic points at the entry point rather than at
/// this line, which is where it pointed when each of them carried its own
/// assert.
#[track_caller]
fn checked(status: astro_status_t, what: &str) {
    assert_eq!(status, astro_status_t_ASTRO_SUCCESS, "{what} failed");
}

/// The library computes in f64 and the renderer draws in f32. Every narrowing
/// of a returned value goes through here, which is what keeps the suppression
/// to one site instead of one per entry point.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the one place the library's f64 becomes the renderer's f32"
)]
fn f32_of(value: f64) -> f32 {
    value as f32
}

/// A returned vector in the renderer's precision.
fn vec3_of(v: astro_vector_t) -> Vec3 {
    Vec3::new(f32_of(v.x), f32_of(v.y), f32_of(v.z))
}

/// A returned vector at the library's own precision.
fn dvec3_of(v: astro_vector_t) -> DVec3 {
    DVec3::new(v.x, v.y, v.z)
}

/// One row of a returned rotation matrix, likewise.
fn vec3_of_row(row: [f64; 3]) -> Vec3 {
    Vec3::new(f32_of(row[0]), f32_of(row[1]), f32_of(row[2]))
}

/// The Moon's geocentric position in the J2000 frame, in AU.
fn geo_moon(time: astro_time_t) -> astro_vector_t {
    // SAFETY: Astronomy_GeoMoon is a pure C function. The time value is valid
    // and the function returns a value type with no retained references.
    #[allow(unsafe_code)]
    let vector = unsafe { Astronomy_GeoMoon(time) };
    checked(vector.status, "Astronomy_GeoMoon");
    vector
}

/// The Moon's geocentric position in world space, in Earth radii.
fn moon_position_in_world(vector: astro_vector_t, rotation: Mat3) -> Vec3 {
    rotation * (vec3_of(vector) * EARTH_RADII_PER_AU)
}

/// The rotation that takes the Moon's body-fixed frame into world space.
///
/// The IAU model gives a north pole direction and a spin angle, and the spin is
/// measured east along the body's equator from the ascending node of that
/// equator on the J2000 equator. So the node is the zero of longitude before
/// the spin is applied, the spin carries the prime meridian to where it
/// actually points, and the body's own axes follow from the two.
fn moon_rotation(time: &mut astro_time_t, world_from_eqj: Mat3) -> Mat3 {
    // SAFETY: Astronomy_RotationAxis only reads and updates the valid time
    // value passed by pointer, and returns a value type.
    #[allow(unsafe_code)]
    let axis = unsafe { Astronomy_RotationAxis(astro_body_t_BODY_MOON, std::ptr::from_mut(time)) };
    checked(axis.status, "Astronomy_RotationAxis");
    let pole = vec3_of(axis.north).normalize();
    let node = Vec3::Z.cross(pole);
    // A pole on the J2000 pole itself leaves the node undefined; the Moon's is
    // 66 degrees away from it and the fallback is never taken.
    let node = if node.length() > 1e-6 {
        node.normalize()
    } else {
        Vec3::X
    };
    let spin = f32_of(axis.spin).to_radians();
    let prime_meridian = node * spin.cos() + pole.cross(node) * spin.sin();
    let eqj_from_body = Mat3::from_cols(prime_meridian, pole.cross(prime_meridian), pole);
    world_from_eqj * eqj_from_body
}

fn rotation_world_from_eqj(time: &mut astro_time_t) -> Mat3 {
    // SAFETY: Both functions only read or update the valid time value passed
    // by pointer and return value types with no retained references.
    #[allow(unsafe_code)]
    let (rotation, gast_hours) = unsafe {
        (
            Astronomy_Rotation_EQJ_EQD(std::ptr::from_mut(time)),
            Astronomy_SiderealTime(std::ptr::from_mut(time)),
        )
    };
    checked(rotation.status, "Astronomy_Rotation_EQJ_EQD");

    let eqd_from_eqj = Mat3::from_cols(
        vec3_of_row(rotation.rot[0]),
        vec3_of_row(rotation.rot[1]),
        vec3_of_row(rotation.rot[2]),
    );
    let earth_fixed_from_eqd = Mat3::from_rotation_z(-(f32_of(gast_hours) * 15.0).to_radians());
    let world_from_earth_fixed = Mat3::from_cols(Vec3::Z, Vec3::X, Vec3::Y);

    world_from_earth_fixed * earth_fixed_from_eqd * eqd_from_eqj
}

/// The same rotation in f64, built the same way.
fn rotation_world_from_eqj_f64(time: &mut astro_time_t) -> DMat3 {
    // SAFETY: as in `rotation_world_from_eqj`.
    #[allow(unsafe_code)]
    let (rotation, gast_hours) = unsafe {
        (
            Astronomy_Rotation_EQJ_EQD(std::ptr::from_mut(time)),
            Astronomy_SiderealTime(std::ptr::from_mut(time)),
        )
    };
    checked(rotation.status, "Astronomy_Rotation_EQJ_EQD");

    let eqd_from_eqj = DMat3::from_cols(
        DVec3::from_array(rotation.rot[0]),
        DVec3::from_array(rotation.rot[1]),
        DVec3::from_array(rotation.rot[2]),
    );
    let earth_fixed_from_eqd = DMat3::from_rotation_z(-(gast_hours * 15.0).to_radians());
    let world_from_earth_fixed = DMat3::from_cols(DVec3::Z, DVec3::X, DVec3::Y);

    world_from_earth_fixed * earth_fixed_from_eqd * eqd_from_eqj
}

/// A body's aberrated geocentric vector in the J2000 frame, in AU.
fn geo_vector(body: astro_body_t, time: astro_time_t) -> astro_vector_t {
    // SAFETY: Astronomy_GeoVector is a pure C function. The body constants and
    // time value are valid, and the function returns a value type.
    #[allow(unsafe_code)]
    let vector = unsafe { Astronomy_GeoVector(body, time, astro_aberration_t_ABERRATION) };
    checked(vector.status, "Astronomy_GeoVector");
    vector
}

fn direction_in_world(vector: astro_vector_t, rotation: Mat3) -> Vec3 {
    (rotation * vec3_of(vector).normalize()).normalize()
}

fn body_direction(body: astro_body_t, time: astro_time_t, rotation: Mat3) -> Vec3 {
    direction_in_world(geo_vector(body, time), rotation)
}

fn body_magnitude(body: astro_body_t, time: astro_time_t) -> f32 {
    // SAFETY: Astronomy_Illumination is a pure C function. The body constants
    // and time value are valid, and the function returns a value type.
    #[allow(unsafe_code)]
    let illumination = unsafe { Astronomy_Illumination(body, time) };
    checked(illumination.status, "Astronomy_Illumination");
    f32_of(illumination.mag)
}

pub(crate) fn time_for_instant(at: time::OffsetDateTime) -> astro_time_t {
    let at = super::month::CivilTime::of(at);
    make_time(
        at.year,
        i32::from(at.month),
        i32::from(at.day),
        at.hour,
        at.minute,
        at.second,
    )
}

#[cfg(test)]
mod tests;
