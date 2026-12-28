//! The pointer, the keyboard and the menus.

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use slint::ComponentHandle;
use sunlit_earth::MainWindow;

use crate::support::find::{labelled, point_in, the_element};

/// Press and release the left button at `position`.
pub(crate) fn press_at(window: &MainWindow, position: slint::LogicalPosition) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let window = window.window();
    window.dispatch_event(WindowEvent::PointerMoved { position });
    window.dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    window.dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
}

/// Press the left button at `position` and keep it down.
pub(crate) fn hold_at(window: &MainWindow, position: slint::LogicalPosition) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let window = window.window();
    window.dispatch_event(WindowEvent::PointerMoved { position });
    window.dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
}

/// Let the left button go at `position`.
pub(crate) fn release_at(window: &MainWindow, position: slint::LogicalPosition) {
    use slint::platform::{PointerEventButton, WindowEvent};
    window
        .window()
        .dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
}

/// Let mock time pass in frame-sized steps, so every timer fires along the
/// way rather than once at the end.
pub(crate) fn let_pass(milliseconds: u64) {
    for _ in 0..milliseconds.div_ceil(16) {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(16));
    }
}

/// Move the held pointer to `position`.
pub(crate) fn drag_to(window: &MainWindow, position: slint::LogicalPosition) {
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved { position });
}

/// A click on the globe, which is what gives the preview's shortcuts the
/// keyboard.
pub(crate) fn click_the_globe(window: &MainWindow) {
    let size = window.window().size().to_logical(1.0);
    press_at(
        window,
        slint::LogicalPosition::new(size.width - 300.0, size.height / 2.0),
    );
}

pub(crate) fn key_down(window: &MainWindow, text: impl Into<slint::SharedString>) {
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: text.into() });
}

pub(crate) fn key_up(window: &MainWindow, text: impl Into<slint::SharedString>) {
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased { text: text.into() });
}

pub(crate) fn tap(window: &MainWindow, text: impl Into<slint::SharedString>) {
    let text = text.into();
    key_down(window, text.clone());
    key_up(window, text);
}

/// The modifier presses that end a hold, each after the modifiers before it:
/// `AltGr`, Alt, and Ctrl joined by Alt or joining it, as Windows takes Ctrl +
/// Alt for `AltGr`.
pub(crate) const HOLD_ENDING_PRESSES: [(&[slint::platform::Key], &[slint::platform::Key]); 4] = {
    use slint::platform::Key;
    [
        (&[], &[Key::AltGr]),
        (&[], &[Key::Alt]),
        (&[], &[Key::Control, Key::Alt]),
        (&[Key::Alt], &[Key::Control]),
    ]
};

/// Rest the pointer on `control` until its hover hint shows, and return the
/// hint.
pub(crate) fn hint_over(window: &MainWindow, control: &ElementHandle) -> ElementHandle {
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: point_in(control, 0.5, 0.5),
        });
    for _ in 0..12 {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));
    }
    the_element(window, "MainWindow::hint")
}

/// The text elements with this accessible label, which is what the menu bar
/// the testing backend draws, as Linux does, shows its menus and items as.
pub(crate) fn menu_texts(window: &MainWindow, label: &str) -> Vec<ElementHandle> {
    labelled(window, label)
        .into_iter()
        .filter(|element| element.accessible_role() == Some(AccessibleRole::Text))
        .collect()
}

/// Open `menu` on the menu bar and click its `item`, as a person would.
pub(crate) fn choose(window: &MainWindow, menu: &str, item: &str) {
    use slint::platform::PointerEventButton;

    assert!(
        menu_texts(window, item).is_empty(),
        "{item} shows before {menu} is opened"
    );
    let menus = menu_texts(window, menu);
    assert_eq!(menus.len(), 1, "the menu bar has one {menu}");
    menus[0].mock_single_click(PointerEventButton::Left);
    let items = menu_texts(window, item);
    assert_eq!(items.len(), 1, "{menu} has one {item}");
    items[0].mock_single_click(PointerEventButton::Left);
}

/// View's toggles for Controls, Frame Guides and the time bar pin, in that
/// order, as this OS titles them: checks, or plain entries on macOS.
pub(crate) fn view_toggles() -> [&'static str; 3] {
    if cfg!(target_os = "macos") {
        [
            "Toggle Controls",
            "Toggle Frame Guides",
            "Toggle Time Bar Pin",
        ]
    } else {
        ["Controls", "Frame Guides", "Pin Time Bar"]
    }
}
