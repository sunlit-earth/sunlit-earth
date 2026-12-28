use std::time::Duration;

use sunlit_core::engine::excursion::*;
use sunlit_core::scene::scene_time::{EARLIEST, LATEST};
use time::OffsetDateTime;
use time::macros::datetime;

const START: OffsetDateTime = datetime!(2026-10-18 14:00 UTC);

fn play(rate: i32, kind: ExcursionKind) -> Excursion {
    apply(
        None,
        ExcursionCommand::Play { rate, kind },
        Duration::from_secs(10),
        START,
    )
    .expect("an excursion")
}

fn secs(seconds: f64) -> Duration {
    Duration::from_secs_f64(seconds)
}

#[test]
fn a_clock_run_moves_by_its_rate_either_way() {
    let forward = play(3600, ExcursionKind::Clock);
    assert_eq!(
        forward.instant_at(secs(11.0)),
        datetime!(2026-10-18 15:00 UTC)
    );
    assert_eq!(
        forward.instant_at(secs(10.5)),
        datetime!(2026-10-18 14:30 UTC)
    );
    let backward = play(-60, ExcursionKind::Clock);
    assert_eq!(
        backward.instant_at(secs(12.0)),
        datetime!(2026-10-18 13:58 UTC)
    );
}

/// A date run moves in whole days, so the time of day of UTC stays.
#[test]
fn a_date_run_keeps_the_time_of_day() {
    let forward = play(7, ExcursionKind::Date);
    assert_eq!(forward.instant_at(secs(10.1)), START);
    assert_eq!(
        forward.instant_at(secs(11.0)),
        datetime!(2026-10-25 14:00 UTC)
    );
    assert_eq!(
        forward.instant_at(secs(10.5)),
        datetime!(2026-10-21 14:00 UTC)
    );
    let backward = play(-30, ExcursionKind::Date);
    assert_eq!(
        backward.instant_at(secs(11.0)),
        datetime!(2026-09-18 14:00 UTC)
    );
}

/// Retuning starts the new rate from the instant reached, so the time
/// does not jump.
#[test]
fn a_retune_keeps_the_instant_continuous() {
    let first = play(3600, ExcursionKind::Clock);
    let at = secs(12.0);
    let reached = first.instant_at(at);
    let retuned = apply(
        Some(first),
        ExcursionCommand::Play {
            rate: -7200,
            kind: ExcursionKind::Clock,
        },
        at,
        START,
    )
    .expect("still an excursion");
    assert_eq!(retuned.instant_at(at), reached);
    assert_eq!(
        retuned.instant_at(secs(13.0)),
        reached - time::Duration::hours(2)
    );
}

#[test]
fn pause_freezes_the_instant_reached() {
    let running = play(3600, ExcursionKind::Clock);
    let paused = apply(Some(running), ExcursionCommand::Pause, secs(11.0), START)
        .expect("still an excursion");
    assert!(!paused.is_running());
    assert_eq!(
        paused.instant_at(secs(500.0)),
        datetime!(2026-10-18 15:00 UTC)
    );
    assert_eq!(
        apply(None, ExcursionCommand::Pause, secs(11.0), START),
        None,
        "pause without an excursion starts none"
    );
}

#[test]
fn a_skip_moves_an_excursion_or_starts_a_paused_one_at_the_setting() {
    let step = |kind, forward, big| ExcursionCommand::Skip(TimeStep { kind, forward, big });
    let started = apply(
        None,
        step(ExcursionKind::Clock, true, false),
        secs(1.0),
        START,
    )
    .expect("a skip starts an excursion");
    assert!(!started.is_running());
    assert_eq!(
        started.instant_at(secs(9.0)),
        datetime!(2026-10-18 14:15 UTC)
    );
    let running = play(60, ExcursionKind::Clock);
    let skipped = apply(
        Some(running),
        step(ExcursionKind::Date, false, true),
        secs(11.0),
        START,
    )
    .expect("still an excursion");
    assert!(
        skipped.is_running(),
        "a skip keeps a running excursion running"
    );
    assert_eq!(
        skipped.instant_at(secs(11.0)),
        datetime!(2026-10-11 14:01 UTC)
    );
    assert_eq!(
        apply(Some(skipped), ExcursionCommand::End, secs(12.0), START),
        None
    );
}

/// A run that reaches 1900 or 2100 stops there and pauses.
#[test]
fn a_run_pauses_at_the_edges_of_the_range() {
    let near_end = apply(
        None,
        ExcursionCommand::Play {
            rate: 90,
            kind: ExcursionKind::Date,
        },
        Duration::ZERO,
        datetime!(2100-12-01 00:00 UTC),
    )
    .expect("an excursion");
    let mut at_end = near_end;
    assert!(!at_end.stop_at_the_edge(secs(0.2)));
    assert!(at_end.stop_at_the_edge(secs(1.0)));
    assert!(!at_end.is_running());
    assert_eq!(at_end.instant_at(secs(5.0)), LATEST);
    let mut at_start = apply(
        None,
        ExcursionCommand::Play {
            rate: -21_600,
            kind: ExcursionKind::Clock,
        },
        Duration::ZERO,
        datetime!(1900-01-01 01:00 UTC),
    )
    .expect("an excursion");
    assert!(at_start.stop_at_the_edge(secs(1.0)));
    assert_eq!(at_start.instant_at(secs(9.0)), EARLIEST);
}

#[test]
fn every_ladder_rate_is_distinct_and_sorted_and_holds_its_default() {
    for kind in [ExcursionKind::Clock, ExcursionKind::Date] {
        let ladder = kind.ladder();
        assert!(ladder.windows(2).all(|pair| pair[0] < pair[1]), "{kind:?}");
        assert!(ladder.contains(&kind.default_rate()), "{kind:?}");
    }
}
