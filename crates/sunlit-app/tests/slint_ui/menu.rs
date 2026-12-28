//! The menu bar, the tray, start on login and the version notices.

use std::cell::RefCell;
use std::rc::Rc;

use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementQuery};
use slint::ComponentHandle;
use sunlit_earth::MainWindow;

use crate::support::find::{labelled, point_in, texts_on_screen};
use crate::support::input::{
    choose, click_the_globe, key_down, key_up, let_pass, menu_texts, tap, view_toggles,
};
use crate::support::window::{
    counter, create_window, idle_link, init, the_tray_cannot_follow_a_shown_window, wired_tray,
    wired_window,
};

/// A second launch of the version that runs shows the window and nothing
/// else; one of another version gets the notice, which names both and which
/// "Close" takes away.
#[test]
fn test_the_version_notice_is_for_another_version_and_close_dismisses_it() {
    use sunlit_earth::activation::{Launch, activate};
    let _autostart =
        sunlit_earth::autostart::stand_in_for_this_thread(sunlit_earth::autostart::Autostart::Off);

    let window = create_window();
    let link = idle_link();
    let running = env!("CARGO_PKG_VERSION");

    activate(
        &window,
        &link,
        &Launch {
            version: Some(running.to_owned()),
            ..Launch::default()
        },
    );
    assert!(window.window().is_visible());
    assert!(!window.get_version_notice_open());
    assert!(labelled(&window, "Quit Sunlit Earth").is_empty());

    let launched = "999.0.0-test";
    activate(
        &window,
        &link,
        &Launch {
            version: Some(launched.to_owned()),
            exe: Some("/elsewhere/sunlit-earth".to_owned()),
            ..Launch::default()
        },
    );
    assert!(window.get_version_notice_open());
    assert_eq!(labelled(&window, "Quit Sunlit Earth").len(), 1);
    let message: Vec<String> = ElementQuery::from_root(&window)
        .find_all()
        .into_iter()
        .filter_map(|element| element.accessible_label())
        .map(|label| label.to_string())
        .filter(|label| label.contains(launched))
        .collect();
    assert!(
        message.iter().any(|text| text.contains(running)),
        "the notice names both versions: {message:?}"
    );
    assert!(
        message.iter().all(|text| !text.contains("/elsewhere")),
        "the launched path belongs in the log, not the notice: {message:?}"
    );

    let close = labelled(&window, "Close");
    assert_eq!(close.len(), 1);
    close[0].invoke_accessible_default_action();
    assert!(!window.get_version_notice_open());
    assert!(labelled(&window, "Quit Sunlit Earth").is_empty());
}

/// A launch beside an older version says so in a window of its own, which
/// names this version, is tall enough for its wrapped text and its button,
/// and "Close" hides it.
#[test]
fn test_the_older_version_window_names_this_version_and_close_hides_it() {
    init();
    let window = sunlit_earth::activation::older_version_window().unwrap();
    window.show().unwrap();
    assert!(window.window().is_visible());

    let labelled_as = |prefix: &str| {
        ElementQuery::from_root(&window)
            .find_all()
            .into_iter()
            .find(|element| {
                element
                    .accessible_label()
                    .is_some_and(|label| label.starts_with(prefix))
            })
            .unwrap_or_else(|| panic!("an element labelled {prefix:?}"))
    };
    let heading = labelled_as("An older version is already running");
    let body = labelled_as("An older version of Sunlit Earth");
    assert!(
        body.size().height > heading.size().height,
        "the body wraps onto more than one line: {:?}",
        body.size()
    );
    let button = labelled_as("Close");
    #[expect(clippy::cast_precision_loss, reason = "a window height")]
    let window_height = window.window().size().height as f32 / window.window().scale_factor();
    assert!(
        button.absolute_position().y + button.size().height <= window_height,
        "the window holds its button"
    );

    let labels: Vec<String> = ElementQuery::from_root(&window)
        .find_all()
        .into_iter()
        .filter_map(|element| element.accessible_label())
        .map(|label| label.to_string())
        .collect();
    assert!(
        labels
            .iter()
            .any(|text| text.contains("older version") && text.contains(env!("CARGO_PKG_VERSION"))),
        "the window says an older version runs and names this one: {labels:?}"
    );

    let close: Vec<ElementHandle> =
        ElementHandle::find_by_accessible_label(&window, "Close").collect();
    assert_eq!(close.len(), 1);
    close[0].invoke_accessible_default_action();
    assert!(!window.window().is_visible());
}

/// Dragging the older version's notice taller adds empty space above its
/// button: Close keeps its size and the texts stay where they were. At its
/// natural height the gap above the button is the one between the texts.
#[test]
fn test_the_older_version_window_keeps_its_layout_when_made_taller() {
    init();
    let window = sunlit_earth::activation::older_version_window().unwrap();
    window.show().unwrap();

    let layout_at = |height: f32| {
        window
            .window()
            .set_size(slint::LogicalSize::new(440.0, height));
        window.window().request_redraw();
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));
        let element = |prefix: &str| {
            ElementQuery::from_root(&window)
                .find_all()
                .into_iter()
                .find(|element| {
                    element
                        .accessible_label()
                        .is_some_and(|label| label.starts_with(prefix))
                })
                .unwrap_or_else(|| panic!("an element labelled {prefix:?}"))
        };
        let heading = element("An older version is already running");
        let body = element("An older version of Sunlit Earth");
        let close = element("Close");
        let bottom =
            |element: &ElementHandle| element.absolute_position().y + element.size().height;
        (
            [heading.absolute_position().y, body.absolute_position().y],
            [close.size().width, close.size().height],
            [
                body.absolute_position().y - bottom(&heading),
                close.absolute_position().y - bottom(&body),
            ],
        )
    };
    #[expect(clippy::cast_precision_loss, reason = "a window height")]
    let natural = window.window().size().height as f32 / window.window().scale_factor();
    let (texts, close, [between_texts, above_close]) = layout_at(natural);
    assert!(
        approx::relative_eq!(between_texts, above_close, epsilon = 0.5),
        "at {natural} px the texts are {between_texts} apart and Close is {above_close} below the body"
    );
    let (taller_texts, taller_close, _) = layout_at(natural + 400.0);
    for (small, large) in close.iter().zip(&taller_close) {
        assert!(
            approx::relative_eq!(*small, *large, epsilon = 0.5),
            "Close is {close:?} in the {natural} px window and {taller_close:?} in the taller one"
        );
    }
    for (small, large) in texts.iter().zip(&taller_texts) {
        assert!(
            approx::relative_eq!(*small, *large, epsilon = 0.5),
            "a text at {small} in the {natural} px window is at {large} in the taller one"
        );
    }
}

/// The "Start on login" check box, found by its label.
fn start_on_login(window: &MainWindow) -> ElementHandle {
    labelled(window, "Start on login")
        .into_iter()
        .find(|element| element.accessible_checkable() == Some(true))
        .expect("the Start on login switch")
}

/// The switch shows the entry it is given: on for this copy with nothing
/// under it, on with the other path named, off with the system's switch-off
/// named, and disabled with the line to add where the session has no
/// autostart.
#[test]
fn test_the_start_on_login_switch_shows_the_entry_it_is_given() {
    use std::path::PathBuf;
    use sunlit_earth::autostart::{self, Autostart};

    let window = create_window();

    let this = autostart::this_exe().expect("this test's own path");
    autostart::ui::show(&window, &Autostart::On { exe: this });
    let switch = start_on_login(&window);
    assert_eq!(switch.accessible_checked(), Some(true));
    assert_eq!(switch.accessible_enabled(), Some(true));
    assert!(window.get_autostart_note().is_empty());

    let other = PathBuf::from("/somewhere/else/sunlit-earth");
    autostart::ui::show(&window, &Autostart::On { exe: other });
    assert_eq!(start_on_login(&window).accessible_checked(), Some(true));
    assert!(
        texts_on_screen(&window)
            .iter()
            .any(|text| text.contains("/somewhere/else/sunlit-earth")),
        "the note names the other copy"
    );

    autostart::ui::show(
        &window,
        &Autostart::TurnedOffBySystem {
            exe: PathBuf::from("/x"),
        },
    );
    assert_eq!(start_on_login(&window).accessible_checked(), Some(false));
    assert!(
        texts_on_screen(&window)
            .iter()
            .any(|text| text.starts_with("Turned off in")),
        "the note says where it was switched off"
    );

    let reason = "This session does not start apps from the autostart folder. \
                  Add `exec /usr/bin/sunlit-earth --tray-start hidden` to its config.";
    autostart::ui::show(
        &window,
        &Autostart::Unsupported {
            reason: reason.to_owned(),
        },
    );
    let switch = start_on_login(&window);
    assert_eq!(switch.accessible_checked(), Some(false));
    assert_eq!(switch.accessible_enabled(), Some(false));
    assert!(
        texts_on_screen(&window).iter().any(|text| text == reason),
        "the exec line is on screen"
    );

    autostart::ui::show(&window, &Autostart::Off);
    assert_eq!(start_on_login(&window).accessible_checked(), Some(false));
    assert!(window.get_autostart_note().is_empty());
}

/// The tray's Auto-refresh check follows the main window, and a toggle from
/// the tray reaches the window.
#[test]
fn test_the_tray_auto_refresh_check_follows_the_window() {
    let window = create_window();
    window.set_auto_refresh_enabled(false);
    let tray = wired_tray(&window);
    assert!(!tray.get_auto_refresh_enabled());

    let checkbox = labelled(&window, "Auto-refresh wallpaper")
        .into_iter()
        .find(|element| element.accessible_checkable() == Some(true))
        .expect("the auto-refresh check box");
    checkbox.invoke_accessible_default_action();
    assert!(window.get_auto_refresh_enabled());
    assert!(
        tray.get_auto_refresh_enabled(),
        "the check followed the window"
    );

    tray.set_auto_refresh_enabled(false);
    tray.invoke_auto_refresh_toggled(false);
    assert!(
        !window.get_auto_refresh_enabled(),
        "the tray's toggle reached the window"
    );
}

/// The badge after "Auto-refresh wallpaper" and its hover text say that the
/// refresh is waiting and for what, only while the auto-refresh is on.
#[test]
fn test_a_paused_auto_refresh_shows_a_badge_and_says_why() {
    use i_slint_backend_testing::ElementRoot as _;

    let window = create_window();
    let badges = |window: &MainWindow| labelled(window, "Paused").len();
    window.set_auto_refresh_enabled(true);
    assert_eq!(badges(&window), 0, "nothing holds the refresh");

    window.set_auto_refresh_pause_reason("player is in full screen".into());
    assert!(badges(&window) > 0, "a held refresh shows the badge");
    let checkbox = labelled(&window, "Auto-refresh wallpaper")
        .into_iter()
        .find(|element| element.accessible_checkable() == Some(true))
        .expect("the auto-refresh check box");
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: point_in(&checkbox, 0.5, 0.5),
        });
    for _ in 0..40 {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));
    }
    let says_why = window
        .root_element()
        .query_descendants()
        .find_all()
        .iter()
        .filter_map(ElementHandle::accessible_label)
        .any(|label| label.contains("player is in full screen"));
    assert!(says_why, "the hover text names what holds the refresh");

    window.set_auto_refresh_enabled(false);
    assert_eq!(badges(&window), 0, "a refresh that is off is not paused");

    window.set_auto_refresh_enabled(true);
    window.set_auto_refresh_pause_reason("".into());
    assert_eq!(badges(&window), 0, "the hold ended");
}

/// "Start on login" in the tray follows each read of the entry and is
/// disabled where the session has no autostart.
#[test]
fn test_the_tray_start_on_login_item_follows_the_entry() {
    use std::path::PathBuf;
    use sunlit_earth::autostart::{self, Autostart};

    let window = create_window();
    let tray = wired_tray(&window);

    autostart::ui::show(
        &window,
        &Autostart::On {
            exe: PathBuf::from("/x/sunlit-earth"),
        },
    );
    assert!(tray.get_autostart_on());
    assert!(tray.get_autostart_available());

    autostart::ui::show(&window, &Autostart::Off);
    assert!(!tray.get_autostart_on());

    autostart::ui::show(
        &window,
        &Autostart::Unsupported {
            reason: "no autostart here".to_owned(),
        },
    );
    assert!(!tray.get_autostart_available());
    assert!(!tray.get_autostart_on());
}

/// Every entry of the menu bar whose command the panel or the preview also
/// has reaches that command's callback, or its property.
#[test]
fn test_each_menu_entry_reaches_its_command() {
    type Register = fn(&MainWindow, Box<dyn Fn()>);
    let cases: [(&str, &str, Register); 6] = [
        ("File", "Set as Wallpaper", |w, f| w.on_set_wallpaper(f)),
        ("File", "Revert to Saved", |w, f| w.on_reset(f)),
        ("File", "Load Defaults", |w, f| w.on_load_defaults(f)),
        ("Help", "Check for Updates…", |w, f| {
            w.on_check_for_updates(f);
        }),
        ("Help", "About Sunlit Earth", |w, f| w.on_show_about(f)),
        ("Help", "Open Data Folder", |w, f| w.on_open_data_folder(f)),
    ];
    for (menu, item, register) in cases {
        let window = create_window();
        let (count, call) = counter();
        register(&window, Box::new(call));
        choose(&window, menu, item);
        assert_eq!(*count.borrow(), 1, "{menu} > {item} reached its callback");
    }

    let window = create_window();
    choose(&window, "Help", "Mouse and Keyboard");
    assert!(window.get_shortcut_sheet_open(), "the shortcut sheet opens");
}

/// File has Quit, which ends the app through `quit-app`. The testing backend
/// keeps it there on macOS as well, where the winit backend moves it into
/// the App menu by its role, under the title macOS gives that entry.
#[test]
fn test_file_quits() {
    let window = create_window();
    let (count, call) = counter();
    window.on_quit_app(call);
    let title = if cfg!(target_os = "macos") {
        "Quit Sunlit Earth"
    } else {
        "Quit"
    };
    choose(&window, "File", title);
    assert_eq!(*count.borrow(), 1);
}

/// Quit and About carry the roles that put them in the macOS App menu, which
/// only the winit backend on macOS acts on and no test can see.
#[test]
fn test_quit_and_about_carry_their_menu_roles() {
    const MAIN: &str = include_str!("../../../sunlit-ui/ui/main.slint");
    for (title, role) in [
        ("\"Quit\"", "role: quit;"),
        ("\"About Sunlit Earth\"", "role: about;"),
    ] {
        let at = MAIN
            .find(title)
            .unwrap_or_else(|| panic!("{title} is in main.slint"));
        let item = &MAIN[at..];
        let item = &item[..item.find("activated").expect("the item has activated")];
        assert!(
            item.lines().any(|line| line.trim() == role),
            "{title} has {role}"
        );
    }
}

/// Ctrl + Q is Quit's shortcut and reaches it with the preview holding the
/// keyboard, whose own Q rolls the globe. On macOS the winit backend reports
/// ⌘ as Ctrl, so this is ⌘Q there.
#[test]
fn test_control_q_quits_from_the_preview() {
    use slint::platform::Key;

    let (window, _sent) = wired_window();
    let (count, call) = counter();
    window.on_quit_app(call);
    click_the_globe(&window);
    key_down(&window, Key::Control);
    tap(&window, "q");
    key_up(&window, Key::Control);
    assert_eq!(*count.borrow(), 1);
}

/// The website and the issue form go through `open-url` with the addresses
/// `Links` holds, which is what the app hands to the opener.
#[test]
fn test_the_help_links_reach_open_url() {
    for item in ["Website", "Report an Issue…"] {
        let window = create_window();
        let links = window.global::<sunlit_earth::Links>();
        let expected = if item == "Website" {
            links.get_website()
        } else {
            links.get_new_issue()
        };
        let opened: Rc<RefCell<Vec<slint::SharedString>>> = Rc::new(RefCell::new(Vec::new()));
        let captured = Rc::clone(&opened);
        window.on_open_url(move |url| captured.borrow_mut().push(url));
        choose(&window, "Help", item);
        assert_eq!(*opened.borrow(), [expected], "{item}");
    }
}

/// Each View toggle flips its property and keeps following the property when
/// something else flips it. On Windows and Linux each is a check that shows
/// its mark while on; on macOS View reads no changing state, so no entry
/// shows a mark.
#[test]
fn test_the_view_toggles_flip_their_property() {
    use slint::platform::PointerEventButton;

    type Get = fn(&MainWindow) -> bool;
    type Set = fn(&MainWindow, bool);
    let [controls, guides, pin] = view_toggles();
    let cases: [(&str, Get, Set); 3] = [
        (
            controls,
            |w| !w.get_overlays_hidden(),
            |w, v| w.set_overlays_hidden(!v),
        ),
        (
            guides,
            |w| w.get_guides_shown(),
            |w, v| w.set_guides_shown(v),
        ),
        (
            pin,
            |w| w.get_time_bar_pinned(),
            |w, v| w.set_time_bar_pinned(v),
        ),
    ];
    for (title, get, set) in cases {
        let window = create_window();
        set(&window, false);
        choose(&window, "View", title);
        assert!(get(&window), "{title} turned it on");
        choose(&window, "View", title);
        assert!(!get(&window), "{title} turned it off");
        set(&window, true);
        // The event loop runs Controls' change handlers before any click can.
        slint::platform::update_timers_and_animations();
        choose(&window, "View", title);
        assert!(!get(&window), "{title} followed the property");
    }

    let (window, _sent) = wired_window();
    window.set_overlays_hidden(false);
    window.set_guides_shown(false);
    window.set_time_bar_pinned(false);
    click_the_globe(&window);
    tap(&window, "h");
    tap(&window, "f");
    choose(&window, "View", controls);
    assert!(!window.get_overlays_hidden(), "{controls} followed H");
    choose(&window, "View", guides);
    assert!(!window.get_guides_shown(), "{guides} followed F");

    window.set_guides_shown(true);
    window.set_time_bar_pinned(true);
    menu_texts(&window, "View")[0].mock_single_click(PointerEventButton::Left);
    let marks = menu_texts(&window, "✓").len();
    if cfg!(target_os = "macos") {
        assert_eq!(marks, 0, "View shows no check on macOS");
    } else {
        assert_eq!(marks, 3, "every check shows its mark");
    }
}

/// Reset Camera runs the camera panel's three resets together: north up and
/// the look and the frame at their defaults once the eases have passed, with
/// the position and the zoom where they were.
#[test]
fn test_reset_camera_puts_north_up_and_the_look_and_frame_back() {
    let (window, _sent) = wired_window();
    sunlit_earth::menu::wire(&window);
    let defaults = window.get_defaults();
    let mut orientation = window.get_camera_orientation();
    orientation.tilt = 120.0;
    orientation.yaw = defaults.camera_orientation.yaw + 20.0;
    orientation.pitch = defaults.camera_orientation.pitch + 10.0;
    window.set_camera_orientation(orientation);
    let mut framing = window.get_framing();
    framing.offset_x = defaults.framing.offset_x + 0.2;
    framing.offset_y = defaults.framing.offset_y - 0.2;
    window.set_framing(framing);
    let mut position = window.get_camera_position();
    position.longitude = 42.0;
    position.zoom = 0.3;
    window.set_camera_position(position.clone());

    choose(&window, "View", "Reset Camera");
    let_pass(1000);

    let orientation = window.get_camera_orientation();
    approx::assert_relative_eq!(orientation.tilt, 0.0);
    approx::assert_relative_eq!(orientation.yaw, defaults.camera_orientation.yaw);
    approx::assert_relative_eq!(orientation.pitch, defaults.camera_orientation.pitch);
    let framing = window.get_framing();
    approx::assert_relative_eq!(framing.offset_x, defaults.framing.offset_x);
    approx::assert_relative_eq!(framing.offset_y, defaults.framing.offset_y);
    let now = window.get_camera_position();
    approx::assert_relative_eq!(now.longitude, position.longitude);
    approx::assert_relative_eq!(now.zoom, position.zoom);
    assert!(!window.get_camera_easing());
}

/// The panel's Revert to Saved is found by its label, as Load Defaults is,
/// and runs the same command as the menu's.
#[test]
fn test_revert_to_saved_is_the_panels_reset() {
    let window = create_window();
    let (count, call) = counter();
    window.on_reset(call);
    let buttons: Vec<_> = labelled(&window, "Revert to Saved")
        .into_iter()
        .filter(|element| element.accessible_role() == Some(AccessibleRole::Button))
        .collect();
    assert_eq!(buttons.len(), 1);
    buttons[0].invoke_accessible_default_action();
    assert_eq!(*count.borrow(), 1);
}

/// The tray's first entry says what choosing it does to the main window,
/// across every way the window is shown and hidden.
#[test]
fn test_the_tray_show_hide_title_follows_the_window() {
    use sunlit_earth::window_state;
    let _autostart =
        sunlit_earth::autostart::stand_in_for_this_thread(sunlit_earth::autostart::Autostart::Off);

    if the_tray_cannot_follow_a_shown_window("test_the_tray_show_hide_title_follows_the_window") {
        return;
    }
    let window = create_window();
    let link = idle_link();
    let tray = wired_tray(&window);
    assert_eq!(
        tray.get_window_title(),
        "Show",
        "the window is not shown yet"
    );

    window_state::show(&window, &link);
    assert_eq!(tray.get_window_title(), "Hide");
    window_state::hide(&window, &link);
    assert_eq!(tray.get_window_title(), "Show");
    window_state::show(&window, &link);
    window_state::hidden(&link);
    assert_eq!(
        tray.get_window_title(),
        "Show",
        "the close button's hide reaches the tray"
    );
}

/// Close Window does what the close button does: with the tray-mode handler,
/// which this test installs without the geometry write, the window hides and
/// the tray's title turns to Show.
#[test]
fn test_close_window_hides_to_the_tray() {
    use sunlit_earth::window_state;
    let _autostart =
        sunlit_earth::autostart::stand_in_for_this_thread(sunlit_earth::autostart::Autostart::Off);

    if the_tray_cannot_follow_a_shown_window("test_close_window_hides_to_the_tray") {
        return;
    }
    let window = create_window();
    let link = idle_link();
    let tray = wired_tray(&window);
    sunlit_earth::menu::wire(&window);
    let handler_link = link.clone();
    window.window().on_close_requested(move || {
        window_state::hidden(&handler_link);
        slint::CloseRequestResponse::HideWindow
    });
    window_state::show(&window, &link);
    assert_eq!(tray.get_window_title(), "Hide");

    choose(&window, "File", "Close Window");
    assert!(!window.window().is_visible());
    assert_eq!(tray.get_window_title(), "Show");
}

/// The tray's last entry is Quit, the word the File menu and the version
/// notice use. The testing backend shows no tray menu, so this reads the
/// source the tray is compiled from.
#[test]
fn test_the_tray_says_quit() {
    const TRAY: &str = include_str!("../../../sunlit-ui/ui/tray.slint");
    const MAIN: &str = include_str!("../../../sunlit-ui/ui/main.slint");
    assert!(TRAY.contains("title: \"Quit\";"));
    for source in [TRAY, MAIN] {
        assert!(!source.contains("title: \"Exit\""));
    }
}
