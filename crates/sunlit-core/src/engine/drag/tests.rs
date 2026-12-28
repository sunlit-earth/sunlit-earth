use super::*;

fn at(longitude: f32, latitude: f32) -> CameraParams {
    CameraParams {
        longitude,
        latitude,
        ..CameraParams::default()
    }
}

const MS: Duration = Duration::from_millis(1);

/// Observe `camera` at `now` and end the draw there.
fn draw(watch: &mut DragWatch, camera: &CameraParams, now: Duration) -> Option<Drag> {
    let drag = watch.observe(camera, glam::Vec3::Z, now);
    watch.drawn(now);
    drag
}

#[test]
fn a_camera_set_once_after_a_rest_is_not_a_drag() {
    let mut watch = DragWatch::default();
    assert_eq!(draw(&mut watch, &at(0.0, 0.0), Duration::ZERO), None);
    let rest = DRAG_PAUSE + MS;
    assert_eq!(draw(&mut watch, &at(40.0, 10.0), rest), None);
    assert_eq!(draw(&mut watch, &at(40.0, 10.0), rest + DRAG_PAUSE), None);
}

#[test]
fn moves_within_the_pause_are_a_drag_at_the_rate_of_the_last() {
    let mut watch = DragWatch::default();
    draw(&mut watch, &at(0.0, 0.0), Duration::ZERO);
    let rest = DRAG_PAUSE * 10;
    draw(&mut watch, &at(1.0, 0.0), rest);
    let drag =
        draw(&mut watch, &at(6.0, -1.0), rest + 50 * MS).expect("a second move within the pause");
    approx::assert_relative_eq!(drag.longitude_rate, 100.0, max_relative = 1e-4);
    approx::assert_relative_eq!(drag.latitude_rate, -20.0, max_relative = 1e-4);
}

#[test]
fn the_pause_runs_from_the_end_of_the_draw_that_saw_the_last_move() {
    let mut watch = DragWatch::default();
    draw(&mut watch, &at(0.0, 0.0), Duration::ZERO);
    let (rest, slow) = (DRAG_PAUSE * 10, DRAG_PAUSE * 3);
    assert_eq!(watch.observe(&at(5.0, 0.0), glam::Vec3::Z, rest), None);
    watch.drawn(rest + slow);
    let drag = watch
        .observe(&at(20.0, 0.0), glam::Vec3::Z, rest + slow)
        .expect("the move queued behind a slow draw");
    approx::assert_relative_eq!(
        drag.longitude_rate,
        15.0 / slow.as_secs_f32(),
        max_relative = 1e-4
    );
}

#[test]
fn a_drag_across_the_antimeridian_turns_the_short_way() {
    let mut watch = DragWatch::default();
    draw(&mut watch, &at(178.0, 0.0), Duration::ZERO);
    let drag = draw(&mut watch, &at(-178.0, 0.0), 40 * MS).expect("a move within the pause");
    approx::assert_relative_eq!(drag.longitude_rate, 100.0, max_relative = 1e-4);
}

#[test]
fn moves_at_one_instant_are_measured_together_at_the_next() {
    let mut watch = DragWatch::default();
    draw(&mut watch, &at(0.0, 0.0), Duration::ZERO);
    assert_eq!(draw(&mut watch, &at(2.0, 0.0), Duration::ZERO), None);
    let drag = draw(&mut watch, &at(5.0, 0.0), 50 * MS).expect("a move within the pause");
    approx::assert_relative_eq!(drag.longitude_rate, 100.0, max_relative = 1e-4);
}

/// In the Sun-fixed mode the watch sees the camera as the settings hold
/// it: a later time of day is a move east at 15 degrees an hour, in the
/// sign and the unit the read-ahead adds to a longitude, and across
/// midnight it turns the short way.
#[test]
fn a_later_time_of_day_is_a_drag_to_the_east() {
    let held = |solar_time: f32| {
        crate::params::SceneParams {
            sun_fixed: true,
            solar_time,
            ..crate::params::SceneParams::default()
        }
        .held_camera()
    };
    let mut watch = DragWatch::default();
    draw(&mut watch, &held(11.0), Duration::ZERO);
    draw(&mut watch, &held(11.5), DRAG_PAUSE * 10);
    let drag = draw(&mut watch, &held(12.0), DRAG_PAUSE * 10 + 50 * MS)
        .expect("a second move within the pause");
    approx::assert_relative_eq!(drag.longitude_rate, 7.5 / 0.05, max_relative = 1e-4);

    let mut watch = DragWatch::default();
    draw(&mut watch, &held(23.9), Duration::ZERO);
    let drag = draw(&mut watch, &held(0.1), 40 * MS).expect("a move within the pause");
    approx::assert_relative_eq!(drag.longitude_rate, 3.0 / 0.04, max_relative = 1e-3);
}

/// The Sun moving with the camera still is motion at no rate: the
/// coarse set is wanted, and nothing is read ahead.
#[test]
fn the_sun_moving_is_motion_with_the_camera_still() {
    let mut watch = DragWatch::default();
    let camera = at(10.0, 0.0);
    let sun = |degrees: f32| {
        let radians = degrees.to_radians();
        glam::Vec3::new(radians.sin(), 0.0, radians.cos())
    };
    assert_eq!(watch.observe(&camera, sun(0.0), Duration::ZERO), None);
    watch.drawn(Duration::ZERO);
    let drag = watch.observe(&camera, sun(1.0), 33 * MS);
    watch.drawn(40 * MS);
    let drag = drag.expect("the Sun moved within the pause");
    assert_eq!((drag.longitude_rate, drag.latitude_rate), (0.0, 0.0));
    assert!(watch.observe(&camera, sun(2.0), 66 * MS).is_some());
    watch.drawn(70 * MS);
    assert!(
        watch.settle(&camera, 70 * MS + DRAG_PAUSE),
        "it settles once the Sun stops"
    );
}

/// A run that pauses hands the watch from the camera it resolved and the
/// Sun, moving at every draw, to the held camera half the globe away, and
/// that is no move; the next move is measured from the held camera.
#[test]
fn a_change_of_what_is_watched_is_not_a_move() {
    let mut watch = DragWatch::default();
    watch.watch(Watched::Run);
    let sun = |degrees: f32| {
        let radians = degrees.to_radians();
        glam::Vec3::new(radians.sin(), 0.0, radians.cos())
    };
    assert_eq!(
        watch.observe(&at(80.0, 0.0), sun(0.0), Duration::ZERO),
        None
    );
    watch.drawn(Duration::ZERO);
    let running = watch
        .observe(&at(80.0, 0.0), sun(1.0), 33 * MS)
        .expect("the Sun moved within the pause");
    watch.drawn(33 * MS);

    watch.watch(Watched::Held);
    assert_eq!(
        watch.observe(&at(-60.0, 0.0), glam::Vec3::ZERO, 66 * MS),
        Some(running),
        "the hand-over was taken for a move"
    );
    let drag = watch
        .observe(&at(-59.0, 0.0), glam::Vec3::ZERO, 106 * MS)
        .expect("a move within the pause");
    approx::assert_relative_eq!(drag.longitude_rate, 25.0, max_relative = 1e-3);
}

#[test]
fn a_drag_ends_when_the_camera_has_rested_the_pause() {
    let mut watch = DragWatch::default();
    let camera = at(5.0, 0.0);
    draw(&mut watch, &at(0.0, 0.0), Duration::ZERO);
    assert!(draw(&mut watch, &camera, 50 * MS).is_some());
    let last = 50 * MS;
    let almost = (last + DRAG_PAUSE).saturating_sub(MS);
    assert!(!watch.settle(&camera, almost), "rested less than the pause");
    assert!(
        !watch.settle(&at(9.0, 0.0), last + DRAG_PAUSE),
        "a move is waiting to be drawn"
    );
    assert!(draw(&mut watch, &camera, almost).is_some());
    assert!(watch.settle(&camera, last + DRAG_PAUSE));
    assert!(!watch.settle(&camera, last + DRAG_PAUSE * 2), "ended once");
    assert_eq!(draw(&mut watch, &camera, last + DRAG_PAUSE * 2), None);
}
