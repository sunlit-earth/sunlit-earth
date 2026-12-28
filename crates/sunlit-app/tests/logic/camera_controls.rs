use approx::assert_relative_eq;
use sunlit_core::scene::camera::{held_longitude, solar_time_of_held};
use sunlit_earth::camera_controls::{
    EASE_SECONDS, EaseField, Eases, OFFSET_LIMIT_X, OFFSET_LIMIT_Y, frame_by_stick, look_by_stick,
    orbit_by_stick, orbit_step, roll_by, stick_rate, zoom_by_rate, zoom_step,
};

/// The zoom at which the camera is 8 Earth radii out.
fn zoom_at_distance_8() -> f32 {
    (8.0_f32 / 1.5).ln() / (80.0_f32 / 1.5).ln()
}

#[test]
fn the_rate_grows_with_the_square_of_the_deflection() {
    let (half, _) = stick_rate(0.5, 0.0);
    let (full, _) = stick_rate(1.0, 0.0);
    assert_relative_eq!(half * 4.0, full);
    let (beyond, _) = stick_rate(2.0, 0.0);
    assert_relative_eq!(beyond, full);
    assert_eq!(stick_rate(0.0, 0.0), (0.0, 0.0));
}

/// "Up" on the stick moves the camera toward the top of the picture
/// whatever the roll: at no roll that is north, and with the picture
/// turned half round it is south.
#[test]
fn up_on_the_stick_is_up_on_the_screen_at_any_roll() {
    let zoom = zoom_at_distance_8();
    let (_, upright) = orbit_by_stick(0.0, 0.0, 0.0, zoom, 0.0, 1.0, 0.1);
    assert!(upright > 0.0, "up at no roll goes north, got {upright}");
    let (_, upside_down) = orbit_by_stick(0.0, 0.0, 180.0, zoom, 0.0, 1.0, 0.1);
    assert!(
        upside_down < 0.0,
        "up with the picture upside down goes south, got {upside_down}"
    );
    let (sideways, level) = orbit_by_stick(0.0, 0.0, 90.0, zoom, 0.0, 1.0, 0.1);
    assert!(
        sideways.abs() > 1.0,
        "a quarter roll turns up into east or west"
    );
    assert!(level.abs() < 1e-3, "and leaves the latitude, got {level}");
}

#[test]
fn the_orbit_keeps_the_latitude_off_the_poles_and_wraps_the_longitude() {
    let zoom = 1.0;
    let (_, lat) = orbit_by_stick(0.0, 88.0, 0.0, zoom, 0.0, 1.0, 10.0);
    assert_relative_eq!(lat, 89.0);
    let (lon, _) = orbit_by_stick(175.0, 0.0, 0.0, zoom, 1.0, 0.0, 0.1);
    assert!(
        (-180.0..0.0).contains(&lon),
        "past 180 east wraps to the west: {lon}"
    );
}

/// In the Sun-fixed mode the step goes through the held longitude, as the
/// globe drag does: east is a later time of day, by 40 minutes a step,
/// and the time wraps across midnight.
#[test]
fn in_the_sun_fixed_mode_a_step_east_is_a_later_time_of_day() {
    let solar_time = 23.5;
    let (lon, _) = orbit_step(held_longitude(solar_time), 0.0, 0.0, 1, 0);
    let later = solar_time_of_held(lon);
    assert_relative_eq!(later, solar_time + 40.0 / 60.0 - 24.0, epsilon = 1e-4);
}

#[test]
fn look_and_frame_move_the_way_the_stick_is_pushed_and_stop_at_the_sidebars_range() {
    let (yaw, pitch) = look_by_stick(0.0, 0.0, 1.0, 1.0, 0.1);
    assert!(yaw > 0.0 && pitch > 0.0);
    assert_eq!(look_by_stick(89.0, -89.0, 1.0, -1.0, 10.0), (90.0, -90.0));
    let (x, y) = frame_by_stick(0.0, 0.0, -1.0, 1.0, 0.1);
    assert!(x < 0.0 && y > 0.0);
    assert_eq!(
        frame_by_stick(5.4, -2.9, 1.0, -1.0, 10.0),
        (OFFSET_LIMIT_X, -OFFSET_LIMIT_Y)
    );
}

#[test]
fn zoom_in_moves_toward_the_earth_and_both_ends_hold() {
    assert!(zoom_step(0.5, 1) < 0.5);
    assert!(zoom_step(0.5, -1) > 0.5);
    assert_relative_eq!(zoom_step(0.01, 1), 0.0);
    assert_relative_eq!(zoom_by_rate(0.99, -1, 1.0), 1.0);
    assert!(zoom_by_rate(0.5, 1, 0.1) < 0.5);
}

#[test]
fn a_roll_wraps_into_the_half_open_range() {
    assert_relative_eq!(roll_by(170.0, 20.0), -170.0);
    assert_relative_eq!(roll_by(-170.0, -20.0), 170.0);
}

#[test]
fn an_ease_reaches_its_target_exactly_and_ends() {
    let mut eases = Eases::default();
    eases.start(EaseField::Zoom, 0.2, 0.7);
    let mut last = 0.2;
    let mut ticks = 0;
    while eases.is_running() {
        let values = eases.advance(0.016);
        let (field, value) = values[0];
        assert_eq!(field, EaseField::Zoom);
        assert!(
            value >= last,
            "an ease never turns back: {value} after {last}"
        );
        last = value;
        ticks += 1;
        assert!(ticks < 100, "the ease ends");
    }
    assert_eq!(last.to_bits(), 0.7_f32.to_bits());
}

#[test]
fn an_angle_eases_the_short_way_round() {
    let mut eases = Eases::default();
    eases.start(EaseField::Tilt, 170.0, -170.0);
    let values = eases.advance(EASE_SECONDS / 2.0);
    let (_, halfway) = values[0];
    assert!(
        halfway.abs() > 170.0,
        "from 170 to -170 passes through 180, got {halfway}"
    );
    let values = eases.advance(EASE_SECONDS);
    assert_relative_eq!(values[0].1, -170.0);
}

#[test]
fn a_new_target_replaces_the_fields_run_and_cancel_drops_it() {
    let mut eases = Eases::default();
    eases.start(EaseField::Yaw, 10.0, 0.0);
    eases.start(EaseField::Yaw, 10.0, 20.0);
    let values = eases.advance(EASE_SECONDS);
    assert_eq!(values.len(), 1);
    assert_relative_eq!(values[0].1, 20.0);
    eases.start(EaseField::Pitch, 5.0, 0.0);
    eases.cancel(EaseField::Pitch);
    assert!(!eases.is_running());
}

#[test]
fn a_field_written_by_something_else_is_released_and_the_others_run_on() {
    let mut eases = Eases::default();
    eases.start(EaseField::Longitude, 10.0, 40.0);
    eases.start(EaseField::Latitude, 0.0, 20.0);
    eases.release_taken(|field| match field {
        EaseField::Longitude => 10.0,
        _ => 0.0,
    });
    let values = eases.advance(0.016);
    assert_eq!(values.len(), 2, "nothing else wrote either field");
    for &(field, value) in &values {
        eases.left(field, value);
    }

    let latitude = values[1].1;
    eases.release_taken(|field| match field {
        EaseField::Longitude => -75.0,
        _ => latitude,
    });
    let values = eases.advance(0.016);
    assert_eq!(values.len(), 1);
    assert_eq!(values[0].0, EaseField::Latitude);
}
