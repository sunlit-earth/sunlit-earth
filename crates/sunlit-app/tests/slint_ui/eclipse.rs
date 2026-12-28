//! Eclipse mode.

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use slint::ComponentHandle;
use sunlit_earth::{DateTimeSettings, MainWindow};

use crate::support::find::{edges, point_in, the_button, the_element, the_labeled};
use crate::support::input::{
    click_the_globe, hint_over, hold_at, let_pass, press_at, release_at, tap,
};
use crate::support::scene::{
    east_of, excursion_commands, last_pushed, open_the_bar, resolved, running_at,
};
use crate::support::window::wired_window;

/// The peak of the solar eclipse nearest `at`.
fn peak_near(at: time::OffsetDateTime) -> time::OffsetDateTime {
    sunlit_core::scene::eclipse::nearest(at)
        .expect("an eclipse near the date")
        .peak
}

/// Make `at` the window's time setting, as the date and time group holds it.
fn set_the_time(window: &MainWindow, at: time::OffsetDateTime) {
    let at = at.to_offset(time::UtcOffset::UTC);
    window.set_datetime(DateTimeSettings {
        use_custom: true,
        instant: sunlit_core::scene::scene_time::SceneTime::fixed(at)
            .to_config_string()
            .into(),
        hour: f32::from(at.hour()) + f32::from(at.minute()) / 60.0,
        day_of_year: f32::from(at.ordinal()),
        year: at.year(),
    });
    sunlit_earth::time_bar::refresh(window);
}

/// The window's time setting, `None` while live.
fn the_time(window: &MainWindow) -> Option<time::OffsetDateTime> {
    match sunlit_core::scene::scene_time::SceneTime::from_config_string(
        &window.get_datetime().instant,
    ) {
        Some(sunlit_core::scene::scene_time::SceneTime::Fixed(at))
            if window.get_datetime().use_custom =>
        {
            Some(at)
        }
        _ => None,
    }
}

fn following(window: &MainWindow) -> bool {
    window.get_camera_position().eclipse_follow
}

fn press_the_labeled(window: &MainWindow, label: &str) {
    press_at(window, point_in(&the_labeled(window, label), 0.5, 0.5));
}

/// A window in eclipse mode at the peak of the eclipse nearest `near`, with
/// the bar open.
fn in_eclipse_mode(
    near: time::OffsetDateTime,
) -> (
    MainWindow,
    crossbeam_channel::Receiver<sunlit_core::engine::EngineCommand>,
    time::OffsetDateTime,
) {
    let (window, sent) = wired_window();
    let peak = peak_near(near);
    set_the_time(&window, peak - time::Duration::minutes(20));
    open_the_bar(&window);
    press_the_labeled(&window, "Eclipse mode");
    assert!(following(&window), "the button turned the mode on");
    assert_eq!(the_time(&window), Some(peak));
    (window, sent, peak)
}

/// With the time on no eclipse, the button writes the peak of the next one;
/// with the shadow on the Earth, the peak of that one.
#[test]
fn test_the_eclipse_button_enters_the_mode_at_the_eclipse_on_screen_or_the_next() {
    use time::macros::datetime;

    let august = peak_near(datetime!(2026-08-12 12:00 UTC));
    for start in [
        datetime!(2026-06-01 12:00 UTC),
        august - time::Duration::minutes(30),
    ] {
        let (window, sent) = wired_window();
        set_the_time(&window, start);
        open_the_bar(&window);
        press_the_labeled(&window, "Eclipse mode");
        assert!(following(&window), "from {start}");
        assert_eq!(the_time(&window), Some(august), "from {start}");
        let pushed = last_pushed(&sent);
        assert!(pushed.eclipse_follow);
        assert_eq!(
            pushed.time,
            sunlit_core::scene::scene_time::SceneTime::fixed(august)
        );
    }
}

/// Page Down enters the mode at the next eclipse, and the keys and the
/// panel's Previous and Next buttons walk the eclipses with the mode kept
/// on.
#[test]
fn test_previous_and_next_walk_the_eclipses_and_keep_the_mode() {
    use slint::platform::Key;
    use time::macros::datetime;

    let february = peak_near(datetime!(2026-02-17 12:00 UTC));
    let august = peak_near(datetime!(2026-08-12 12:00 UTC));
    let next_february = peak_near(datetime!(2027-02-06 12:00 UTC));
    let (window, _sent) = wired_window();
    set_the_time(&window, datetime!(2026-01-10 12:00 UTC));
    click_the_globe(&window);
    tap(&window, Key::PageDown);
    assert!(following(&window), "Page Down with the mode off enters it");
    assert_eq!(the_time(&window), Some(february));
    tap(&window, Key::PageDown);
    assert_eq!(the_time(&window), Some(august));
    tap(&window, Key::PageDown);
    assert_eq!(the_time(&window), Some(next_february));
    tap(&window, Key::PageUp);
    assert_eq!(the_time(&window), Some(august));
    assert!(following(&window));

    open_the_bar(&window);
    press_the_labeled(&window, "Next solar eclipse");
    assert_eq!(the_time(&window), Some(next_february));
    press_the_labeled(&window, "Previous solar eclipse");
    press_the_labeled(&window, "Previous solar eclipse");
    assert_eq!(the_time(&window), Some(february));
    assert!(following(&window), "the panel's buttons keep the mode");
}

/// A click on an eclipse's mark on the date track enters the mode at that
/// eclipse, and the press is the mark's: it writes the peak, not the date
/// track's instant under the pointer.
#[test]
fn test_a_date_track_mark_enters_the_mode_at_its_eclipse() {
    use time::macros::datetime;

    let august = peak_near(datetime!(2026-08-12 12:00 UTC));
    let (window, sent) = wired_window();
    open_the_bar(&window);
    let marks: Vec<ElementHandle> = the_element(&window, "MainWindow::time-bar")
        .query_descendants()
        .match_accessible_role(AccessibleRole::Button)
        .match_predicate(|element| {
            element
                .accessible_label()
                .is_some_and(|label| label.starts_with("Total solar eclipse"))
        })
        .find_all();
    assert_eq!(marks.len(), 1, "2026 has one total solar eclipse");
    let _ = sent.try_iter().count();
    press_at(&window, point_in(&marks[0], 0.5, 0.5));
    assert!(following(&window));
    assert_eq!(the_time(&window), Some(august));
    assert!(last_pushed(&sent).eclipse_follow);
}

/// What the window resolves before and after an exit is the same camera, to
/// a hundredth of a degree.
fn assert_the_same_camera(
    before: &sunlit_core::scene::camera::CameraParams,
    after: &sunlit_core::scene::camera::CameraParams,
    what: &str,
) {
    assert!(
        east_of(after.longitude, before.longitude).abs() < 0.01
            && (after.latitude - before.latitude).abs() < 0.01,
        "{what}: the camera moved from {:.3}, {:.3} to {:.3}, {:.3}",
        before.latitude,
        before.longitude,
        after.latitude,
        after.longitude
    );
}

/// Every exit that keeps the instant on screen leaves the camera where the
/// mode had it, the Sun-fixed mode included, where the time of day is what
/// puts that longitude beneath the camera.
#[test]
fn test_each_exit_ends_the_mode_and_leaves_the_camera_where_it_was() {
    use sunlit_earth::CameraStick;
    use time::macros::datetime;

    type Exit = fn(&MainWindow);
    let exits: [(&str, Exit); 6] = [
        ("the button", |window| {
            press_the_labeled(window, "Eclipse mode");
        }),
        ("the globe drag", |window| {
            window.invoke_mouse_drag_globe_begin();
            window.invoke_mouse_drag_globe(0.0, 0.0);
        }),
        ("the orbit stick", |window| {
            window.invoke_camera_stick(CameraStick::Orbit, 0.0, 0.0, 0.0);
        }),
        ("the Sun-fixed switch", |window| {
            the_button(window, "Fixed toward the Sun").invoke_accessible_default_action();
        }),
        ("a date track pick", |window| {
            window.invoke_time_track(true, 0.95);
        }),
        ("date playback", |window| {
            press_at(window, point_in(&the_labeled(window, "DATE"), 0.5, 0.5));
            press_the_labeled(window, "Play");
        }),
    ];
    for sun_fixed in [false, true] {
        for (what, exit) in exits {
            let (window, _sent, _) = in_eclipse_mode(datetime!(2024-04-08 12:00 UTC));
            if sun_fixed {
                let mut position = window.get_camera_position();
                position.sun_fixed = true;
                window.set_camera_position(position);
            }
            let before = resolved(&window);
            let shown_before = the_time(&window);
            exit(&window);
            let what = format!("{what}, Sun-fixed: {sun_fixed}");
            assert!(!following(&window), "{what}: the mode is still on");
            if shown_before == the_time(&window) {
                assert_the_same_camera(&before, &resolved(&window), &what);
            } else {
                // A new day: the camera the settings now hold is the one
                // the mode resolved at the instant left.
                let position = window.get_camera_position();
                assert!((position.latitude - before.latitude).abs() < 0.01, "{what}");
            }
        }
    }

    for (what, exit) in [
        ("Now", (|window| window.invoke_time_now()) as Exit),
        ("the override switched off", |window| {
            let mut settings = window.get_datetime();
            settings.use_custom = false;
            window.set_datetime(settings);
            window.invoke_datetime_override_toggled();
        }),
        ("a preset", |window| window.invoke_apply_preset(0)),
        ("an orbit step", |window| {
            window.invoke_camera_orbit_step(1, 0);
        }),
    ] {
        let (window, _sent, _) = in_eclipse_mode(datetime!(2024-04-08 12:00 UTC));
        exit(&window);
        assert!(!following(&window), "{what}: the mode is still on");
    }
}

/// What moves the time within the eclipse's day, and what turns, zooms,
/// frames or rolls the picture, keeps the mode.
#[test]
fn test_what_keeps_the_day_or_only_frames_the_picture_keeps_the_mode() {
    use sunlit_earth::CameraStick;
    use time::macros::datetime;

    type Keep = fn(&MainWindow);
    let keeps: [(&str, Keep); 8] = [
        ("a day track drag", |window| {
            window.invoke_time_track(false, 0.6);
        }),
        ("exact time entry", |window| {
            window.invoke_time_exact_time(19, 30);
        }),
        ("the Hour slider", |window| {
            let mut settings = window.get_datetime();
            settings.hour = 20.5;
            window.set_datetime(settings);
            window.invoke_datetime_edited();
        }),
        ("zoom", |window| window.invoke_camera_zoom_step(1)),
        ("look", |window| {
            window.invoke_camera_stick(CameraStick::Look, 0.5, 0.0, 0.1);
        }),
        ("frame", |window| {
            window.invoke_camera_stick(CameraStick::Frame, 0.5, 0.0, 0.1);
        }),
        ("roll", |window| window.invoke_camera_roll(5.0)),
        ("a clock run", |window| press_the_labeled(window, "Play")),
    ];
    for (what, keep) in keeps {
        let (window, _sent, _) = in_eclipse_mode(datetime!(2024-04-08 12:00 UTC));
        keep(&window);
        assert!(following(&window), "{what} ended the mode");
    }
}

/// Date playback and a skip of the date end the mode; a clock run does not.
#[test]
fn test_date_playback_and_a_date_skip_end_the_mode() {
    use sunlit_core::engine::excursion::{ExcursionCommand, ExcursionKind};
    use time::macros::datetime;

    let (window, sent, _) = in_eclipse_mode(datetime!(2024-04-08 12:00 UTC));
    let _ = excursion_commands(&sent);
    press_the_labeled(&window, "Play");
    assert!(following(&window), "a clock run ended the mode");
    let (commands, _) = excursion_commands(&sent);
    assert!(
        commands.iter().any(|command| matches!(
            command,
            ExcursionCommand::Play {
                kind: ExcursionKind::Clock,
                ..
            }
        )),
        "{commands:?}"
    );

    let (window, _sent, _) = in_eclipse_mode(datetime!(2024-04-08 12:00 UTC));
    press_at(&window, point_in(&the_labeled(&window, "DATE"), 0.5, 0.5));
    assert!(
        following(&window),
        "choosing the date's kind alone moved nothing"
    );
    window.invoke_time_skip(true, false);
    assert!(!following(&window), "a skip of the date kept the mode");
}

/// The panel is shown exactly while the bar is open and the mode is on, its
/// rows are the contacts in the displayed zone, and a click on a row writes
/// its instant and keeps the mode. A partial eclipse has three rows.
#[test]
fn test_the_panel_shows_the_phases_and_a_row_click_keeps_the_mode() {
    use slint::Model as _;
    use time::macros::datetime;

    let panels = |window: &MainWindow| {
        ElementHandle::find_by_element_id(window, "MainWindow::eclipse-panel").count()
    };
    let (window, _sent) = wired_window();
    open_the_bar(&window);
    assert_eq!(panels(&window), 0, "the panel shows with the mode off");

    let (window, _sent, peak) = in_eclipse_mode(datetime!(2024-04-08 12:00 UTC));
    assert_eq!(panels(&window), 1, "the panel is not shown in the mode");
    let eclipse = sunlit_core::scene::eclipse::nearest(peak).expect("the eclipse");
    let view = window.get_time_eclipse_panel();
    let times: Vec<String> = view
        .phases
        .iter()
        .map(|phase| phase.time.to_string())
        .collect();
    let hhmm = |at: time::OffsetDateTime| format!("{:02}:{:02}", at.hour(), at.minute());
    let contacts = eclipse.contacts;
    assert_eq!(
        times,
        [
            hhmm(contacts.p1),
            hhmm(contacts.u1.expect("a total eclipse")),
            hhmm(peak),
            hhmm(contacts.u4.expect("a total eclipse")),
            hhmm(contacts.p4),
        ]
    );
    assert_eq!(view.current, 2, "the peak's row is the current one");
    press_the_labeled(&window, "Partial begins");
    assert_eq!(the_time(&window), Some(contacts.p1));
    assert!(following(&window), "a phase row ended the mode");

    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(900.0, 300.0),
        });
    let_pass(1000);
    assert!(
        the_element(&window, "MainWindow::time-bar").size().height < 40.0,
        "the bar did not fold"
    );
    assert!(following(&window));
    assert_eq!(panels(&window), 0, "the panel shows over the folded bar");

    let (window, _sent, _) = in_eclipse_mode(datetime!(2025-03-29 12:00 UTC));
    assert_eq!(window.get_time_eclipse_panel().phases.row_count(), 3);
    assert_eq!(
        window.get_time_eclipse_panel().current,
        1,
        "the peak's row is the current one"
    );
}

/// The panel's rows outlive the frames of a run: every frame keeps the phase
/// model the panel shows, so a press on a row held across frames still
/// writes its instant, and a pointer that leaves a row across frames lets
/// the bar fold.
#[test]
fn test_the_panels_rows_outlive_the_frames_of_a_run() {
    use time::macros::datetime;

    let frames = |window: &MainWindow, from: time::OffsetDateTime| {
        for minute in 1..=5 {
            sunlit_earth::time_bar::frame_shown(window, from + time::Duration::minutes(minute));
        }
    };
    let (window, _sent, peak) = in_eclipse_mode(datetime!(2024-04-08 12:00 UTC));
    let contacts = sunlit_core::scene::eclipse::nearest(peak)
        .expect("the eclipse")
        .contacts;
    running_at(&window, 60);
    let phases = window.get_time_eclipse_panel().phases;
    let row = point_in(&the_labeled(&window, "Partial begins"), 0.5, 0.5);
    hold_at(&window, row);
    frames(
        &window,
        contacts.u4.expect("a total eclipse") - time::Duration::minutes(2),
    );
    assert!(
        window.get_time_eclipse_panel().phases == phases,
        "a frame replaced the panel's phase model"
    );
    assert_eq!(
        window.get_time_eclipse_panel().current,
        3,
        "the frames moved the current row past the umbra's end"
    );
    release_at(&window, row);
    assert_eq!(the_time(&window), Some(contacts.p1));
    assert!(following(&window));

    running_at(&window, 60);
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved { position: row });
    frames(&window, contacts.p1);
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(900.0, 300.0),
        });
    frames(&window, contacts.p1 + time::Duration::minutes(5));
    let_pass(1000);
    assert!(
        the_element(&window, "MainWindow::time-bar").size().height < 40.0,
        "a row's hover outlived the pointer and held the bar open"
    );
}

/// In the mode the day track shows the eclipse's bands instead of the Sun's
/// altitude, and the altitude comes back once the mode is left.
#[test]
fn test_the_day_track_shows_the_eclipse_in_the_mode() {
    use slint::Model as _;
    use time::macros::datetime;

    let shadings = |window: &MainWindow| {
        ElementHandle::find_by_element_id(window, "TimeBar::altitude-shading").count()
    };
    let (window, _sent) = wired_window();
    open_the_bar(&window);
    assert_eq!(
        shadings(&window),
        1,
        "no altitude shading with the mode off"
    );

    let (window, _sent, _) = in_eclipse_mode(datetime!(2024-04-08 12:00 UTC));
    let bands = window.get_time_eclipse_bands();
    assert_eq!(bands.row_count(), 2, "the penumbra's band and the umbra's");
    assert!(window.get_time_bar().eclipse_peak > 0.0);
    assert_eq!(
        shadings(&window),
        0,
        "the altitude shading shows in the mode"
    );
    press_the_labeled(&window, "Eclipse mode");
    assert_eq!(window.get_time_eclipse_bands().row_count(), 0);
    assert!(
        !window.get_time_shading_key().is_empty(),
        "the altitude shading was not drawn again"
    );
    assert_eq!(shadings(&window), 1);
}

/// Load Defaults turns the mode off.
#[test]
fn test_load_defaults_leaves_eclipse_mode() {
    use time::macros::datetime;

    let (window, sent, _) = in_eclipse_mode(datetime!(2024-04-08 12:00 UTC));
    window.invoke_load_defaults();
    assert!(!following(&window));
    assert!(!last_pushed(&sent).eclipse_follow);
}

/// Where the panel's previous and next buttons are and how large, the
/// panel's height, and whether it shows its phase rows.
#[derive(Debug, PartialEq)]
struct PanelLayout {
    /// Each button's x, y, width and height.
    buttons: Vec<[f32; 4]>,
    height: f32,
    rows: bool,
}

fn the_panels_layout(window: &MainWindow) -> PanelLayout {
    let buttons = ["Previous solar eclipse", "Next solar eclipse"]
        .iter()
        .map(|label| {
            let button = the_labeled(window, label);
            let (at, size) = (button.absolute_position(), button.size());
            [at.x, at.y, size.width, size.height]
        })
        .collect();
    PanelLayout {
        buttons,
        height: the_element(window, "MainWindow::eclipse-panel")
            .size()
            .height,
        rows: ElementHandle::find_by_accessible_label(window, "Partial begins").count() > 0,
    }
}

/// Stepping from an annular eclipse to a partial one and back moves neither
/// button nor the panel's height nor its compact form, in a preview with
/// room for the phases and in one without; the buttons are as tall as the
/// mode button and share the row equally; and two clicks on Next at one
/// pointer position step twice.
#[test]
fn test_the_panels_buttons_stay_put_between_kinds_of_eclipse() {
    use time::macros::datetime;

    let annular = peak_near(datetime!(2024-10-02 12:00 UTC));
    let partial = peak_near(datetime!(2025-03-29 12:00 UTC));
    let after = peak_near(datetime!(2025-09-21 12:00 UTC));
    let mut forms = Vec::new();
    for height in [5000.0, PANEL_COMPACT_WINDOW.1] {
        let (window, _sent, peak) = in_eclipse_mode(datetime!(2024-10-02 12:00 UTC));
        assert_eq!(peak, annular);
        window
            .window()
            .set_size(slint::LogicalSize::new(PANEL_COMPACT_WINDOW.0, height));
        open_the_bar(&window);
        let before = the_panels_layout(&window);
        for button in &before.buttons {
            assert!(button[3] >= 28.0, "a button {} px tall", button[3]);
        }
        approx::assert_relative_eq!(before.buttons[0][2], before.buttons[1][2]);
        let next = point_in(&the_labeled(&window, "Next solar eclipse"), 0.5, 0.5);
        press_at(&window, next);
        assert_eq!(the_time(&window), Some(partial));
        assert_eq!(
            the_panels_layout(&window),
            before,
            "the partial eclipse moved the panel in a {height} px window"
        );
        press_the_labeled(&window, "Previous solar eclipse");
        assert_eq!(the_time(&window), Some(annular));
        assert_eq!(the_panels_layout(&window), before);
        press_at(&window, next);
        press_at(&window, next);
        assert_eq!(the_time(&window), Some(after), "two clicks on Next");
        assert!(following(&window));
        forms.push(before.rows);
    }
    assert_eq!(
        forms,
        [true, false],
        "the tall window shows the phases and the short one is compact"
    );
}

/// With the panel open, a bar control's hint stands right above the bar and
/// the panel's own hints beside the panel, level with their button.
#[test]
fn test_hints_stay_by_their_controls_with_the_eclipse_panel_open() {
    let (window, _sent, _peak) = in_eclipse_mode(time::macros::datetime!(2024-04-08 12:00 UTC));
    window
        .window()
        .set_size(slint::LogicalSize::new(1600.0, 1000.0));
    open_the_bar(&window);
    let panel = edges(&the_element(&window, "MainWindow::eclipse-panel"));
    let bar = edges(&the_element(&window, "MainWindow::time-bar"));

    let hint = edges(&hint_over(&window, &the_labeled(&window, "Eclipse mode")));
    approx::assert_relative_eq!(hint[3], bar[1] - 8.0, epsilon = 0.5);

    for label in ["Previous solar eclipse", "Next solar eclipse"] {
        let button = the_labeled(&window, label);
        let hint = edges(&hint_over(&window, &button));
        let button = edges(&button);
        assert!(hint[2] <= panel[0], "{label}: the hint covers the panel");
        assert!(
            hint[1] < button[3] && hint[3] > button[1],
            "{label}: the hint {hint:?} is not level with {button:?}"
        );
        assert!(hint[3] <= bar[1], "{label}: the hint covers the bar");
    }
}

/// A window whose preview is too short for both the camera panel and the
/// eclipse panel with its phases.
const PANEL_COMPACT_WINDOW: (f32, f32) = (1200.0, 640.0);
