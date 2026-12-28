//! The texts the bar shows.

use time::OffsetDateTime;

use sunlit_core::engine::excursion::{ExcursionKind, ExcursionState};

const MINUS: &str = "\u{2212}";

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// `count` of `unit` a second, the unit in the plural from two: "1 week/s".
fn per_second(count: u32, unit: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{plural}/s")
}

/// A rate as the speed list names it: "300×", "1 week/s", with a minus sign
/// going backward.
#[must_use]
pub fn rate_label(rate: i32, kind: ExcursionKind) -> String {
    let sign = if rate < 0 { MINUS } else { "" };
    let magnitude = rate.unsigned_abs();
    let text = match kind {
        ExcursionKind::Clock => format!("{magnitude}\u{d7}"),
        ExcursionKind::Date if magnitude.is_multiple_of(30) => per_second(magnitude / 30, "month"),
        ExcursionKind::Date if magnitude.is_multiple_of(7) => per_second(magnitude / 7, "week"),
        ExcursionKind::Date => per_second(magnitude, "day"),
    };
    format!("{sign}{text}")
}

/// What a rate means: how much time a second of it covers, "5 min/s", or
/// that the date keeps the time of day.
#[must_use]
pub fn rate_note(rate: i32, kind: ExcursionKind) -> String {
    let magnitude = rate.unsigned_abs();
    match kind {
        ExcursionKind::Date => "same time each day".to_owned(),
        ExcursionKind::Clock if magnitude == 1 => "real time".to_owned(),
        ExcursionKind::Clock if magnitude.is_multiple_of(3600) => {
            format!("{} h/s", magnitude / 3600)
        }
        ExcursionKind::Clock if magnitude.is_multiple_of(60) => format!("{} min/s", magnitude / 60),
        ExcursionKind::Clock => format!("{magnitude} s/s"),
    }
}

/// How far an instant is from now: "now" within a minute, then the two
/// largest of years, days, hours and minutes, "+5 min", "−2 d 3 h".
#[must_use]
pub fn offset_text(from_now: time::Duration) -> String {
    const YEAR: u64 = 525_960;
    const DAY: u64 = 1440;
    let minutes = from_now.whole_minutes().unsigned_abs();
    if minutes == 0 {
        return "now".to_owned();
    }
    let sign = if from_now.is_negative() { MINUS } else { "+" };
    let (years, rest) = (minutes / YEAR, minutes % YEAR);
    let (days, rest) = (rest / DAY, rest % DAY);
    let (hours, minutes) = (rest / 60, rest % 60);
    if years > 0 {
        format!("{sign}{years} y {days} d")
    } else if days > 0 {
        format!("{sign}{days} d {hours} h")
    } else if hours > 0 {
        format!("{sign}{hours} h {minutes} min")
    } else {
        format!("{sign}{minutes} min")
    }
}

/// The folded bar's state: "LIVE", the offset of a fixed time from now, the
/// direction and the speed of a running excursion, or "Preview" for a
/// paused one.
#[must_use]
pub fn state_text(live: bool, excursion: Option<ExcursionState>, offset: &str) -> String {
    match excursion {
        Some(state) if state.running => {
            let arrow = if state.rate < 0 {
                "\u{25c0}"
            } else {
                "\u{25b6}"
            };
            format!("{arrow} {}", rate_label(state.rate.abs(), state.kind))
        }
        Some(_) => "Preview".to_owned(),
        None if live => "LIVE".to_owned(),
        None => offset.to_owned(),
    }
}

/// "18 Oct".
pub(super) fn day_and_month(date: time::Date) -> String {
    format!(
        "{} {}",
        date.day(),
        MONTHS[usize::from(u8::from(date.month()) - 1)]
    )
}

/// "16:23", with ":07" while live.
pub(super) fn clock_text(local: OffsetDateTime) -> String {
    format!("{:02}:{:02}", local.hour(), local.minute())
}

#[cfg(test)]
mod tests {
    use sunlit_core::scene::datetime;

    use super::*;

    #[test]
    fn offsets_name_the_two_largest_units() {
        let text = |duration| offset_text(duration);
        assert_eq!(text(time::Duration::seconds(59)), "now");
        assert_eq!(text(time::Duration::seconds(-59)), "now");
        assert_eq!(text(time::Duration::minutes(5)), "+5 min");
        assert_eq!(text(time::Duration::minutes(-65)), "\u{2212}1 h 5 min");
        assert_eq!(
            text(-(time::Duration::days(2) + time::Duration::hours(3))),
            "\u{2212}2 d 3 h"
        );
        assert_eq!(text(time::Duration::days(365 * 3 + 40)), "+3 y 39 d");
    }

    #[test]
    fn zone_labels_name_whole_and_half_hour_offsets() {
        let label = |hours, minutes| {
            datetime::zone_label(time::UtcOffset::from_hms(hours, minutes, 0).expect("an offset"))
        };
        assert_eq!(label(0, 0), "UTC");
        assert_eq!(label(2, 0), "UTC+2");
        assert_eq!(label(5, 30), "UTC+5:30");
        assert_eq!(label(-3, -30), "UTC\u{2212}3:30");
    }

    /// Every rate of both ladders has a label and a meaning of its own, and
    /// going backward adds the sign and nothing else.
    #[test]
    fn every_rate_has_its_own_speed_text() {
        for kind in [ExcursionKind::Clock, ExcursionKind::Date] {
            let labels: Vec<String> = kind
                .ladder()
                .iter()
                .map(|&rate| rate_label(i32::try_from(rate).expect("a rate"), kind))
                .collect();
            let mut distinct = labels.clone();
            distinct.sort();
            distinct.dedup();
            assert_eq!(distinct.len(), labels.len(), "{labels:?}");
            for (label, &rate) in labels.iter().zip(kind.ladder()) {
                let rate = i32::try_from(rate).expect("a rate");
                assert_eq!(rate_label(-rate, kind), format!("{MINUS}{label}"));
                assert_ne!(rate_note(rate, kind), "");
            }
        }
        let notes: Vec<String> = ExcursionKind::Clock
            .ladder()
            .iter()
            .map(|&rate| rate_note(i32::try_from(rate).expect("a rate"), ExcursionKind::Clock))
            .collect();
        let mut distinct = notes.clone();
        distinct.dedup();
        assert_eq!(distinct.len(), notes.len(), "{notes:?}");
        assert_eq!(rate_label(300, ExcursionKind::Clock), "300\u{d7}");
        assert_eq!(rate_note(300, ExcursionKind::Clock), "5 min/s");
        assert_eq!(rate_label(7, ExcursionKind::Date), "1 week/s");
        assert_eq!(rate_label(90, ExcursionKind::Date), "3 months/s");
        assert_eq!(rate_label(1, ExcursionKind::Date), "1 day/s");
    }

    #[test]
    fn the_state_is_live_an_offset_a_run_or_preview() {
        assert_eq!(state_text(true, None, ""), "LIVE");
        assert_eq!(state_text(false, None, "+5 min"), "+5 min");
        let run = ExcursionState {
            running: true,
            rate: -3600,
            kind: ExcursionKind::Clock,
        };
        assert_eq!(
            state_text(false, Some(run), "+5 min"),
            "\u{25c0} 3600\u{d7}"
        );
        let paused = ExcursionState {
            running: false,
            ..run
        };
        assert_eq!(state_text(false, Some(paused), "+5 min"), "Preview");
    }
}
