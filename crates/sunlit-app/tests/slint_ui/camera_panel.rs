//! The camera panel over the preview.

use i_slint_backend_testing::ElementHandle;
use slint::ComponentHandle;
use sunlit_core::config::AppConfig;
use sunlit_earth::{CameraPositionSettings, MainWindow, ui_callbacks};

use crate::AA_COUNTS;
use crate::support::find::{all_of, edges, point_in, the_element};
use crate::support::input::{
    click_the_globe, drag_to, hold_at, let_pass, press_at, release_at, tap,
};
use crate::support::panel::slider_of;
use crate::support::scene::last_pushed;
use crate::support::window::wired_window;

/// N eases the roll back to north up rather than jumping, and gets there.
#[test]
fn test_north_puts_the_roll_back_to_zero_once_the_ease_has_passed() {
    let (window, sent) = wired_window();
    let mut orientation = window.get_camera_orientation();
    orientation.tilt = 120.0;
    window.set_camera_orientation(orientation);

    press_at(
        &window,
        point_in(&the_element(&window, "RollRing::north-touch"), 0.5, 0.5),
    );
    let_pass(48);
    let midway = window.get_camera_orientation().tilt;
    assert!(
        midway > 0.0 && midway < 120.0,
        "after a moment the roll is on its way, at {midway}"
    );
    let_pass(400);
    approx::assert_relative_eq!(window.get_camera_orientation().tilt, 0.0);
    assert!(
        !window.get_camera_easing(),
        "the ease timer stops once it is there"
    );
    approx::assert_relative_eq!(last_pushed(&sent).camera.tilt_deg, 0.0);
}

/// A press on the N that wanders less than a drag before it is let go is a
/// click: it rolls nothing on the way and puts north up.
#[test]
fn test_a_click_on_the_n_puts_north_up_even_with_a_wobble() {
    for wobble in [0.0, 2.0] {
        let (window, _sent) = wired_window();
        let mut orientation = window.get_camera_orientation();
        orientation.tilt = 120.0;
        window.set_camera_orientation(orientation);
        let at = point_in(&the_element(&window, "RollRing::north-touch"), 0.5, 0.5);
        let to = slint::LogicalPosition::new(at.x + wobble, at.y + wobble);

        hold_at(&window, at);
        drag_to(&window, to);
        approx::assert_relative_eq!(window.get_camera_orientation().tilt, 120.0);
        release_at(&window, to);
        let_pass(400);
        approx::assert_relative_eq!(window.get_camera_orientation().tilt, 0.0);
    }
}

/// The ring's middle and the N's, in the window.
fn ring_and_north(window: &MainWindow) -> (slint::LogicalPosition, slint::LogicalPosition) {
    (
        point_in(&the_element(window, "CameraPanel::ring"), 0.5, 0.5),
        point_in(&the_element(window, "RollRing::north-touch"), 0.5, 0.5),
    )
}

/// The roll a drag from `from` 60 degrees clockwise around `middle` makes,
/// with the button let go where it ends.
fn roll_of_a_drag(
    window: &MainWindow,
    middle: slint::LogicalPosition,
    from: slint::LogicalPosition,
) -> f32 {
    let before = window.get_camera_orientation().tilt;
    let (dx, dy) = (from.x - middle.x, from.y - middle.y);
    let radius = dx.hypot(dy);
    let start = dx.atan2(-dy);
    let along = |degrees: f32| {
        let angle = start + degrees.to_radians();
        slint::LogicalPosition::new(
            middle.x + radius * angle.sin(),
            middle.y - radius * angle.cos(),
        )
    };
    hold_at(window, from);
    for step in 1..=12_u8 {
        drag_to(window, along(f32::from(step) * 5.0));
    }
    release_at(window, along(60.0));
    let_pass(400);
    window.get_camera_orientation().tilt - before
}

/// A drag that starts on the N rolls as a drag on the ring from the same
/// point does, and its release does not put north up.
#[test]
fn test_a_drag_from_the_n_rolls_like_one_on_the_ring() {
    let (window, _sent) = wired_window();
    let (middle, north) = ring_and_north(&window);
    let from_north = roll_of_a_drag(&window, middle, north);
    approx::assert_abs_diff_eq!(from_north.abs(), 60.0, epsilon = 0.5);
    approx::assert_abs_diff_eq!(
        window.get_camera_orientation().tilt,
        from_north,
        epsilon = 0.01
    );

    let (window, _sent) = wired_window();
    let mut orientation = window.get_camera_orientation();
    orientation.tilt = 90.0;
    window.set_camera_orientation(orientation);
    let (_, moved_north) = ring_and_north(&window);
    assert!(
        (moved_north.x - north.x).hypot(moved_north.y - north.y) > 20.0,
        "the N is out of the way"
    );
    let from_ring = roll_of_a_drag(&window, middle, north);
    approx::assert_abs_diff_eq!(from_north, from_ring, epsilon = 0.01);
}

/// The cursor the window shows, as Slint names it.
fn cursor(window: &MainWindow) -> String {
    let adapter = i_slint_core::window::WindowInner::from_pub(window.window()).window_adapter();
    let testing = adapter
        .internal(i_slint_core::InternalToken)
        .and_then(|internal| {
            (internal as &dyn std::any::Any)
                .downcast_ref::<i_slint_backend_testing::testing_backend::TestingWindow>()
        })
        .expect("a window of the testing backend");
    format!("{:?}", testing.mouse_cursor())
}

/// The ring, its N and the three sticks show the open hand under the pointer
/// and the closed one while held where the platform draws hands for them,
/// and the pointing hand where it does not.
#[test]
fn test_the_draggable_camera_controls_show_a_hand() {
    for hands in [true, false] {
        let (window, _sent) = wired_window();
        window
            .global::<sunlit_earth::OverlayStyle>()
            .set_grab_cursors(hands);
        let (hover, held) = if hands {
            ("BuiltIn(Grab)", "BuiltIn(Grabbing)")
        } else {
            ("BuiltIn(Pointer)", "BuiltIn(Pointer)")
        };
        let ring = the_element(&window, "CameraPanel::ring");
        let places = [
            ("the ring", point_in(&ring, 0.06, 0.5)),
            ("the N", ring_and_north(&window).1),
            (
                "the orbit stick",
                point_in(&the_element(&window, "CameraPanel::orbit"), 0.5, 0.5),
            ),
            (
                "the look stick",
                point_in(&the_element(&window, "CameraPanel::look"), 0.5, 0.5),
            ),
            (
                "the frame stick",
                point_in(&the_element(&window, "CameraPanel::frame"), 0.5, 0.5),
            ),
        ];
        for (what, at) in places {
            window
                .window()
                .dispatch_event(slint::platform::WindowEvent::PointerMoved { position: at });
            assert_eq!(cursor(&window), hover, "{what} under the pointer");
            hold_at(&window, at);
            let nudged = slint::LogicalPosition::new(at.x, at.y + 1.0);
            window
                .window()
                .dispatch_event(slint::platform::WindowEvent::PointerMoved { position: nudged });
            assert_eq!(cursor(&window), held, "{what} held");
            release_at(&window, nudged);
            let_pass(400);
        }
    }
}

/// Holding the orbit joystick up and to the right, clear of the arrows, keeps
/// the camera traveling east, and in the Sun-fixed mode it moves the time of
/// day instead and leaves the longitude alone.
#[test]
fn test_a_held_orbit_joystick_travels_east_in_either_mode() {
    for sun_fixed in [false, true] {
        let (window, _sent) = wired_window();
        window.set_camera_position(CameraPositionSettings {
            longitude: 10.0,
            sun_fixed,
            solar_time: 6.0,
            ..window.get_camera_position()
        });
        let stick = the_element(&window, "CameraPanel::orbit");
        let push = point_in(&stick, 0.72, 0.3);
        hold_at(&window, push);
        let mut readings = Vec::new();
        for _ in 0..5 {
            let_pass(48);
            let position = window.get_camera_position();
            readings.push(if sun_fixed {
                position.solar_time
            } else {
                position.longitude
            });
            if sun_fixed {
                approx::assert_relative_eq!(position.longitude, 10.0);
            }
        }
        release_at(&window, push);
        assert!(
            readings.windows(2).all(|pair| pair[1] > pair[0]),
            "sun_fixed = {sun_fixed}: the camera did not keep traveling east: {readings:?}"
        );
        let settled = window.get_camera_position();
        let_pass(100);
        assert_eq!(
            window.get_camera_position(),
            settled,
            "the camera stops when the knob is let go"
        );
    }
}

/// The look and frame ↺ badges are in the tree exactly while their values
/// differ from the defaults, and a click on one brings them back.
#[test]
fn test_the_look_and_frame_resets_show_while_modified_and_clear_it() {
    let (window, _sent) = wired_window();
    let badges = |window: &MainWindow| {
        (
            ElementHandle::find_by_element_id(window, "CameraPanel::look-reset").count(),
            ElementHandle::find_by_element_id(window, "CameraPanel::frame-reset").count(),
        )
    };
    assert_eq!(badges(&window), (0, 0), "nothing to reset at the defaults");

    let defaults = window.get_defaults();
    let mut orientation = window.get_camera_orientation();
    orientation.pitch = defaults.camera_orientation.pitch + 12.0;
    window.set_camera_orientation(orientation);
    assert_eq!(badges(&window), (1, 0));
    let mut framing = window.get_framing();
    framing.offset_x = defaults.framing.offset_x - 0.4;
    window.set_framing(framing);
    assert_eq!(badges(&window), (1, 1));

    for id in ["CameraPanel::look-reset", "CameraPanel::frame-reset"] {
        press_at(&window, point_in(&the_element(&window, id), 0.5, 0.5));
        let_pass(400);
    }
    assert_eq!(window.get_camera_orientation(), defaults.camera_orientation);
    assert_eq!(window.get_framing(), defaults.framing);
    assert_eq!(badges(&window), (0, 0));
}

/// The zoom slider takes the value under the pointer, except near the mark,
/// where it snaps to the default.
#[test]
fn test_the_zoom_slider_snaps_to_the_mark() {
    let (window, sent) = wired_window();
    let default = window.get_defaults().camera_position.zoom;
    let slider = the_element(&window, "CameraPanel::zoom-slider");
    let height = slider.size().height;
    let at = |zoom: f32| point_in(&slider, 0.5, (4.0 + zoom * (height - 8.0)) / height);

    press_at(&window, at(0.9));
    let far = window.get_camera_position().zoom;
    approx::assert_relative_eq!(far, 0.9, epsilon = 0.02);
    press_at(&window, at(default + 0.02));
    approx::assert_relative_eq!(window.get_camera_position().zoom, default);
    approx::assert_relative_eq!(last_pushed(&sent).camera.zoom, default);
}

/// F1 opens the sheet and closes it again, Esc closes it, and so does a click
/// outside its card.
#[test]
fn test_f1_opens_the_shortcut_sheet_and_escape_closes_it() {
    use slint::platform::Key;

    let (window, _sent) = wired_window();
    let sheets = |window: &MainWindow| {
        ElementHandle::find_by_element_id(window, "MainWindow::shortcut-sheet").count()
    };
    click_the_globe(&window);
    assert_eq!(sheets(&window), 0);
    tap(&window, Key::F1);
    assert_eq!(sheets(&window), 1, "F1 opens the sheet");
    tap(&window, Key::F1);
    assert_eq!(sheets(&window), 0, "F1 closes it");
    tap(&window, Key::F1);
    tap(&window, Key::Escape);
    assert_eq!(sheets(&window), 0, "Esc closes it");

    tap(&window, Key::F1);
    assert_eq!(sheets(&window), 1);
    let [_, top, right, _] = edges(&the_element(&window, "MainWindow::image-container"));
    press_at(
        &window,
        slint::LogicalPosition::new(right - 20.0, top + 20.0),
    );
    assert_eq!(sheets(&window), 0, "a click outside the card closes it");
}

/// The sheet opened with the panel's ? button closes on Esc though a sidebar
/// control had the keyboard.
#[test]
fn test_escape_closes_the_sheet_the_help_button_opened() {
    use slint::platform::Key;

    let (window, _sent) = wired_window();
    let sheets = |window: &MainWindow| {
        ElementHandle::find_by_element_id(window, "MainWindow::shortcut-sheet").count()
    };
    let slider = slider_of(&the_element(
        &window,
        "CameraPositionGroup::latitude-slider",
    ));
    press_at(&window, point_in(&slider, 0.5, 0.5));
    press_at(
        &window,
        point_in(&the_element(&window, "CameraPanel::help-button"), 0.5, 0.5),
    );
    assert_eq!(sheets(&window), 1, "the ? button opens the sheet");
    tap(&window, Key::Escape);
    assert_eq!(sheets(&window), 0, "Esc closes it");
}

/// A bare click on the globe and the keys teach nothing about the mouse, so
/// the first use of the orbit control still names its gesture; a drag of the
/// globe that moved does, and then the control shows no tip.
#[test]
fn test_only_a_mouse_gesture_that_moved_counts_as_used() {
    use slint::platform::{Key, PointerEventButton, WindowEvent};

    let tips = |window: &MainWindow| all_of(window, "GestureTip").len();
    let step = |window: &MainWindow| {
        press_at(
            window,
            point_in(&the_element(window, "CameraPanel::right-arrow"), 0.5, 0.5),
        );
    };

    let (window, _sent) = wired_window();
    click_the_globe(&window);
    tap(&window, Key::RightArrow);
    step(&window);
    assert_eq!(tips(&window), 1, "the tip names the left drag");

    let (window, _sent) = wired_window();
    let size = window.window().size().to_logical(1.0);
    let from = slint::LogicalPosition::new(size.width - 300.0, size.height / 2.0);
    let to = slint::LogicalPosition::new(from.x + 40.0, from.y);
    hold_at(&window, from);
    window
        .window()
        .dispatch_event(WindowEvent::PointerMoved { position: to });
    window
        .window()
        .dispatch_event(WindowEvent::PointerReleased {
            position: to,
            button: PointerEventButton::Left,
        });
    step(&window);
    assert_eq!(tips(&window), 0, "the left drag was used already");
}

/// The first-use tip stays inside the preview, centered on it, and keeps its
/// text on itself: on one line in the default window, wrapped in the
/// narrowest one with the tip grown around the lines.
#[test]
fn test_the_gesture_tip_fits_the_preview() {
    let mut line_height = None;
    for width in [1000, 520] {
        let (window, _sent) = wired_window();
        window
            .window()
            .set_size(slint::PhysicalSize::new(width, 600));
        press_at(
            &window,
            point_in(&the_element(&window, "CameraPanel::right-arrow"), 0.5, 0.5),
        );
        let tips = all_of(&window, "GestureTip");
        assert_eq!(tips.len(), 1, "{width} px: the orbit control shows its tip");
        let tip = edges(&tips[0]);
        let preview = edges(&the_element(&window, "MainWindow::image-container"));
        assert!(
            tip[0] >= preview[0] && tip[2] <= preview[2],
            "{width} px: the tip {}..{} leaves the preview {}..{}",
            tip[0],
            tip[2],
            preview[0],
            preview[2]
        );
        approx::assert_abs_diff_eq!(
            f32::midpoint(tip[0], tip[2]),
            f32::midpoint(preview[0], preview[2]),
            epsilon = 0.5
        );
        for id in [
            "GestureTip::label",
            "GestureTip::glyph",
            "GestureTip::message",
        ] {
            let part = edges(&the_element(&window, id));
            assert!(
                part[0] >= tip[0] && part[1] >= tip[1] && part[2] <= tip[2] && part[3] <= tip[3],
                "{width} px: {id} at {part:?} is not on the tip at {tip:?}"
            );
        }
        let message = edges(&the_element(&window, "GestureTip::message"));
        let height = message[3] - message[1];
        match line_height {
            None => line_height = Some(height),
            Some(line) => assert!(
                height > 1.5 * line,
                "{width} px: the text keeps one line's height, {height} px"
            ),
        }
    }
}

/// H hides the overlays and shows them again, the corner button brings them
/// back too, and the choice is saved with the window's settings.
#[test]
fn test_h_hides_and_shows_the_overlays() {
    let (window, _sent) = wired_window();
    click_the_globe(&window);
    tap(&window, "h");
    assert!(window.get_overlays_hidden(), "H hides the overlays");
    let saved = ui_callbacks::read_config_from_window_onto(
        &window,
        &AA_COUNTS,
        &AppConfig::default(),
        false,
    );
    assert!(saved.overlays_hidden, "the hidden overlays are saved");
    tap(&window, "h");
    assert!(!window.get_overlays_hidden(), "H again shows them");

    tap(&window, "h");
    press_at(
        &window,
        point_in(&the_element(&window, "MainWindow::show-button"), 0.5, 0.5),
    );
    assert!(
        !window.get_overlays_hidden(),
        "the corner button shows them"
    );
}

/// The frame guides are off at every start, the panel's button and F toggle
/// them, H hides them with the other overlays, and nothing of them is saved.
#[test]
fn test_the_frame_guides_toggle_and_hide_with_the_overlays() {
    let (window, _sent) = wired_window();
    assert!(!window.get_guides_shown(), "the guides are off at start");
    assert!(!window.get_guides_visible());

    press_at(
        &window,
        point_in(
            &the_element(&window, "CameraPanel::guides-button"),
            0.5,
            0.5,
        ),
    );
    assert!(window.get_guides_shown(), "the button shows the guides");
    assert!(window.get_guides_visible());
    press_at(
        &window,
        point_in(
            &the_element(&window, "CameraPanel::guides-button"),
            0.5,
            0.5,
        ),
    );
    assert!(!window.get_guides_shown(), "the button hides them again");

    click_the_globe(&window);
    tap(&window, "f");
    assert!(window.get_guides_shown(), "F shows the guides");
    tap(&window, "h");
    assert!(
        window.get_guides_shown() && !window.get_guides_visible(),
        "H hides the guides with the overlays and leaves them on"
    );
    tap(&window, "h");
    assert!(window.get_guides_visible(), "H again brings them back");
    tap(&window, "f");
    assert!(!window.get_guides_shown(), "F again hides them");

    let read = |window: &MainWindow| {
        ui_callbacks::read_config_from_window_onto(window, &AA_COUNTS, &AppConfig::default(), false)
    };
    let off = read(&window);
    tap(&window, "f");
    assert_eq!(read(&window), off, "the guides are not a setting");
}
