use std::time::Duration;

use sunlit_core::clock::*;
use time::OffsetDateTime;

#[test]
fn mock_clock_starts_at_zero() {
    let clock = MockClock::new(OffsetDateTime::UNIX_EPOCH);
    assert_eq!(clock.elapsed(), Duration::ZERO);
    assert_eq!(clock.now_utc(), OffsetDateTime::UNIX_EPOCH);
}

/// Both measures move together, and they accumulate: the soak test walks
/// simulated weeks one advance at a time.
#[test]
fn mock_clock_advances_both_measures_together_and_they_accumulate() {
    let clock = MockClock::new(OffsetDateTime::UNIX_EPOCH);
    clock.advance(Duration::from_hours(1));
    assert_eq!(clock.elapsed(), Duration::from_hours(1));
    assert_eq!(
        clock.now_utc(),
        OffsetDateTime::UNIX_EPOCH + Duration::from_hours(1)
    );
    for _ in 0..14 {
        clock.advance(Duration::from_hours(24));
    }
    assert_eq!(clock.elapsed(), Duration::from_hours(1 + 14 * 24));
    assert_eq!(
        clock.now_utc(),
        OffsetDateTime::UNIX_EPOCH + Duration::from_hours(1 + 14 * 24)
    );
}
