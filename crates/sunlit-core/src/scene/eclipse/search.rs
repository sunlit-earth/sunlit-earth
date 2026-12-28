//! The solar eclipses Astronomy Engine finds, their greatest point and their
//! contacts with the Earth.

use astronomy_engine_bindings::{
    Astronomy_NextGlobalSolarEclipse, Astronomy_SearchGlobalSolarEclipse,
    Astronomy_SearchLocalSolarEclipse, Astronomy_TimeFromDays, astro_eclipse_kind_t,
    astro_eclipse_kind_t_ECLIPSE_ANNULAR, astro_eclipse_kind_t_ECLIPSE_PARTIAL,
    astro_eclipse_kind_t_ECLIPSE_TOTAL, astro_observer_t, astro_status_t_ASTRO_SUCCESS,
    astro_time_t,
};
use time::{Duration, OffsetDateTime, UtcOffset};

use super::ground::clearances;
use super::{narrow, shadow_center};
use crate::scene::scene_time::{EARLIEST, LATEST};
use crate::scene::sky;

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
pub(super) struct Found {
    pub(super) kind: EclipseKind,
    pub(super) peak: astro_time_t,
    pub(super) latitude: f64,
    pub(super) longitude: f64,
    covered: f64,
}

impl Found {
    /// The peak to the whole second, which is what the time setting and the
    /// panel show.
    pub(super) fn instant(&self) -> OffsetDateTime {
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
    pub(super) fn eclipse(self) -> Eclipse {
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
pub(super) fn found_from(start: OffsetDateTime) -> impl Iterator<Item = Found> {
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
