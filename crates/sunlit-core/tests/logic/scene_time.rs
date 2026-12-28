use sunlit_core::scene::scene_time::*;
use time::UtcOffset;
use time::macros::datetime;

#[test]
fn live_time_is_the_clocks_reading_and_a_fixed_one_is_itself() {
    let now = datetime!(2026-10-18 14:23:45.5 UTC);
    assert_eq!(SceneTime::Live.instant(now), now);
    let at = datetime!(2024-02-29 06:00 UTC);
    assert_eq!(SceneTime::fixed(at).instant(now), at);
}

#[test]
fn a_fixed_instant_is_kept_in_utc_and_within_the_range() {
    let at = datetime!(2026-03-29 03:30 +2);
    let SceneTime::Fixed(fixed) = SceneTime::fixed(at) else {
        panic!("a fixed time");
    };
    assert_eq!(fixed, at);
    assert_eq!(fixed.offset(), UtcOffset::UTC);
    assert_eq!(
        SceneTime::fixed(datetime!(1850-06-01 00:00 UTC)),
        SceneTime::Fixed(EARLIEST)
    );
    assert_eq!(
        SceneTime::fixed(datetime!(2150-06-01 00:00 UTC)),
        SceneTime::Fixed(LATEST)
    );
}

#[test]
fn the_config_spelling_round_trips() {
    for time in [
        SceneTime::Live,
        SceneTime::fixed(datetime!(2026-10-18 14:23:00 UTC)),
        SceneTime::fixed(datetime!(1999-12-31 23:59:59.25 UTC)),
    ] {
        assert_eq!(
            SceneTime::from_config_string(&time.to_config_string()),
            Some(time)
        );
    }
    assert_eq!(
        SceneTime::fixed(datetime!(2026-10-18 14:23:00 UTC)).to_config_string(),
        "2026-10-18T14:23:00Z"
    );
    assert_eq!(SceneTime::from_config_string("Live"), Some(SceneTime::Live));
    assert_eq!(SceneTime::from_config_string("noon"), None);
}

#[test]
fn a_damaged_value_loads_as_live_time() {
    #[derive(serde::Deserialize)]
    struct File {
        scene_time: SceneTime,
    }
    let file: File = toml::from_str("scene_time = \"yesterday\"").unwrap();
    assert_eq!(file.scene_time, SceneTime::Live);
}

/// The day of the year goes through the year's own calendar, so day 60 is
/// the leap day in a leap year and the first of March otherwise, day 366
/// is the last day of either, and the hour keeps its fraction.
#[test]
fn the_old_override_becomes_the_instant_it_drew() {
    assert_eq!(
        instant_of_override(12.0, 60, 2024),
        datetime!(2024-02-29 12:00 UTC)
    );
    assert_eq!(
        instant_of_override(12.0, 60, 2025),
        datetime!(2025-03-01 12:00 UTC)
    );
    assert_eq!(
        instant_of_override(0.0, 366, 2024),
        datetime!(2024-12-31 00:00 UTC)
    );
    assert_eq!(
        instant_of_override(0.0, 366, 2025),
        datetime!(2025-12-31 00:00 UTC)
    );
    assert_eq!(
        instant_of_override(9.25, 120, 2026),
        datetime!(2026-04-30 09:15 UTC)
    );
    let fractional = instant_of_override(14.123, 1, 2026);
    assert_eq!(fractional.date(), datetime!(2026-01-01 00:00 UTC).date());
    assert_eq!((fractional.hour(), fractional.minute()), (14, 7));
}
