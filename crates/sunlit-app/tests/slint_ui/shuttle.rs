//! Keys held to shuttle through time.

use slint::ComponentHandle;
use sunlit_core::engine::excursion::{ExcursionCommand, ExcursionKind};

use crate::support::input::{
    HOLD_ENDING_PRESSES, click_the_globe, key_down, key_up, let_pass, tap,
};
use crate::support::scene::{excursion_commands, running_at};
use crate::support::window::{release_every_modifier, wired_window};

/// The rates of the commands to play, in the order they were sent.
fn rates_played(
    sent: &crossbeam_channel::Receiver<sunlit_core::engine::EngineCommand>,
) -> Vec<i32> {
    excursion_commands(sent)
        .0
        .into_iter()
        .filter_map(|command| match command {
            ExcursionCommand::Play { rate, .. } => Some(rate),
            _ => None,
        })
        .collect()
}

/// The clock's speeds, slowest first.
fn clock_ladder() -> Vec<i32> {
    ExcursionKind::Clock
        .ladder()
        .iter()
        .map(|&rate| i32::try_from(rate).expect("a rate"))
        .collect()
}

/// A held L steps once at once, then again after a pause and at a steady
/// pace after that, as further presses would, and stops when let go; held
/// on, it stops by itself at the fastest speed, and when the window loses
/// the keyboard.
#[test]
fn test_holding_l_keeps_shuttling_until_let_go_or_the_fastest() {
    let ladder = clock_ladder();
    let (window, sent) = wired_window();
    click_the_globe(&window);
    running_at(&window, ladder[1]);
    let _ = excursion_commands(&sent);

    key_down(&window, "l");
    assert_eq!(rates_played(&sent), [ladder[2]], "the press steps at once");
    let_pass(300);
    assert_eq!(
        rates_played(&sent),
        Vec::<i32>::new(),
        "and waits before it repeats"
    );
    let_pass(200);
    assert_eq!(rates_played(&sent), [ladder[3]], "then steps again");
    let_pass(200);
    assert_eq!(rates_played(&sent), [ladder[4]], "and again");
    key_up(&window, "l");
    let_pass(1000);
    assert_eq!(rates_played(&sent), Vec::<i32>::new(), "until it is let go");

    running_at(&window, ladder[1]);
    key_down(&window, "l");
    let_pass(400 + 200 * 20);
    let mut expected = ladder[2..].to_vec();
    expected.push(ladder[ladder.len() - 1]);
    assert_eq!(
        rates_played(&sent),
        expected,
        "held on, it stops once a step changes nothing"
    );
    key_up(&window, "l");

    running_at(&window, ladder[1]);
    key_down(&window, "l");
    let_pass(300);
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::WindowActiveChanged(false));
    let_pass(1000);
    assert_eq!(
        rates_played(&sent),
        [ladder[2]],
        "and it stops when the window loses the keyboard"
    );
}

/// A held J or L let go while a modifier is down stops stepping; under Alt,
/// Alt's press has stopped it already.
#[test]
fn test_a_shuttle_key_let_go_under_a_modifier_stops_stepping() {
    use slint::platform::Key;

    let ladder = clock_ladder();
    for key in ["j", "l"] {
        for modifier in [Key::Control, Key::Alt, Key::Meta, Key::Shift] {
            let what = format!("{key} let go with {modifier:?} down");
            let (window, sent) = wired_window();
            click_the_globe(&window);
            running_at(&window, ladder[ladder.len() / 2]);
            let _ = excursion_commands(&sent);
            key_down(&window, key);
            assert_eq!(
                excursion_commands(&sent).0.len(),
                1,
                "{what}: the press steps"
            );
            key_down(&window, modifier);
            if modifier == Key::Shift {
                key_up(&window, key.to_uppercase());
            } else {
                key_up(&window, key);
            }
            key_up(&window, modifier);
            let_pass(1500);
            assert_eq!(excursion_commands(&sent).0, [], "{what}: it keeps stepping");
        }
    }
}

/// A held J or L let go after Option, `AltGr` or Ctrl + Alt changed the text
/// it gives, as Option turns j into ∆ on macOS and `AltGr` turns l into ł on
/// a Polish layout, stops stepping: the modifier's press ends the hold before
/// the release comes.
#[test]
fn test_a_shuttle_key_let_go_as_other_text_stops_stepping() {
    use slint::platform::Key;

    let ladder = clock_ladder();
    let cases: [(&str, &[Key], &str); 3] = [
        ("j", &[Key::Alt], "∆"),
        ("l", &[Key::AltGr], "ł"),
        ("l", &[Key::Control, Key::Alt], "ł"),
    ];
    for (pressed, modifiers, released) in cases {
        let what = format!("{pressed:?} let go as {released:?} with {modifiers:?} down");
        let (window, sent) = wired_window();
        click_the_globe(&window);
        running_at(&window, ladder[ladder.len() / 2]);
        let _ = excursion_commands(&sent);
        key_down(&window, pressed);
        assert_eq!(
            excursion_commands(&sent).0.len(),
            1,
            "{what}: the press steps"
        );
        for &modifier in modifiers {
            key_down(&window, modifier);
        }
        key_up(&window, released);
        let_pass(1500);
        assert_eq!(excursion_commands(&sent).0, [], "{what}: it keeps stepping");
        for &modifier in modifiers.iter().rev() {
            key_up(&window, modifier);
        }
    }
}

/// A J or L hold ends when Alt or `AltGr` goes down, or Ctrl joins Alt,
/// though the key's release never reaches the preview, as `AltGr` makes J's
/// a dead key on a German layout under Linux.
#[test]
fn test_alt_or_altgr_pressed_during_a_shuttle_hold_stops_stepping() {
    let ladder = clock_ladder();
    for (_, pressed) in HOLD_ENDING_PRESSES
        .iter()
        .filter(|(before, _)| before.is_empty())
    {
        for key in ["j", "l"] {
            let what = format!("{key} held, then {pressed:?}");
            let (window, sent) = wired_window();
            click_the_globe(&window);
            running_at(&window, ladder[ladder.len() / 2]);
            let _ = excursion_commands(&sent);
            key_down(&window, key);
            assert_eq!(
                excursion_commands(&sent).0.len(),
                1,
                "{what}: the press steps"
            );
            for &modifier in *pressed {
                key_down(&window, modifier);
            }
            for &modifier in pressed.iter().rev() {
                key_up(&window, modifier);
            }
            let_pass(1500);
            assert_eq!(excursion_commands(&sent).0, [], "{what}: it keeps stepping");
        }
    }
}

/// A repeated press of J or L does not take up again a hold that Alt or
/// `AltGr` ended while the key stayed down.
#[test]
fn test_a_repeated_shuttle_press_does_not_take_up_an_ended_hold() {
    use slint::platform::WindowEvent;

    let ladder = clock_ladder();
    for (_, pressed) in HOLD_ENDING_PRESSES
        .iter()
        .filter(|(before, _)| before.is_empty())
    {
        for key in ["j", "l"] {
            let what = format!("{key} held, then {pressed:?}");
            let (window, sent) = wired_window();
            click_the_globe(&window);
            running_at(&window, ladder[ladder.len() / 2]);
            key_down(&window, key);
            for &modifier in *pressed {
                key_down(&window, modifier);
            }
            let _ = excursion_commands(&sent);
            window
                .window()
                .dispatch_event(WindowEvent::KeyPressRepeated { text: key.into() });
            let_pass(1500);
            assert_eq!(
                excursion_commands(&sent).0,
                [],
                "{what}: a repeat steps again"
            );
            key_up(&window, key);
            release_every_modifier(&window);
        }
    }
}

/// Shift or Ctrl pressed during a J or L hold leaves it stepping.
#[test]
fn test_shift_or_ctrl_pressed_during_a_shuttle_hold_leaves_it_stepping() {
    use slint::platform::Key;

    let ladder = clock_ladder();
    for key in ["j", "l"] {
        for modifier in [Key::Shift, Key::ShiftR, Key::Control, Key::ControlR] {
            let what = format!("{key} held, then {modifier:?}");
            let (window, sent) = wired_window();
            click_the_globe(&window);
            running_at(&window, ladder[ladder.len() / 2]);
            key_down(&window, key);
            let _ = excursion_commands(&sent);
            key_down(&window, modifier);
            let_pass(700);
            assert_ne!(
                excursion_commands(&sent).0,
                [],
                "{what}: the stepping stops"
            );
            key_up(&window, key);
            release_every_modifier(&window);
        }
    }
}

/// J pressed while L is held, or L while J is, takes the hold over and waits
/// its own full delay before it repeats, however soon after the first key it
/// came.
#[test]
fn test_a_shuttle_key_pressed_during_the_other_waits_its_own_delay() {
    let ladder = clock_ladder();
    for (first, second) in [("l", "j"), ("j", "l")] {
        for after in [100, 300, 600] {
            let what = format!("{second} {after} ms into a held {first}");
            let (window, sent) = wired_window();
            click_the_globe(&window);
            running_at(&window, ladder[ladder.len() / 2]);
            key_down(&window, first);
            let_pass(after);
            let _ = excursion_commands(&sent);
            key_down(&window, second);
            assert_eq!(
                excursion_commands(&sent).0.len(),
                1,
                "{what}: the press steps at once"
            );
            let_pass(350);
            assert_eq!(
                excursion_commands(&sent).0,
                [],
                "{what}: it repeats before its own delay"
            );
            let_pass(100);
            assert_eq!(
                excursion_commands(&sent).0.len(),
                1,
                "{what}: it repeats after its delay"
            );
            key_up(&window, second);
            key_up(&window, first);
        }
    }
}

/// K, Space, 0 and R end a J or L hold before they act, so the held key
/// does not take play up again; a new press of J or L does.
#[test]
fn test_k_space_0_and_r_end_a_shuttle_hold() {
    let ladder = clock_ladder();
    for held in ["j", "l"] {
        for key in ["k", " ", "0", "r"] {
            let what = format!("{key:?} during a held {held}");
            let (window, sent) = wired_window();
            click_the_globe(&window);
            running_at(&window, ladder[ladder.len() / 2]);
            key_down(&window, held);
            let_pass(100);
            tap(&window, key);
            let _ = excursion_commands(&sent);
            let_pass(1500);
            assert_eq!(
                excursion_commands(&sent).0,
                [],
                "{what}: the held key took play up again"
            );
            key_up(&window, held);
            key_down(&window, held);
            assert_eq!(
                excursion_commands(&sent).0.len(),
                1,
                "{what}: a new press steps"
            );
            key_up(&window, held);
        }
    }
}
