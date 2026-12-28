//! The time track's colors, and the seasons' days the date track snaps to.

use time::OffsetDateTime;

use sunlit_core::scene::sky;

/// How near a season's day, in days, the date track's handle snaps to it.
const SEASON_SNAP: i64 = 3;

/// The samples of the time track's shading, one every half hour.
pub const SHADING_SAMPLES: usize = 48;

/// The colors of the time track by the Sun's altitude in degrees, from
/// night through the twilights and sunrise to the day.
const ALTITUDE_COLORS: [(f32, [u8; 3]); 8] = [
    (-18.0, [10, 18, 38]),
    (-12.0, [18, 29, 63]),
    (-6.0, [59, 47, 99]),
    (-2.0, [150, 74, 92]),
    (1.0, [224, 135, 74]),
    (6.0, [226, 178, 102]),
    (15.0, [93, 154, 214]),
    (40.0, [63, 134, 208]),
];

/// The time track's color for the Sun at `altitude` degrees.
#[must_use]
pub fn altitude_color(altitude: f32) -> [u8; 3] {
    let (first, last) = (
        ALTITUDE_COLORS[0],
        ALTITUDE_COLORS[ALTITUDE_COLORS.len() - 1],
    );
    if altitude <= first.0 {
        return first.1;
    }
    for pair in ALTITUDE_COLORS.windows(2) {
        let ((low, from), (high, to)) = (pair[0], pair[1]);
        if altitude <= high {
            let along = (altitude - low) / (high - low);
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a blend of two bytes, rounded"
            )]
            return std::array::from_fn(|channel| {
                let (a, b) = (f32::from(from[channel]), f32::from(to[channel]));
                (a + (b - a) * along).round() as u8
            });
        }
    }
    last.1
}

/// The time track's shading for the day that starts at `day_start`, from the
/// Sun's altitude over the point at `latitude` and `longitude`, in the
/// middle of each half hour.
#[must_use]
pub fn shading(
    day_start: OffsetDateTime,
    latitude: f32,
    longitude: f32,
) -> [[u8; 3]; SHADING_SAMPLES] {
    let (lat, lon) = (latitude.to_radians(), longitude.to_radians());
    let up = [lat.cos() * lon.sin(), lat.sin(), lat.cos() * lon.cos()];
    std::array::from_fn(|sample| {
        #[expect(clippy::cast_possible_wrap, reason = "fewer than 48 samples")]
        let at = day_start + time::Duration::minutes(15 + 30 * sample as i64);
        let sun = sky::sun_direction_at(at);
        let sine = up[0] * sun.x + up[1] * sun.y + up[2] * sun.z;
        altitude_color(sine.clamp(-1.0, 1.0).asin().to_degrees())
    })
}

/// The day of the year, from 0, that the date track's handle stands on for
/// `day`, snapped to a season's day within [`SEASON_SNAP`] days.
#[must_use]
pub fn snap_to_season(day: i64, seasons: &[i64]) -> i64 {
    seasons
        .iter()
        .copied()
        .find(|season| (season - day).abs() <= SEASON_SNAP)
        .unwrap_or(day)
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;

    /// Noon at the equator on an equinox is the day's color, and midnight the
    /// night's; the colors move from one to the other.
    #[test]
    fn the_shading_is_day_at_noon_and_night_at_midnight() {
        let day = shading(datetime!(2026-03-20 00:00 UTC), 0.0, 0.0);
        assert_eq!(day[0], ALTITUDE_COLORS[0].1);
        assert_eq!(
            day[SHADING_SAMPLES / 2],
            ALTITUDE_COLORS[ALTITUDE_COLORS.len() - 1].1
        );
        assert_eq!(altitude_color(-90.0), ALTITUDE_COLORS[0].1);
    }

    #[test]
    fn the_date_track_snaps_to_a_season_within_three_days() {
        let seasons = [78, 171, 265, 354];
        assert_eq!(snap_to_season(81, &seasons), 78);
        assert_eq!(snap_to_season(82, &seasons), 82);
        assert_eq!(snap_to_season(352, &seasons), 354);
    }
}
