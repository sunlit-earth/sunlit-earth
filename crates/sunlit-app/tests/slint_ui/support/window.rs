//! Windows wired the ways the cases need them, and their sizes.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use slint::ComponentHandle;
use sunlit_core::config::AppConfig;
use sunlit_earth::{CameraPositionSettings, DateTimeSettings, MainWindow, ui_callbacks};

use crate::support::find::{edges, the_element};
use crate::support::input::key_up;
use crate::{AA_COUNTS, test_support};

/// Initialize the Slint testing backend for the current thread.
///
/// The Slint platform context is thread-local, so each test thread needs
/// its own initialization. With `threading: false`, no global event-loop
/// proxy is set, making per-thread init safe.
///
/// A thread-local flag prevents double-initialization on the same thread
/// (which would panic inside `set_platform`).
pub(crate) fn init() {
    thread_local! {
        static INITIALIZED: RefCell<bool> = const { RefCell::new(false) };
    }
    INITIALIZED.with(|flag| {
        if !*flag.borrow() {
            i_slint_backend_testing::init_no_event_loop();
            *flag.borrow_mut() = true;
        }
    });
}

/// Create a fresh `MainWindow` instance backed by the testing backend, holding
/// the default config the way startup leaves it before the window is shown.
///
/// `main.slint` states no defaults, so a bare window is all zeros with the
/// Clouds and Atmosphere rows hidden, which is a window the app never shows.
///
/// The window is resized to a large height so that all controls in the
/// `ScrollView` are within the visible viewport. Without this, the testing
/// backend does not materialize elements below the fold.
pub(crate) fn create_window() -> MainWindow {
    init();
    let window = MainWindow::new().unwrap();
    window
        .window()
        .set_size(slint::PhysicalSize::new(1200, 5000));
    ui_callbacks::register_color_text(&window);
    let config = AppConfig::default();
    ui_callbacks::apply_config_to_window(&window, &config);
    ui_callbacks::set_combobox_indices(
        &window.as_weak(),
        ui_callbacks::ComboIndices::of(&config, &AA_COUNTS, config.texture_resolution, &[]),
    );
    window
}

pub(crate) fn set_longitude(window: &MainWindow, longitude: f32) {
    window.set_camera_position(CameraPositionSettings {
        longitude,
        ..window.get_camera_position()
    });
}

pub(crate) fn fabricated_monitors() -> Vec<sunlit_core::display::Monitor> {
    use sunlit_core::display::Monitor;
    vec![
        Monitor {
            id: "DP-1".to_owned(),
            label: "DP-1".to_owned(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            primary: false,
        },
        Monitor {
            id: "DP-2".to_owned(),
            label: "DP-2".to_owned(),
            x: 1920,
            y: 0,
            width: 2560,
            height: 1440,
            primary: true,
        },
    ]
}

pub(crate) fn saved_with(
    window: &MainWindow,
    stored: &sunlit_core::config::AppConfig,
) -> sunlit_core::config::AppConfig {
    sunlit_earth::ui_callbacks::read_config_from_window_onto(window, &[1, 2, 4, 8], stored, false)
}

/// A layout counts an `if`-gated subtree towards its minimum width only once
/// that repeater has been walked. A running app's layout pass does it; a test
/// has to ask for the elements, or `panel-min-width` reads back the minimum of
/// a panel that is missing half its rows and the assertion passes for the
/// wrong reason.
pub(crate) fn materialize(window: &MainWindow) {
    for id in [
        "MainWindow::longitude-slider",
        "MainWindow::display-mode-combo",
        "MainWindow::about-button",
    ] {
        let _ = ElementHandle::find_by_element_id(window, id).count();
    }
}

/// A window with the app's own callbacks behind it and the override on at a
/// pinned instant, so that every conversion "now" makes is the same one the
/// test makes. The receiver holds what the window pushed to the engine.
pub(crate) fn wired_window() -> (
    MainWindow,
    crossbeam_channel::Receiver<sunlit_core::engine::EngineCommand>,
) {
    let (window, sent, _link) = wired_window_and_link();
    (window, sent)
}

/// The folder this test's config, data and pictures resolve under, made on the
/// first call on this thread and kept until the test ends.
///
/// For the fixtures that wire the app's real callbacks, some of which read and
/// write the config: the test thread has not claimed user state, so without it
/// they would panic rather than reach the developer's files.
pub(crate) fn scratch_user_state() -> PathBuf {
    thread_local! {
        static SCRATCH: RefCell<Option<(sunlit_core::user_state::ScratchGuard, test_support::ScratchDir)>> =
            const { RefCell::new(None) };
    }
    SCRATCH.with(|slot| {
        slot.borrow_mut()
            .get_or_insert_with(|| {
                let dir = test_support::ScratchDir::new("slint_ui_user_state");
                (
                    sunlit_core::user_state::scratch_for_this_thread(dir.path()),
                    dir,
                )
            })
            .1
            .path()
            .to_path_buf()
    })
}

/// [`wired_window`] and the link its callbacks send through.
pub(crate) fn wired_window_and_link() -> (
    MainWindow,
    crossbeam_channel::Receiver<sunlit_core::engine::EngineCommand>,
    sunlit_earth::engine_client::EngineLink,
) {
    scratch_user_state();
    let window = create_window();
    window.set_advanced_open(true);
    window.set_time_zone_utc(true);
    window.set_datetime(DateTimeSettings {
        use_custom: true,
        instant: "2026-04-30T09:15:00Z".into(),
        hour: 9.25,
        day_of_year: 120.0,
        year: 2026,
    });
    let (sender, sent) = crossbeam_channel::unbounded();
    let link =
        sunlit_earth::engine_client::EngineLink::new(sender, vec!["None".to_owned()], vec![1]);
    let screens = sunlit_earth::displays::shared_monitors();
    ui_callbacks::register_mouse_callbacks(&window, &link);
    ui_callbacks::register_change_callbacks(&window, &link);
    ui_callbacks::register_action_callbacks(&window, &link, &screens);
    sunlit_earth::time_bar::register(&window, &link);
    release_every_modifier(&window);
    (window, sent, link)
}

/// Let go of every modifier key. Slint keeps their state for the thread, so
/// one a case leaves down would be down in the next case's window.
pub(crate) fn release_every_modifier(window: &MainWindow) {
    use slint::platform::Key;

    for key in [
        Key::Shift,
        Key::ShiftR,
        Key::Control,
        Key::ControlR,
        Key::Alt,
        Key::AltGr,
        Key::Meta,
        Key::MetaR,
    ] {
        key_up(window, key);
    }
}

/// The height of the menu bar the testing backend draws at the top of the
/// window, as Linux does; Windows and macOS take it from outside the content.
pub(crate) fn menu_bar_height(window: &MainWindow) -> f32 {
    edges(&the_element(window, "MainWindow::sidebar"))[1]
}

/// Size the window so that what is under its drawn menu bar is `width` by
/// `height`, the size a window of that size has where the menu is native.
///
/// :returns: the menu bar's height
pub(crate) fn set_content_size(window: &MainWindow, width: u32, height: u32) -> f32 {
    window
        .window()
        .set_size(slint::PhysicalSize::new(width, height));
    let menu_bar = menu_bar_height(window);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a menu bar's height in whole pixels"
    )]
    let extra = menu_bar.ceil() as u32;
    window
        .window()
        .set_size(slint::PhysicalSize::new(width, height + extra));
    menu_bar
}

/// A link to an engine nobody runs, for callbacks that only send to it.
pub(crate) fn idle_link() -> sunlit_earth::engine_client::EngineLink {
    let (sender, _) = crossbeam_channel::unbounded();
    sunlit_earth::engine_client::EngineLink::new(sender, vec!["None".to_owned()], vec![1])
}

/// A tray icon wired to `window` the way the app wires it, with the main
/// window's auto-refresh change following into the tray as `app.rs` does.
pub(crate) fn wired_tray(window: &MainWindow) -> sunlit_earth::TrayIcon {
    let tray = sunlit_earth::TrayIcon::new().expect("the testing backend creates a tray icon");
    sunlit_earth::tray::wire(
        &tray,
        window,
        &idle_link(),
        &sunlit_earth::about::AboutController::default(),
    );
    let window_weak = window.as_weak();
    let tray_weak = tray.as_weak();
    window.on_auto_refresh_changed(move || {
        if let (Some(win), Some(tray)) = (window_weak.upgrade(), tray_weak.upgrade()) {
            sunlit_earth::tray::follow_auto_refresh(&tray, win.get_auto_refresh_enabled());
        }
    });
    tray
}

/// Whether a case that shows the window beside a tray icon has to skip.
///
/// Once such a case shows the window, Slint creates the tray icon's platform
/// item, and on macOS that panics anywhere but on the main thread, where no
/// test runs.
pub(crate) fn the_tray_cannot_follow_a_shown_window(case: &str) -> bool {
    let skip = cfg!(target_os = "macos");
    if skip {
        println!("skipping {case}: on macOS the status item is made on the main thread only");
    }
    skip
}

/// A callback that counts its calls, and the count.
pub(crate) fn counter() -> (Rc<RefCell<u32>>, impl Fn() + 'static) {
    let count = Rc::new(RefCell::new(0));
    let counted = Rc::clone(&count);
    (count, move || *counted.borrow_mut() += 1)
}
