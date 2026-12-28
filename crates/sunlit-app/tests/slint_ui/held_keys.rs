//! Keys held to move the camera.

use slint::ComponentHandle;
use sunlit_core::engine::excursion::ExcursionCommand;
use sunlit_earth::{CameraPositionSettings, MainWindow};

use crate::support::find::the_labeled;
use crate::support::input::{
    HOLD_ENDING_PRESSES, click_the_globe, key_down, key_up, let_pass, tap,
};
use crate::support::scene::{camera, excursion_commands, running_at};
use crate::support::window::{release_every_modifier, set_longitude, wired_window};

/// A held arrow orbits the camera for as long as it is held, and with Shift
/// held it swings the look instead.
#[test]
fn test_held_arrows_orbit_and_with_shift_look() {
    use slint::platform::Key;

    let (window, _sent) = wired_window();
    click_the_globe(&window);
    let start = window.get_camera_position();
    key_down(&window, Key::RightArrow);
    let_pass(200);
    key_up(&window, Key::RightArrow);
    let turned = window.get_camera_position();
    assert!(
        turned.longitude > start.longitude + 1.0,
        "the right arrow travels east: {} to {}",
        start.longitude,
        turned.longitude
    );
    let_pass(100);
    assert_eq!(window.get_camera_position(), turned, "and stops on release");

    let pitch = window.get_camera_orientation().pitch;
    key_down(&window, Key::Shift);
    key_down(&window, Key::UpArrow);
    let_pass(200);
    key_up(&window, Key::UpArrow);
    key_up(&window, Key::Shift);
    assert!(window.get_camera_orientation().pitch > pitch + 1.0);
    assert_eq!(
        window.get_camera_position(),
        turned,
        "Shift leaves the orbit alone"
    );
}

/// Every number of the camera the keys move.
fn camera_numbers(window: &MainWindow) -> [f32; 7] {
    let position = window.get_camera_position();
    let orientation = window.get_camera_orientation();
    let framing = window.get_framing();
    [
        position.longitude,
        position.latitude,
        orientation.tilt,
        orientation.yaw,
        orientation.pitch,
        framing.offset_x,
        framing.offset_y,
    ]
}

/// The camera after `key` is held for a fifth of a second with `modifier`
/// held around it, in a window of its own.
fn camera_after_holding(
    modifier: Option<slint::platform::Key>,
    key: impl Into<slint::SharedString>,
) -> [f32; 7] {
    let (window, _sent) = wired_window();
    click_the_globe(&window);
    let key = key.into();
    if let Some(modifier) = modifier {
        key_down(&window, modifier);
    }
    key_down(&window, key.clone());
    let_pass(200);
    key_up(&window, key);
    if let Some(modifier) = modifier {
        key_up(&window, modifier);
    }
    let_pass(100);
    camera_numbers(&window)
}

/// W, A, S and D move the camera exactly as the up, left, down and right
/// arrows do, alone, with Shift (which gives the capital) and with Ctrl.
#[test]
fn test_wasd_moves_the_camera_as_the_arrows_do() {
    use slint::platform::Key;

    let still = {
        let (window, _sent) = wired_window();
        camera_numbers(&window)
    };
    for (modifier, what) in [
        (None, "alone"),
        (Some(Key::Shift), "with Shift"),
        (Some(Key::Control), "with Ctrl"),
    ] {
        for (arrow, letter) in [
            (Key::UpArrow, "w"),
            (Key::LeftArrow, "a"),
            (Key::DownArrow, "s"),
            (Key::RightArrow, "d"),
        ] {
            let letter = if modifier == Some(Key::Shift) {
                letter.to_uppercase()
            } else {
                letter.to_owned()
            };
            let by_arrow = camera_after_holding(modifier, arrow);
            let by_letter = camera_after_holding(modifier, letter.as_str());
            assert!(
                by_arrow
                    .iter()
                    .zip(still)
                    .any(|(a, b)| (a - b).abs() > 1e-3),
                "{arrow:?} {what} moves the camera"
            );
            for (a, b) in by_arrow.iter().zip(by_letter) {
                approx::assert_relative_eq!(*a, b, epsilon = 1e-4);
            }
        }
    }
}

/// Leaving the Sun-fixed mode while an orbit step eases the time of day ends
/// the ease: the longitude the switch converted stays, rather than taking
/// the rest of the eased time of day as degrees.
#[test]
fn test_the_sun_fixed_switch_ends_an_orbit_ease() {
    let (window, _sent) = wired_window();
    window.set_camera_position(CameraPositionSettings {
        longitude: 10.0,
        sun_fixed: true,
        solar_time: 6.0,
        ..window.get_camera_position()
    });
    window.invoke_camera_orbit_step(1, 0);
    let_pass(48);
    assert!(
        window.get_camera_position().solar_time > 6.0,
        "the premise: the step is on its way"
    );
    the_labeled(&window, "Fixed toward the Sun").invoke_accessible_default_action();
    let switched = window.get_camera_position();
    assert!(!switched.sun_fixed);
    let_pass(400);
    assert_eq!(window.get_camera_position(), switched);
    assert!(!window.get_camera_easing());
}

/// A drag of the globe while an orbit step eases ends the ease, and the
/// camera stays where the drag put it.
#[test]
fn test_a_globe_drag_ends_an_orbit_ease() {
    let (window, _sent) = wired_window();
    set_longitude(&window, 10.0);
    window.invoke_camera_orbit_step(1, 0);
    let_pass(48);
    assert!(
        window.get_camera_position().longitude > 10.0,
        "the premise: the step is on its way"
    );
    window.invoke_mouse_drag_globe_begin();
    window.invoke_mouse_drag_globe(120.0, 0.0);
    let dragged = window.get_camera_position();
    let_pass(400);
    assert_eq!(window.get_camera_position(), dragged);
    assert!(!window.get_camera_easing());
}

/// A held key let go while Ctrl, Alt or the Windows key (⌘ on macOS) is
/// down stops what it moved, though those modifiers send a press of most of
/// these keys to the window; and so does one let go after Shift or Alt
/// changed the text it gives, as Shift turns - into _. A key held by its
/// text has stopped at Alt's press already; an arrow stops at its release.
#[test]
fn test_a_held_key_let_go_under_a_modifier_stops_the_camera() {
    use slint::SharedString;
    use slint::platform::Key;

    let held: Vec<SharedString> = vec![
        Key::LeftArrow.into(),
        Key::RightArrow.into(),
        Key::UpArrow.into(),
        Key::DownArrow.into(),
        "w".into(),
        "a".into(),
        "s".into(),
        "d".into(),
        "q".into(),
        "e".into(),
        "+".into(),
        "=".into(),
        "-".into(),
    ];
    let mut cases: Vec<(SharedString, Key, SharedString)> = Vec::new();
    for modifier in [Key::Control, Key::Alt, Key::Meta] {
        cases.extend(held.iter().map(|key| (key.clone(), modifier, key.clone())));
    }
    cases.extend([
        ("-".into(), Key::Shift, "_".into()),
        ("+".into(), Key::Shift, "*".into()),
        ("q".into(), Key::Alt, "œ".into()),
    ]);
    for (pressed, modifier, released) in cases {
        let what = format!("{pressed:?} let go as {released:?} with {modifier:?} down");
        let (window, _sent) = wired_window();
        click_the_globe(&window);
        let still = camera(&window);
        key_down(&window, pressed.clone());
        let_pass(50);
        assert_ne!(camera(&window), still, "{what}: the press moves the camera");
        key_down(&window, modifier);
        key_up(&window, released);
        key_up(&window, modifier);
        let stopped = camera(&window);
        let_pass(300);
        assert_eq!(camera(&window), stopped, "{what}: the camera keeps moving");
    }
}

/// A held key let go after `AltGr` changed the text it gives, as on a German
/// layout `AltGr` turns q into @, e into € and + into ~, stops what it moved,
/// with `AltGr` alone and with Ctrl held as well: `AltGr`'s press stops it
/// before the release comes.
#[test]
fn test_a_held_key_let_go_under_altgr_stops_the_camera() {
    use slint::platform::Key;

    let cases: [(&str, &[Key], &str); 3] = [
        ("q", &[Key::AltGr], "@"),
        ("e", &[Key::Control, Key::AltGr], "€"),
        ("+", &[Key::AltGr], "~"),
    ];
    for (pressed, modifiers, released) in cases {
        let what = format!("{pressed:?} let go as {released:?} with {modifiers:?} down");
        let (window, _sent) = wired_window();
        click_the_globe(&window);
        let still = camera(&window);
        key_down(&window, pressed);
        let_pass(50);
        assert_ne!(camera(&window), still, "{what}: the press moves the camera");
        for &modifier in modifiers {
            key_down(&window, modifier);
        }
        key_up(&window, released);
        for &modifier in modifiers.iter().rev() {
            key_up(&window, modifier);
        }
        let stopped = camera(&window);
        let_pass(300);
        assert_eq!(camera(&window), stopped, "{what}: the camera keeps moving");
    }
}

/// A held key let go after Ctrl and Alt went down and changed the text it
/// gives as `AltGr` would, as Windows lets left Ctrl + left Alt do on a
/// German layout or a US International one, where they turn w into å, stops
/// what it moved, though on Windows Slint then reports neither Ctrl nor Alt
/// in the release's modifiers; and so does one pressed under Alt alone. Alt's
/// press, or Ctrl's joining it, stops the key before the release comes.
#[test]
fn test_a_held_key_let_go_under_ctrl_and_alt_as_altgr_stops_the_camera() {
    use slint::platform::Key;

    let cases: [(&[Key], &str, &[Key], &str); 4] = [
        (&[], "q", &[Key::Control, Key::Alt], "@"),
        (&[], "e", &[Key::Control, Key::Alt], "€"),
        (&[], "+", &[Key::Control, Key::Alt], "~"),
        (&[Key::Alt], "w", &[Key::Control], "å"),
    ];
    for (before, pressed, after, released) in cases {
        let what = format!(
            "{pressed:?} pressed with {before:?} down, let go as {released:?} after {after:?}"
        );
        let (window, _sent) = wired_window();
        click_the_globe(&window);
        let still = camera(&window);
        for &modifier in before {
            key_down(&window, modifier);
        }
        key_down(&window, pressed);
        let_pass(50);
        assert_ne!(camera(&window), still, "{what}: the press moves the camera");
        for &modifier in after {
            key_down(&window, modifier);
        }
        key_up(&window, released);
        let stopped = camera(&window);
        let_pass(300);
        assert_eq!(camera(&window), stopped, "{what}: the camera keeps moving");
        for &modifier in before.iter().chain(after) {
            key_up(&window, modifier);
        }
    }
}

/// W pressed under Ctrl and Alt moves the frame on while another key comes
/// up under the same Ctrl and Alt, and stops when W is let go.
#[test]
fn test_a_release_under_the_same_ctrl_and_alt_leaves_a_held_key_at_work() {
    use slint::platform::Key;

    let (window, _sent) = wired_window();
    click_the_globe(&window);
    key_down(&window, Key::Control);
    key_down(&window, Key::Alt);
    key_down(&window, "w");
    let_pass(50);
    tap(&window, "x");
    let tapped = camera(&window);
    let_pass(100);
    assert_ne!(camera(&window), tapped, "the frame stops while W is held");
    key_up(&window, "w");
    let stopped = camera(&window);
    let_pass(300);
    assert_eq!(
        camera(&window),
        stopped,
        "the frame goes on after W is let go"
    );
    key_up(&window, Key::Alt);
    key_up(&window, Key::Control);
}

/// A key pressed with Shift and let go after it, as + is Shift + 1 on a
/// Swiss German layout and comes up as 1, stops what it moved.
#[test]
fn test_a_held_key_let_go_after_its_shift_stops_the_camera() {
    use slint::platform::Key;

    let (window, _sent) = wired_window();
    click_the_globe(&window);
    let still = camera(&window);
    key_down(&window, Key::Shift);
    key_down(&window, "+");
    let_pass(50);
    assert_ne!(camera(&window), still, "the press zooms");
    key_up(&window, Key::Shift);
    key_up(&window, "1");
    let stopped = camera(&window);
    let_pass(300);
    assert_eq!(camera(&window), stopped, "the zoom goes on");
}

/// Another key tapped under the Shift a held key went down with leaves the
/// held key at work.
#[test]
fn test_a_tap_under_the_same_shift_leaves_a_held_key_at_work() {
    use slint::platform::Key;

    let (window, _sent) = wired_window();
    click_the_globe(&window);
    key_down(&window, Key::Shift);
    key_down(&window, "W");
    let_pass(50);
    tap(&window, "!");
    let tapped = camera(&window);
    let_pass(100);
    assert_ne!(camera(&window), tapped, "the look stops while W is held");
    key_up(&window, "W");
    let stopped = camera(&window);
    let_pass(300);
    assert_eq!(
        camera(&window),
        stopped,
        "the look goes on after W is let go"
    );
    key_up(&window, Key::Shift);
}

/// A key held by its text stops when Alt or `AltGr` goes down, or Ctrl joins
/// Alt, though its release never reaches the preview: under them many layouts
/// make that release a dead key, as `AltGr` does with − on a Swiss German one,
/// and Slint drops a key event that gives no text.
#[test]
fn test_alt_or_altgr_pressed_during_a_hold_stops_the_camera() {
    for (before, pressed) in HOLD_ENDING_PRESSES {
        let held: &[&str] = if before.is_empty() {
            &["w", "a", "s", "d", "+", "=", "-", "q", "e"]
        } else {
            &["w", "a", "s", "d"]
        };
        for &key in held {
            let what = format!("{key:?} held with {before:?} down, then {pressed:?}");
            let (window, _sent) = wired_window();
            click_the_globe(&window);
            let still = camera(&window);
            for &modifier in before {
                key_down(&window, modifier);
            }
            key_down(&window, key);
            let_pass(50);
            assert_ne!(camera(&window), still, "{what}: the press moves the camera");
            for &modifier in pressed {
                key_down(&window, modifier);
            }
            for &modifier in before.iter().chain(pressed).rev() {
                key_up(&window, modifier);
            }
            let stopped = camera(&window);
            let_pass(300);
            assert_eq!(camera(&window), stopped, "{what}: the camera keeps moving");
        }
    }
}

/// A held key let go after Shift changed its text into another key of the
/// preview's stops what it moved: where = is Shift + 0, as on German, Spanish
/// and Nordic layouts, = comes up as 0, and where - and = share a key, as on
/// Japanese and Dutch ones, each comes up as the other.
#[test]
fn test_a_held_key_let_go_as_another_key_of_the_preview_stops_the_camera() {
    use slint::platform::Key;

    for (shift_at_press, pressed, released) in
        [(true, "=", "0"), (false, "-", "="), (true, "=", "-")]
    {
        let what = if shift_at_press {
            format!("{pressed:?} pressed under Shift, let go as {released:?} after it")
        } else {
            format!("{pressed:?} held, let go as {released:?} under Shift")
        };
        let (window, _sent) = wired_window();
        click_the_globe(&window);
        let still = camera(&window);
        if shift_at_press {
            key_down(&window, Key::Shift);
        }
        key_down(&window, pressed);
        let_pass(50);
        assert_ne!(camera(&window), still, "{what}: the press zooms");
        if shift_at_press {
            key_up(&window, Key::Shift);
            key_up(&window, released);
        } else {
            key_down(&window, Key::Shift);
            key_up(&window, released);
            key_up(&window, Key::Shift);
        }
        let stopped = camera(&window);
        let_pass(300);
        assert_eq!(camera(&window), stopped, "{what}: the zoom goes on");
        release_every_modifier(&window);
    }
}

/// K and 0 pause and go back to the time setting, nothing held or with W
/// held under the same modifiers, which keeps moving.
#[test]
fn test_keys_that_hold_nothing_do_their_job_and_leave_a_held_key_at_work() {
    for hold in [None, Some("w")] {
        let what = format!("with {hold:?} held");
        let (window, sent) = wired_window();
        click_the_globe(&window);
        running_at(&window, 60);
        let _ = excursion_commands(&sent);
        if let Some(key) = hold {
            key_down(&window, key);
            let_pass(50);
        }
        tap(&window, "k");
        tap(&window, "0");
        assert_eq!(
            excursion_commands(&sent).0,
            [ExcursionCommand::Pause, ExcursionCommand::End],
            "{what}: K pauses and 0 goes back to the setting"
        );
        if let Some(key) = hold {
            let moving = camera(&window);
            let_pass(100);
            assert_ne!(camera(&window), moving, "{what}: the orbit stops");
            key_up(&window, key);
        }
    }
}

/// A held key goes on through a tap of another held key under Shift, let go
/// before or after Shift.
#[test]
fn test_a_tap_under_shift_leaves_a_key_held_without_it_at_work() {
    use slint::platform::Key;

    for (released, shift_first) in [("A", false), ("a", true)] {
        let what = format!("Shift + A let go as {released:?}, Shift first: {shift_first}");
        let (window, _sent) = wired_window();
        click_the_globe(&window);
        key_down(&window, "w");
        let_pass(50);
        key_down(&window, Key::Shift);
        key_down(&window, "A");
        let_pass(20);
        if shift_first {
            key_up(&window, Key::Shift);
            key_up(&window, released);
        } else {
            key_up(&window, released);
            key_up(&window, Key::Shift);
        }
        let moving = camera(&window);
        let_pass(100);
        assert_ne!(camera(&window), moving, "{what}: W stops");
        key_up(&window, "w");
        release_every_modifier(&window);
    }
}

/// A held key goes on through a tap of an arrow or of Q under Shift, whose
/// release ends the key it pressed and judges nothing else.
#[test]
fn test_a_tap_of_an_arrow_or_q_under_shift_leaves_a_key_held_without_it_at_work() {
    use slint::platform::Key;

    let taps: [(&str, slint::SharedString, slint::SharedString); 6] = [
        ("left", Key::LeftArrow.into(), Key::LeftArrow.into()),
        ("right", Key::RightArrow.into(), Key::RightArrow.into()),
        ("up", Key::UpArrow.into(), Key::UpArrow.into()),
        ("down", Key::DownArrow.into(), Key::DownArrow.into()),
        ("Q", "Q".into(), "Q".into()),
        ("Q let go as q", "Q".into(), "q".into()),
    ];
    for (name, pressed, released) in taps {
        let what = format!("Shift + {name} tapped");
        let (window, _sent) = wired_window();
        click_the_globe(&window);
        key_down(&window, "w");
        let_pass(50);
        key_down(&window, Key::Shift);
        key_down(&window, pressed);
        let_pass(20);
        key_up(&window, released);
        let moving = camera(&window);
        let_pass(100);
        assert_ne!(camera(&window), moving, "{what}: W stops");
        key_up(&window, "w");
        release_every_modifier(&window);
    }
}

/// A held key goes on through a + typed under the Shift it went down with
/// and let go as = after Shift, as the US layout gives them.
#[test]
fn test_a_release_that_ends_its_own_key_leaves_another_held_key_at_work() {
    use slint::platform::Key;

    let (window, _sent) = wired_window();
    click_the_globe(&window);
    key_down(&window, Key::Shift);
    key_down(&window, "W");
    key_down(&window, "+");
    let_pass(50);
    key_up(&window, Key::Shift);
    key_up(&window, "=");
    let moving = camera(&window);
    let_pass(100);
    assert_ne!(camera(&window), moving, "W stops");
    key_up(&window, "w");
    release_every_modifier(&window);
}

/// A key's repeated presses keep it held while it holds, and do not take up
/// again a hold that Alt or `AltGr` ended while the key stayed down.
#[test]
fn test_a_repeated_press_keeps_a_hold_but_does_not_take_up_an_ended_one() {
    use slint::platform::WindowEvent;

    for (before, pressed) in HOLD_ENDING_PRESSES {
        let held: &[&str] = if before.is_empty() {
            &["w", "a", "s", "d", "+", "=", "-", "q", "e"]
        } else {
            &["w", "a", "s", "d"]
        };
        for &key in held {
            let what = format!("{key:?} held with {before:?} down, then {pressed:?}");
            let (window, _sent) = wired_window();
            click_the_globe(&window);
            for &modifier in before {
                key_down(&window, modifier);
            }
            key_down(&window, key);
            let_pass(50);
            window
                .window()
                .dispatch_event(WindowEvent::KeyPressRepeated { text: key.into() });
            let moving = camera(&window);
            let_pass(50);
            assert_ne!(camera(&window), moving, "{what}: a repeat stops the camera");
            for &modifier in pressed {
                key_down(&window, modifier);
            }
            window
                .window()
                .dispatch_event(WindowEvent::KeyPressRepeated { text: key.into() });
            let stopped = camera(&window);
            let_pass(300);
            assert_eq!(camera(&window), stopped, "{what}: a repeat moves it again");
            key_up(&window, key);
            release_every_modifier(&window);
        }
    }
}

/// An arrow goes on through Alt, `AltGr` and Ctrl with Alt, whose presses
/// end the keys held by their text, and stops when let go.
#[test]
fn test_an_arrow_held_through_alt_or_altgr_moves_on_until_let_go() {
    use slint::platform::Key;

    for (before, pressed) in HOLD_ENDING_PRESSES {
        for arrow in [
            Key::LeftArrow,
            Key::RightArrow,
            Key::UpArrow,
            Key::DownArrow,
        ] {
            let what = format!("{arrow:?} held with {before:?} down, then {pressed:?}");
            let (window, _sent) = wired_window();
            click_the_globe(&window);
            for &modifier in before {
                key_down(&window, modifier);
            }
            key_down(&window, arrow);
            let_pass(50);
            for &modifier in pressed {
                key_down(&window, modifier);
            }
            let moving = camera(&window);
            let_pass(100);
            assert_ne!(camera(&window), moving, "{what}: the arrow stops");
            key_up(&window, arrow);
            let stopped = camera(&window);
            let_pass(300);
            assert_eq!(
                camera(&window),
                stopped,
                "{what}: it goes on after the arrow is let go"
            );
            release_every_modifier(&window);
        }
    }
}

/// Shift or Ctrl pressed while W is held turns the orbit into the look or
/// the frame and stops nothing.
#[test]
fn test_shift_or_ctrl_pressed_during_a_hold_turns_it_to_look_or_frame() {
    use slint::platform::Key;

    for (modifier, look) in [(Key::Shift, true), (Key::Control, false)] {
        let what = format!("W held, then {modifier:?}");
        let (window, _sent) = wired_window();
        click_the_globe(&window);
        key_down(&window, "w");
        let_pass(50);
        key_down(&window, modifier);
        let_pass(20);
        let orientation = window.get_camera_orientation();
        let framing = window.get_framing();
        let_pass(100);
        if look {
            assert_ne!(
                window.get_camera_orientation(),
                orientation,
                "{what}: the look stops"
            );
        } else {
            assert_ne!(window.get_framing(), framing, "{what}: the frame stops");
        }
        key_up(&window, if look { "W" } else { "w" });
        key_up(&window, modifier);
    }
}

/// A key held under Alt, `AltGr`, or Ctrl and Alt, and let go after one of
/// them came up as other text than its press gave, stops what it moved; on
/// Windows so does a + that Ctrl and Alt gave as `AltGr` would, which Slint
/// reports under neither.
#[test]
fn test_a_key_held_under_alt_or_altgr_let_go_after_it_stops_the_camera() {
    use slint::platform::Key;

    let mut cases: Vec<(&[Key], &str, &[Key])> = vec![
        (&[Key::AltGr], "-", &[Key::AltGr]),
        (&[Key::Alt], "w", &[Key::Alt]),
        (&[Key::Control, Key::Alt], "w", &[Key::Control]),
        (&[Key::ControlR, Key::Alt], "w", &[Key::ControlR]),
    ];
    // Elsewhere Slint keeps Ctrl and Alt on that +, so its press goes to the
    // window.
    if cfg!(windows) {
        cases.push((&[Key::Control, Key::Alt], "+", &[Key::Control]));
    }
    for (down, pressed, let_go) in cases {
        let what = format!("{pressed:?} pressed under {down:?}, let go after {let_go:?}");
        let (window, _sent) = wired_window();
        click_the_globe(&window);
        held_under_and_let_go_after(&window, down, pressed, let_go, &what);
        release_every_modifier(&window);
    }
}

/// Hold `pressed` under `down`, let go of `let_go`, let `pressed` go as text
/// no key of the preview gives, and check that the camera stops.
fn held_under_and_let_go_after(
    window: &MainWindow,
    down: &[slint::platform::Key],
    pressed: &str,
    let_go: &[slint::platform::Key],
    what: &str,
) {
    for &modifier in down {
        key_down(window, modifier);
    }
    let still = camera(window);
    key_down(window, pressed);
    let_pass(50);
    assert_ne!(camera(window), still, "{what}: the press moves the camera");
    for &modifier in let_go {
        key_up(window, modifier);
    }
    key_up(window, "x");
    let stopped = camera(window);
    let_pass(300);
    assert_eq!(camera(window), stopped, "{what}: the camera keeps moving");
}

/// The preview forgets the Ctrl and Alt keys it saw go down when it loses
/// the keyboard, which takes their releases with it: an Alt left down no
/// longer ends a W hold Ctrl joins, and a Ctrl left down no longer makes a
/// key held under the other Ctrl and Alt read as held under them both after
/// that Ctrl comes up.
#[test]
fn test_the_ctrl_and_alt_keys_are_forgotten_with_the_keyboard() {
    use slint::platform::Key;
    use slint::platform::WindowEvent;

    let lose_the_keyboard_with = |window: &MainWindow, key: Key| {
        key_down(window, key);
        window
            .window()
            .dispatch_event(WindowEvent::WindowActiveChanged(false));
        window
            .window()
            .dispatch_event(WindowEvent::WindowActiveChanged(true));
    };

    let (window, _sent) = wired_window();
    click_the_globe(&window);
    lose_the_keyboard_with(&window, Key::Alt);
    key_down(&window, "w");
    let_pass(50);
    key_down(&window, Key::Control);
    let_pass(20);
    let framing = window.get_framing();
    let_pass(100);
    assert_ne!(
        window.get_framing(),
        framing,
        "Ctrl after an Alt the preview forgot: the frame stops"
    );
    key_up(&window, "w");
    release_every_modifier(&window);

    for (forgotten, other) in [(Key::Control, Key::ControlR), (Key::ControlR, Key::Control)] {
        let what = format!("W held under {other:?} and Alt with {forgotten:?} forgotten");
        let (window, _sent) = wired_window();
        click_the_globe(&window);
        lose_the_keyboard_with(&window, forgotten);
        held_under_and_let_go_after(&window, &[other, Key::Alt], "w", &[other], &what);
        release_every_modifier(&window);
    }
}
