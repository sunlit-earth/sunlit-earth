use std::f32::consts::PI;

use glam::DVec3;
use time::macros::datetime;
use time::{Duration, OffsetDateTime, UtcOffset};

use super::ground::axis_point;
use super::light::rings_left;
use super::search::{Found, found_from};
use super::*;
use crate::scene::disk_occlusion::overlap_area;
use crate::scene::scene_time::{EARLIEST, LATEST};
use crate::scene::sky;

fn sky_shadow(at: OffsetDateTime) -> ShadowAxis {
    sky::shadow_at(at)
}

fn eclipse_near(at: OffsetDateTime) -> Eclipse {
    nearest(at).expect("an eclipse near the date")
}

/// The point on the ellipsoid at a geodetic latitude and longitude.
fn ground(latitude: f32, longitude: f32) -> Vec3 {
    let (lat, lon) = (latitude.to_radians(), longitude.to_radians());
    surface_point(
        Vec3::new(lat.cos() * lon.sin(), lat.sin(), lat.cos() * lon.cos()),
        0.0,
    )
}

/// Great circle distance in kilometers on a sphere of the mean radius.
fn km_apart(a: (f32, f32), b: (f64, f64)) -> f64 {
    let (lat1, lon1) = (f64::from(a.0).to_radians(), f64::from(a.1).to_radians());
    let (lat2, lon2) = (b.0.to_radians(), b.1.to_radians());
    let cosine = lat1.sin() * lat2.sin() + lat1.cos() * lat2.cos() * (lon1 - lon2).cos();
    cosine.clamp(-1.0, 1.0).acos() * 6371.0
}

fn degrees_apart(a: (f32, f32), b: (f32, f32)) -> f64 {
    km_apart(a, (f64::from(b.0), f64::from(b.1))) / 6371.0 * 180.0 / std::f64::consts::PI
}

/// Points across the shadow at the depth of its ground point: from the
/// axis outward past the penumbra's edge.
fn across_the_shadow(shadow: &ShadowAxis, steps: u16, reach: f32) -> Vec<(f32, Vec3)> {
    let center = ground(shadow_center(shadow).0, shadow_center(shadow).1);
    let on_axis = shadow.moon + (center - shadow.moon).dot(shadow.axis) * shadow.axis;
    let sideways = shadow.axis.cross(Vec3::Y).normalize();
    (0..=steps)
        .map(|step| {
            let offset = reach * f32::from(step) / f32::from(steps);
            (offset, on_axis + offset * sideways)
        })
        .collect()
}

#[test]
fn light_left_is_one_outside_the_penumbra_and_behind_the_moon() {
    let shadow = sky_shadow(eclipse_near(datetime!(2024-04-08 12:00 UTC)).peak);
    assert!((light_left(&shadow, shadow.moon - shadow.axis) - 1.0).abs() < f32::EPSILON);
    for (offset, point) in across_the_shadow(&shadow, 10, 3.0) {
        if offset > 0.7 {
            assert!(
                (light_left(&shadow, point) - 1.0).abs() < f32::EPSILON,
                "{offset} Earth radii off the axis"
            );
        }
    }
    let far = sky_shadow(datetime!(2024-04-22 18:00 UTC));
    assert!((light_left(&far, ground(0.0, 0.0)) - 1.0).abs() < f32::EPSILON);
}

#[test]
fn the_light_falls_monotonically_to_nothing_on_a_total_eclipse_axis() {
    let shadow = sky_shadow(eclipse_near(datetime!(2024-04-08 12:00 UTC)).peak);
    let line = across_the_shadow(&shadow, 200, 0.7);
    assert!(light_left(&shadow, line[0].1) < 1e-6, "the axis is lit");
    for pair in line.windows(2) {
        assert!(
            light_left(&shadow, pair[1].1) >= light_left(&shadow, pair[0].1),
            "the light falls outward at {} Earth radii",
            pair[1].0
        );
    }
    assert!(light_left(&shadow, line[200].1) > 0.999);
}

#[test]
fn the_antumbras_center_is_lit_and_darker_than_around_it() {
    let shadow = sky_shadow(eclipse_near(datetime!(2023-10-14 12:00 UTC)).peak);
    let line = across_the_shadow(&shadow, 100, 0.7);
    let center = light_left(&shadow, line[0].1);
    assert!(
        center > 0.0 && center < 0.2,
        "{center} at the antumbra's center"
    );
    for pair in line.windows(2) {
        // Inside the antumbra the light is flat up to rounding.
        assert!(light_left(&shadow, pair[1].1) >= light_left(&shadow, pair[0].1) - 1e-5);
    }
}

/// The area two circles share, worked from first principles in f64.
fn lens_f64(r0: f64, r1: f64, d: f64) -> f64 {
    if d >= r0 + r1 {
        0.0
    } else if d <= (r0 - r1).abs() {
        std::f64::consts::PI * r0.min(r1).powi(2)
    } else {
        let a0 = ((d * d + r0 * r0 - r1 * r1) / (2.0 * d * r0)).acos();
        let a1 = ((d * d + r1 * r1 - r0 * r0) / (2.0 * d * r1)).acos();
        let kite = 0.5 * ((-d + r0 + r1) * (d + r0 - r1) * (d - r0 + r1) * (d + r0 + r1)).sqrt();
        r0 * r0 * a0 + r1 * r1 * a1 - kite
    }
}

/// The Moon's radius and its separation from the Sun's center, in the
/// Sun's radii, seen from `point`, in f64; `None` behind the Moon.
fn disks_f64(shadow: &ShadowAxis, point: Vec3) -> Option<(f64, f64)> {
    let (moon, axis, moon_to_sun) = (
        DVec3::from(shadow.moon),
        DVec3::from(shadow.axis),
        f64::from(shadow.moon_to_sun),
    );
    let past = DVec3::from(point) - moon;
    let depth = past.dot(axis);
    if depth <= 0.0 {
        return None;
    }
    let off_axis = (past - depth * axis).length();
    let sep = (off_axis / depth).atan() - (off_axis / (depth + moon_to_sun)).atan();
    let rm = (MOON_RADIUS_F64 / past.length()).asin();
    let rs = (SUN_RADIUS_F64 / (past + moon_to_sun * axis).length()).asin();
    Some((rm / rs, sep / rs))
}

/// The light a Moon of radius `moon` leaves at `separation` of a Sun of
/// radius 1 under the 550 nm law, split into `rings` rings of equal width
/// in `mu` with the law's exact weights: the rule itself at four, a fine
/// integration at a thousand.
fn rings_left_f64(rings: u16, moon: f64, separation: f64) -> f64 {
    let integral = |mu: f64| mu * mu * (0.3 + mu * (0.62 - 0.115 * mu));
    let radius = |mu: f64| (1.0 - mu * mu).sqrt();
    let mu = |ring: u16| 1.0 - f64::from(ring) / f64::from(rings);
    let covered: f64 = (0..rings)
        .map(|ring| {
            let (inner, outer) = (radius(mu(ring)), radius(mu(ring + 1)));
            let area = std::f64::consts::PI * (outer * outer - inner * inner);
            let shared = lens_f64(outer, moon, separation) - lens_f64(inner, moon, separation);
            (integral(mu(ring)) - integral(mu(ring + 1))) / integral(1.0) * shared / area
        })
        .sum();
    (1.0 - covered).clamp(0.0, 1.0)
}

#[test]
fn light_left_in_f32_agrees_with_an_f64_reference_through_the_umbra() {
    for at in [
        datetime!(2024-04-08 12:00 UTC),
        datetime!(2023-10-14 12:00 UTC),
    ] {
        let shadow = sky_shadow(eclipse_near(at).peak);
        for (offset, point) in across_the_shadow(&shadow, 400, 0.8) {
            let (moon, separation) = disks_f64(&shadow, point).expect("past the Moon");
            let light = f64::from(light_left(&shadow, point));
            let light_f64 = rings_left_f64(4, moon, separation);
            let area = f64::from(area_left(&shadow, point));
            let area_f64 = 1.0 - lens_f64(1.0, moon, separation) / std::f64::consts::PI;
            assert!(
                (light - light_f64).abs() < 1e-3 && (area - area_f64).abs() < 1e-3,
                "light {light} against {light_f64}, area {area} against {area_f64}, \
                 at {offset} Earth radii at {at}"
            );
        }
    }
}

/// Separations from the axis to just past the penumbra's edge.
fn separations(moon: f32) -> impl Iterator<Item = f32> {
    const STEPS: u16 = 4000;
    (0..=STEPS).map(move |step| (1.0 + moon) * 1.01 * f32::from(step) / f32::from(STEPS))
}

#[test]
fn the_limb_darkened_light_follows_the_law_and_falls_below_the_area_near_the_umbra() {
    let rings = limb_rings();
    for moon in [0.92_f32, 1.0, 1.08] {
        let mut previous = 0.0_f32;
        for separation in separations(moon) {
            let light = rings_left(&rings, moon, separation);
            let fine = rings_left_f64(1000, f64::from(moon), f64::from(separation));
            assert!(
                (f64::from(light) - fine).abs() < 0.006,
                "{light} against the law's {fine} at a Moon of {moon} and {separation}"
            );
            assert!(light >= previous - 1e-6, "the light falls at {separation}");
            previous = light;
            if separation >= 1.0 + moon {
                assert!((light - 1.0).abs() < f32::EPSILON, "{light} past the edge");
            }
            if separation <= moon - 1.0 {
                assert!(light < 1e-6, "{light} inside the umbra at {separation}");
            }
            let area = 1.0 - overlap_area(1.0, moon, separation) / PI;
            if area > 1e-4 && area < 0.3 {
                assert!(
                    light < area,
                    "{light} above the area's {area} at a Moon of {moon} and {separation}"
                );
            }
        }
    }
}

#[test]
fn the_mapping_runs_from_the_umbra_to_full_light_at_the_reach_without_a_step() {
    const STEPS: u16 = 60_000;
    for (umbra, reach, falloff) in [
        (0.0, 1.0, 0.5),
        (0.2, 0.4, 2.0),
        (0.5, 0.05, 0.45),
        (0.1, 0.7, 3.0),
    ] {
        let look = ShadowLook {
            strength: 1.0,
            umbra,
            reach,
            falloff,
            darkest: 0.0,
        };
        approx::assert_relative_eq!(look.drawn(0.0), umbra);
        approx::assert_relative_eq!(look.drawn(reach), 1.0);
        approx::assert_relative_eq!(look.drawn(1.0), 1.0);
        let mut previous = look.drawn(0.0);
        for step in 1..=STEPS {
            let drawn = look.drawn(f32::from(step) / f32::from(STEPS));
            assert!(
                drawn >= previous - 1e-6 && drawn - previous < 0.05,
                "{previous} to {drawn} at step {step} of {look:?}"
            );
            previous = drawn;
        }
        let none = ShadowLook {
            strength: 0.0,
            ..look
        };
        for light in [0.0, 0.01, 0.3, 1.0] {
            assert!((none.shade(light) - 1.0).abs() < f32::EPSILON, "{look:?}");
        }
    }
}

#[test]
fn the_darkest_place_keeps_its_light_whatever_the_kind_of_eclipse() {
    let look = ShadowLook {
        strength: 1.0,
        umbra: 0.05,
        reach: 0.13,
        falloff: 0.6,
        darkest: 0.0,
    };
    for (at, least, most) in [
        (datetime!(2024-04-08 12:00 UTC), 0.0, 1e-5),
        (datetime!(2027-02-06 12:00 UTC), 0.05, 0.15),
        (datetime!(2025-03-29 12:00 UTC), 0.02, 0.5),
    ] {
        let peak = nearest(at).unwrap().peak;
        let darkest = darkest_light(&crate::scene::sky::shadow_at(peak));
        assert!((least..=most).contains(&darkest), "{darkest} at {at}");
        let adapted = look.adapted_to(darkest);
        let physical = 0.05 + 0.95 * darkest.powf(1.0 / 2.2);
        approx::assert_relative_eq!(adapted.drawn(darkest), physical);
        approx::assert_relative_eq!(adapted.drawn(1.0), 1.0);
        assert!(adapted.drawn(darkest + 0.05) > physical + 0.05);
    }
    assert!(look.adapted_to(1.0).drawn(1.0) > 0.999);
}

#[test]
fn a_surface_point_lies_on_the_ellipsoid_near_its_normal() {
    let pole = surface_point(Vec3::Y, 0.0);
    let equator = surface_point(Vec3::X, 0.0);
    approx::assert_relative_eq!(
        f64::from(pole.length()),
        EQUATORIAL_RADIUS_F64 * POLAR_RATIO,
        max_relative = 1e-6
    );
    approx::assert_relative_eq!(equator.length(), EQUATORIAL_RADIUS, max_relative = 1e-6);
    for step in 0..=90_u8 {
        let lat = f32::from(step).to_radians();
        let n = Vec3::new(lat.cos(), lat.sin(), 0.0);
        let point = surface_point(n, 0.0);
        assert!(
            point.angle_between(n).to_degrees() < 0.2,
            "{step} degrees: {}",
            point.angle_between(n).to_degrees()
        );
    }
}

/// The day, the map's Delta T in seconds, and P1, U1, U4 and P4 in the
/// map's UT.
type MapContacts = ((i32, u8, u8), f64, [Option<&'static str>; 4]);

/// Espenak's maps, <https://eclipse.gsfc.nasa.gov/SEplot/SEplot2001/>,
/// read 2026-10-29.
const NASA_CONTACTS: [MapContacts; 6] = [
    (
        (2023, 10, 14),
        80.7,
        [
            Some("15:03:38.4"),
            Some("16:09:59.1"),
            Some("19:48:53.5"),
            Some("20:55:06.9"),
        ],
    ),
    (
        (2024, 4, 8),
        81.2,
        [
            Some("15:42:07.0"),
            Some("16:38:44.4"),
            Some("19:55:29.1"),
            Some("20:52:13.8"),
        ],
    ),
    (
        (2025, 3, 29),
        82.3,
        [Some("08:50:34.9"), None, None, Some("12:43:36.2")],
    ),
    (
        (2026, 2, 17),
        83.2,
        [
            Some("09:56:14.4"),
            Some("11:42:37.6"),
            Some("12:41:21.0"),
            Some("14:27:29.8"),
        ],
    ),
    (
        (2026, 8, 12),
        83.8,
        [
            Some("15:34:01.1"),
            Some("16:57:54.1"),
            Some("18:33:57.4"),
            Some("19:57:47.6"),
        ],
    ),
    (
        (2027, 8, 2),
        84.8,
        [
            Some("07:30:00.3"),
            Some("08:23:16.1"),
            Some("11:49:44.4"),
            Some("12:42:59.6"),
        ],
    ),
];

fn seconds_of(hms: &str) -> f64 {
    let parts: Vec<f64> = hms.split(':').map(|part| part.parse().unwrap()).collect();
    parts[0] * 3600.0 + parts[1] * 60.0 + parts[2]
}

/// The contacts against NASA's, NASA's times moved onto Astronomy
/// Engine's Delta T: the maps were drawn under a Delta T predicted then.
#[test]
fn the_contacts_agree_with_nasas_maps() {
    for ((year, month, day), map_delta_t, times) in NASA_CONTACTS {
        let date = time::Date::from_calendar_date(year, month.try_into().unwrap(), day)
            .unwrap()
            .midnight()
            .assume_utc();
        let found = found_from(date - Duration::days(1))
            .next()
            .expect("an eclipse");
        let eclipse = found.eclipse();
        let library_delta_t = (found.peak.tt - found.peak.ut) * 86_400.0;
        let ours = [
            Some(eclipse.contacts.p1),
            eclipse.contacts.u1,
            eclipse.contacts.u4,
            Some(eclipse.contacts.p4),
        ];
        for (index, (ours, nasa)) in ours.iter().zip(times).enumerate() {
            assert_eq!(ours.is_some(), nasa.is_some(), "contact {index} of {date}");
            let (Some(ours), Some(nasa)) = (ours, nasa) else {
                continue;
            };
            let nasa = seconds_of(nasa) + map_delta_t - library_delta_t;
            let ours = (*ours - date).as_seconds_f64();
            assert!(
                (ours - nasa).abs() < 15.0,
                "contact {index} of {date}: {:+.1} s from NASA's",
                ours - nasa
            );
        }
    }
}

fn eclipses_between(first_year: i32, last_year: i32) -> Vec<Eclipse> {
    (first_year..=last_year)
        .flat_map(|year| in_year(year, |_| UtcOffset::UTC))
        .collect()
}

#[test]
fn the_contacts_are_in_order_around_the_peak() {
    for eclipse in eclipses_between(2020, 2030) {
        let c = eclipse.contacts;
        assert!(c.p1 < eclipse.peak && eclipse.peak < c.p4, "{eclipse:?}");
        assert_eq!(c.u1.is_some(), c.u4.is_some(), "{eclipse:?}");
        if let (Some(u1), Some(u4)) = (c.u1, c.u4) {
            assert!(c.p1 < u1 && u1 < u4 && u4 < c.p4, "{eclipse:?}");
        }
        if eclipse.kind != EclipseKind::Partial {
            assert!(
                c.u1.is_some(),
                "a central eclipse without an umbra: {eclipse:?}"
            );
        }
    }
}

#[test]
fn next_and_previous_are_inverse() {
    let eclipses = eclipses_between(2020, 2030);
    assert!(eclipses.len() > 20);
    for pair in eclipses.windows(2) {
        assert_eq!(next_after(pair[0].peak).map(|e| e.peak), Some(pair[1].peak));
        assert_eq!(
            previous_before(pair[1].peak).map(|e| e.peak),
            Some(pair[0].peak)
        );
    }
}

#[test]
fn every_search_finds_an_eclipse_at_the_same_peak() {
    let all: Vec<Found> = found_from(EARLIEST - Duration::days(2))
        .take_while(|found| found.instant() < LATEST)
        .collect();
    assert!(all.len() > 400);
    for found in &all {
        let peak = found.instant();
        for back in [200, 30, 7, 2, 1] {
            let again = found_from(peak - Duration::days(back))
                .take_while(|other| other.instant() < peak + Duration::days(1))
                .find(|other| (other.instant() - peak).abs() < Duration::days(1))
                .unwrap_or_else(|| panic!("{peak} not found from {back} days back"));
            assert_eq!(
                again.peak.ut.to_bits(),
                found.peak.ut.to_bits(),
                "{peak} from {back} days back"
            );
        }
    }
}

#[test]
fn next_and_previous_take_an_eclipse_peaking_within_the_hour() {
    let peak = eclipse_near(datetime!(2026-08-12 12:00 UTC)).peak;
    assert_eq!(peak.date(), time::macros::date!(2026 - 08 - 12));
    let before = datetime!(2026-08-12 17:00 UTC);
    let after = datetime!(2026-08-12 18:30 UTC);
    assert!(before < peak && peak < after);
    assert_eq!(next_after(before).map(|e| e.peak), Some(peak));
    assert_eq!(previous_before(after).map(|e| e.peak), Some(peak));
    assert_eq!(
        next_after(peak - Duration::SECOND).map(|e| e.peak),
        Some(peak)
    );
    assert_eq!(
        previous_before(peak + Duration::SECOND).map(|e| e.peak),
        Some(peak)
    );
}

#[test]
fn an_eclipse_whose_shadow_has_not_yet_reached_the_earth_is_next() {
    let at = datetime!(2011-07-01 07:45 UTC);
    assert_eq!(on_earth_at(at), None);
    let next = next_after(at).expect("the eclipse of 2011-07-01");
    assert_eq!(next.peak.date(), time::macros::date!(2011 - 07 - 01));
    assert!(at < next.contacts.p1 && next.peak - at < Duration::HOUR);
}

#[test]
fn previous_and_next_stop_at_the_range_ends() {
    let first = next_after(EARLIEST).expect("an eclipse in 1900");
    assert_eq!(first.peak.year(), 1900);
    assert_eq!(previous_before(first.peak), None);
    let last = previous_before(LATEST).expect("an eclipse in 2100");
    assert_eq!(last.peak.year(), 2100);
    assert_eq!(next_after(last.peak), None);
}

#[test]
fn on_earth_is_between_the_penumbras_contacts() {
    let eclipse = eclipse_near(datetime!(2026-08-12 12:00 UTC));
    let c = eclipse.contacts;
    for at in [
        c.p1 + Duration::seconds(30),
        eclipse.peak,
        c.p4 - Duration::seconds(30),
    ] {
        assert_eq!(on_earth_at(at).map(|e| e.peak), Some(eclipse.peak), "{at}");
    }
    assert_eq!(on_earth_at(c.p1 - Duration::hours(1)), None);
    assert_eq!(on_earth_at(c.p4 + Duration::hours(1)), None);
    for shift in [Duration::days(-1), Duration::ZERO, Duration::days(1)] {
        assert_eq!(eclipse_near(eclipse.peak + shift).peak, eclipse.peak);
    }
}

#[test]
fn the_central_durations_agree_with_nasas() {
    for (at, nasa) in [
        (datetime!(2024-04-08 12:00 UTC), 4.0 * 60.0 + 28.1),
        (datetime!(2027-08-02 12:00 UTC), 6.0 * 60.0 + 22.6),
    ] {
        let duration = eclipse_near(at)
            .central_duration
            .expect("a central eclipse")
            .as_seconds_f64();
        assert!(
            (duration - nasa).abs() < 10.0,
            "{duration} s against {nasa} s"
        );
    }
}

#[test]
fn the_shadows_center_at_the_peak_is_the_librarys_peak_point() {
    let start = datetime!(2026-01-01 00:00 UTC);
    let end = datetime!(2031-01-01 00:00 UTC);
    let mut central = 0;
    for found in found_from(start).take_while(|found| found.instant() < end) {
        if found.kind == EclipseKind::Partial {
            continue;
        }
        central += 1;
        let center = shadow_center(&sky_shadow(found.instant()));
        let apart = km_apart(center, (found.latitude, found.longitude));
        assert!(apart < 2.0, "{apart} km at {}", found.instant());
    }
    assert!(central >= 8);
    let partial = eclipse_near(datetime!(2025-03-29 12:00 UTC));
    assert_eq!(partial.kind, EclipseKind::Partial);
    let center = shadow_center(&sky_shadow(partial.peak));
    assert!(
        (center.0 - 61.0).abs() < 1.0 && (center.1 + 77.0).abs() < 1.0,
        "{center:?}"
    );
}

#[test]
fn the_followed_point_moves_slowly_and_stays_near_the_shadow() {
    let eclipse = eclipse_near(datetime!(2024-04-08 12:00 UTC));
    let mut at = eclipse.contacts.p1;
    let mut previous = followed_point(&sky_shadow(at));
    while at <= eclipse.contacts.p4 {
        at += Duration::seconds(10);
        let shadow = sky_shadow(at);
        let followed = followed_point(&shadow);
        let per_minute = degrees_apart(previous, followed) * 6.0;
        assert!(per_minute < 3.0, "{per_minute} degrees a minute at {at}");
        if axis_point(&shadow, 0.0).meets {
            let off = degrees_apart(followed, shadow_center(&shadow));
            assert!(off < 11.0, "{off} degrees off the shadow at {at}");
        }
        previous = followed;
    }
}

#[test]
fn the_penumbra_reaches_the_shells_only_during_an_eclipse() {
    let eclipse = eclipse_near(datetime!(2024-04-08 12:00 UTC));
    let shell = crate::params::RAYLEIGH_RADIUS;
    assert!(penumbra_reaches(&sky_shadow(eclipse.peak), shell));
    assert!(penumbra_reaches(&sky_shadow(eclipse.contacts.p1), shell));
    assert!(!penumbra_reaches(
        &sky_shadow(eclipse.contacts.p1 - Duration::minutes(10)),
        shell
    ));
    assert!(!penumbra_reaches(
        &sky_shadow(eclipse.contacts.p4 + Duration::minutes(10)),
        shell
    ));
    assert!(!penumbra_reaches(
        &sky_shadow(datetime!(2024-04-22 18:00 UTC)),
        shell
    ));
    // The total lunar eclipse of 2025-09-07: the Earth on the axis, on
    // the Sun's side of the Moon, inside the cone's other nappe.
    assert!(!penumbra_reaches(
        &sky_shadow(datetime!(2025-09-07 18:12 UTC)),
        shell
    ));
}
