use approx::assert_relative_eq;

use crate::scene::sun::sun_direction_from_time;

use super::*;

fn pinned_time() -> astro_time_t {
    make_time(2025, 1, 1, 0, 0, 0.0)
}

#[test]
fn world_rotation_is_orthonormal() {
    let rotation = compute_sky_state_from_time(pinned_time()).world_from_eqj;
    let identity = rotation.transpose() * rotation;
    let largest_error = identity
        .to_cols_array()
        .into_iter()
        .zip(Mat3::IDENTITY.to_cols_array())
        .map(|(actual, expected)| (actual - expected).abs())
        .fold(0.0_f32, f32::max);
    assert!(largest_error < 2.0e-6, "largest error was {largest_error}");
}

#[test]
fn world_rotation_has_positive_unit_determinant() {
    let rotation = compute_sky_state_from_time(pinned_time()).world_from_eqj;
    assert_relative_eq!(rotation.determinant(), 1.0, epsilon = 2.0e-6);
}

#[test]
fn production_sun_agrees_with_reference_path() {
    let time = pinned_time();
    let actual = compute_sky_state_from_time(time).sun_direction;
    let reference = sun_direction_from_time(time);
    let separation = actual.angle_between(reference).to_degrees();
    assert!(
        separation < 0.05,
        "separation was {separation} degrees: actual={actual:?}, reference={reference:?}"
    );
}

#[test]
fn polaris_lands_near_world_north() {
    let rotation = compute_sky_state_from_time(pinned_time()).world_from_eqj;
    let ra = (2.0_f32 + 31.0 / 60.0) * 15.0_f32.to_radians();
    let dec = 89.26_f32.to_radians();
    let polaris_eqj = Vec3::new(dec.cos() * ra.cos(), dec.cos() * ra.sin(), dec.sin());
    assert!((rotation * polaris_eqj).angle_between(Vec3::Y).to_degrees() < 1.0);
}

#[test]
fn jupiter_direction_matches_jpl_horizons() {
    let state = compute_sky_state_from_time(pinned_time());
    let jupiter = state
        .planets
        .iter()
        .find(|planet| planet.kind == PlanetKind::Jupiter)
        .expect("Jupiter is present");
    let ra = 71.503_92_f32.to_radians();
    let dec = 21.740_803_f32.to_radians();
    let expected_eqj = Vec3::new(dec.cos() * ra.cos(), dec.cos() * ra.sin(), dec.sin());
    let expected_world = state.world_from_eqj * expected_eqj;
    assert!(jupiter.direction.angle_between(expected_world).to_degrees() < 0.05);
}

/// A fixed time selects the instant it names, the fraction of its second
/// included.
#[test]
fn a_fixed_time_selects_the_instant_it_names() {
    let fixed = SceneTime::fixed(time::macros::datetime!(2025-06-21 12:00:30.5 UTC));
    let selected = compute_sky_state_at(&fixed, time::OffsetDateTime::UNIX_EPOCH);
    let expected = compute_sky_state_from_time(make_time(2025, 6, 21, 12, 0, 30.5));
    assert_eq!(selected, expected);
}

/// The Sun alone agrees with the whole sky's Sun.
#[test]
fn the_sun_alone_is_the_skys_sun() {
    let at = time::macros::datetime!(2026-06-21 07:30 UTC);
    let alone = sun_direction_at(at);
    let whole = compute_sky_state_for(at).sun_direction;
    assert!(alone.angle_between(whole) < 1e-5);
}

/// The seasons of 2026, against the published times to the minute: March
/// 20 14:46, June 21 08:24, September 23 00:05, December 21 20:50 UTC.
#[test]
fn the_seasons_of_a_year_are_its_equinoxes_and_solstices() {
    use time::macros::datetime;
    let found = seasons(2026).expect("2026 is in range");
    let published = [
        datetime!(2026-03-20 14:46 UTC),
        datetime!(2026-06-21 08:24 UTC),
        datetime!(2026-09-23 00:05 UTC),
        datetime!(2026-12-21 20:50 UTC),
    ];
    for (found, published) in found.iter().zip(published) {
        assert!(
            (*found - published).abs() < time::Duration::minutes(2),
            "{found} against {published}"
        );
    }
}

/// Live time reads the injected `now`, which is what lets the mock clock in
/// the soak test rotate the Earth for fourteen simulated days.
#[test]
fn live_time_follows_the_injected_now() {
    let now = time::OffsetDateTime::UNIX_EPOCH + time::Duration::days(20_000);
    let selected = compute_sky_state_at(&SceneTime::Live, now);
    let expected = compute_sky_state_from_time(make_time(
        now.year(),
        i32::from(u8::from(now.month())),
        i32::from(now.day()),
        i32::from(now.hour()),
        i32::from(now.minute()),
        f64::from(now.second()),
    ));
    assert_eq!(selected, expected);
}

/// Selenographic coordinates of the sub-Earth point, in degrees.
///
/// The direction from the Moon to the Earth, expressed in the Moon's own
/// body-fixed frame. Tidal lock puts it near the prime meridian at the
/// equator, and the libration is how far it wanders.
fn sub_earth_point(state: &MoonState) -> (f32, f32) {
    let eqj_from_body = state.world_from_eqj.transpose() * state.rotation;
    let toward_earth = eqj_from_body.transpose()
        * (state.world_from_eqj.transpose() * -state.position).normalize();
    (
        toward_earth.y.atan2(toward_earth.x).to_degrees(),
        toward_earth.z.asin().to_degrees(),
    )
}

/// The library's own libration model, which the tests compare against.
fn libration(time: astro_time_t) -> astronomy_engine_bindings::astro_libration_t {
    // SAFETY: Astronomy_Libration is a pure C function. The time value is
    // valid and the function returns a value type.
    #[allow(unsafe_code)]
    unsafe {
        astronomy_engine_bindings::Astronomy_Libration(time)
    }
}

/// The three quantities the Moon cases read, and none of the eleven
/// ephemeris calls per sample `compute_sky_state_from_time` spends on the
/// Sun and the five planets, which no case below looks at.
struct MoonState {
    world_from_eqj: Mat3,
    position: Vec3,
    rotation: Mat3,
}

fn moon_state_from_time(mut time: astro_time_t) -> MoonState {
    let world_from_eqj = rotation_world_from_eqj(&mut time);
    MoonState {
        world_from_eqj,
        position: moon_position_in_world(geo_moon(time), world_from_eqj),
        rotation: moon_rotation(&mut time, world_from_eqj),
    }
}

/// Twice a day over four years, which is about fifty lunations sampled at
/// every phase. Libration and lunar distance run on that cycle, so a finer
/// grid buys none of the cases below anything.
fn four_years_of_times() -> impl Iterator<Item = astro_time_t> {
    (2026..2030).flat_map(|year| {
        (1..=365).flat_map(move |doy| {
            let (month, day) = super::super::datetime::day_of_year_to_month_day(doy, year);
            [0, 12]
                .into_iter()
                .map(move |hour| make_time(year, i32::from(month), i32::from(day), hour, 0, 0.0))
        })
    })
}

/// Perigee and apogee bound the orbit, so a scale error in the AU
/// conversion or a direction taken for a position lands outside them.
#[test]
fn the_moon_orbits_between_fifty_five_and_sixty_four_earth_radii() {
    for time in four_years_of_times() {
        let distance = moon_state_from_time(time).position.length();
        assert!(
            (55.0..64.0).contains(&distance),
            "{distance} Earth radii at {}",
            time.ut
        );
    }
}

/// The scene's unit of length against the library's kilometers, which is
/// what [`EARTH_RADII_PER_AU`] and nothing else decides.
#[test]
fn the_moon_distance_agrees_with_the_librarys_kilometers() {
    for time in four_years_of_times().step_by(37) {
        let distance = moon_state_from_time(time).position.length();
        let km = f64::from(distance) * 6378.137;
        assert_relative_eq!(km, libration(time).dist_km, max_relative = 1.0e-5);
    }
}

/// The Moon passed in front of the Sun over North America on 2024-04-08,
/// with greatest eclipse at 18:17 UTC. A position wrong by a degree, in any
/// component, does not reproduce that.
#[test]
fn the_moon_covers_the_sun_at_the_2024_total_eclipse() {
    let state = compute_sky_state_from_time(make_time(2024, 4, 8, 18, 17, 0.0));
    let separation = state
        .moon_position
        .normalize()
        .angle_between(state.sun_direction)
        .to_degrees();
    assert!(separation < 0.6, "separation was {separation} degrees");
}

/// Tidal lock: the Earth stays over the Moon's prime meridian, and how far
/// it wanders is the optical libration, about eight degrees of longitude
/// and seven of latitude. A transposed rotation or a flipped spin sign
/// sends the sub-Earth point somewhere else entirely.
#[test]
fn the_sub_earth_point_stays_inside_the_libration_bounds() {
    for time in four_years_of_times() {
        let (longitude, latitude) = sub_earth_point(&moon_state_from_time(time));
        assert!(
            longitude.abs() < 8.5 && latitude.abs() < 7.5,
            "sub-Earth point at ({longitude}, {latitude}) at {}",
            time.ut
        );
    }
}

/// The same rotation against the library's own libration model, which is a
/// second implementation of the same quantity rather than a bound on it.
#[test]
fn the_sub_earth_point_agrees_with_the_library_libration() {
    for time in four_years_of_times().step_by(37) {
        let (longitude, latitude) = sub_earth_point(&moon_state_from_time(time));
        let libration = libration(time);
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the library reports libration in degrees"
        )]
        let (elon, elat) = (libration.elon as f32, libration.elat as f32);
        assert!(
            (longitude - elon).abs() < 0.1 && (latitude - elat).abs() < 0.1,
            "({longitude}, {latitude}) against the library's ({elon}, {elat}) at {}",
            time.ut
        );
    }
}

/// The Moon's rotation axis is inclined 1.54 degrees to the ecliptic pole,
/// which is the Cassini state it has been in for most of its history. A
/// pole taken with the wrong sign, or the body's axes read as rows rather
/// than columns, misses that by tens of degrees.
#[test]
fn the_moon_pole_sits_at_the_cassini_tilt_from_the_ecliptic_pole() {
    let obliquity = 23.439_291_f32.to_radians();
    let ecliptic_north = Vec3::new(0.0, -obliquity.sin(), obliquity.cos());
    for time in four_years_of_times().step_by(37) {
        let state = moon_state_from_time(time);
        let eqj_from_body = state.world_from_eqj.transpose() * state.rotation;
        let tilt = eqj_from_body
            .z_axis
            .angle_between(ecliptic_north)
            .to_degrees();
        assert!((1.0..2.1).contains(&tilt), "tilt was {tilt} degrees");
    }
}

#[test]
fn venus_is_brighter_than_magnitude_negative_three() {
    let state = compute_sky_state_from_time(pinned_time());
    let venus = state
        .planets
        .iter()
        .find(|planet| planet.kind == PlanetKind::Venus)
        .expect("Venus is present");
    assert!(venus.magnitude < -3.0, "magnitude was {}", venus.magnitude);
}
