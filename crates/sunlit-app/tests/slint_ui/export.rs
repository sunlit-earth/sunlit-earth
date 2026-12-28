//! The export sheet.

use std::cell::RefCell;
use std::rc::Rc;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use slint::ComponentHandle;
use sunlit_earth::MainWindow;

use crate::support::find::{labelled, point_in, the_labelled};
use crate::support::input::{
    choose, drag_to, hold_at, key_down, key_up, let_pass, press_at, release_at, tap, view_toggles,
};
use crate::support::window::{scratch_user_state, wired_window_and_link};

/// A wired window with the export sheet's controller behind it and the sheet
/// opened through File > Export Image….
fn export_sheet() -> (
    MainWindow,
    crossbeam_channel::Receiver<sunlit_core::engine::EngineCommand>,
) {
    let (window, sent, link) = wired_window_and_link();
    let screens = sunlit_earth::displays::shared_monitors();
    sunlit_earth::export::register(&window, &link, &screens);
    choose(&window, "File", "Export Image…");
    assert!(
        window.get_export_sheet_open(),
        "Export Image… opens the sheet"
    );
    (window, sent)
}

fn export_state(window: &MainWindow) -> sunlit_earth::ExportState<'_> {
    window.global::<sunlit_earth::ExportState>()
}

fn holds(sent: &crossbeam_channel::Receiver<sunlit_core::engine::EngineCommand>) -> Vec<bool> {
    sent.try_iter()
        .filter_map(|command| match command {
            sunlit_core::engine::EngineCommand::Hold(hold) => Some(hold),
            _ => None,
        })
        .collect()
}

/// Opening the sheet holds the scene, and Export waits for it to be ready.
#[test]
fn test_export_waits_for_the_scene() {
    let (window, sent) = export_sheet();
    assert_eq!(holds(&sent), [true]);
    let export = the_labelled(&window, "Export", AccessibleRole::Button);
    assert_eq!(export.accessible_enabled(), Some(false));
    sunlit_earth::export::textures_ready();
    assert_eq!(export.accessible_enabled(), Some(true));
}

/// With a live setting, the time bar names the held frame's instant while
/// the sheet is open, however often the live tick refreshes it, and follows
/// the clock again once the sheet closes.
#[test]
fn test_the_time_bar_names_the_held_instant() {
    use time::macros::datetime;

    let (window, _sent) = export_sheet();
    let mut settings = window.get_datetime();
    settings.use_custom = false;
    window.set_datetime(settings);
    sunlit_earth::time_bar::frame_shown(&window, datetime!(2026-05-10 03:00:07 UTC));
    let shown = |window: &MainWindow| {
        let view = window.get_time_bar();
        (
            view.year,
            view.month,
            view.day,
            view.time_text,
            view.seconds_text,
        )
    };
    let held = (2026, 5, 10, "03:00".into(), ":07".into());
    assert_eq!(shown(&window), held);
    sunlit_earth::time_bar::refresh(&window);
    assert_eq!(shown(&window), held, "the live tick moved the bar");

    sunlit_earth::export::close();
    assert_ne!(shown(&window), held, "the bar stayed at the held instant");
}

/// One slider, which is Compression for PNG and Quality for JPEG, and each
/// format keeps its own value across a switch.
#[test]
fn test_the_slider_follows_the_format_and_each_keeps_its_value() {
    let (window, _sent) = export_sheet();
    let state = export_state(&window);
    let choose_format = |index: i32| {
        state.set_format_index(index);
        state.invoke_format_chosen(index);
    };
    let sliders = |window: &MainWindow, label: &str| {
        labelled(window, label)
            .into_iter()
            .filter(|element| element.accessible_role() == Some(AccessibleRole::Slider))
            .count()
    };

    choose_format(0);
    assert_eq!(sliders(&window, "Quality"), 0);
    the_labelled(&window, "Compression", AccessibleRole::Slider).set_accessible_value("0");
    let png = state.get_png_level();

    choose_format(1);
    assert_eq!(sliders(&window, "Compression"), 0);
    the_labelled(&window, "Quality", AccessibleRole::Slider).set_accessible_value("42");
    approx::assert_relative_eq!(state.get_jpeg_quality(), 42.0);

    choose_format(0);
    assert_eq!(state.get_png_level(), png);
    choose_format(1);
    approx::assert_relative_eq!(state.get_jpeg_quality(), 42.0);
}

/// A size no entry has selects Custom, one an entry has selects that entry,
/// and Swap exchanges width and height.
#[test]
fn test_the_size_fields_pick_their_entry_and_swap() {
    let (window, _sent) = export_sheet();
    let state = export_state(&window);
    let sizes: Vec<String> = slint::Model::iter(&state.get_sizes())
        .map(|s| s.to_string())
        .collect();
    assert_eq!(sizes.last().map(String::as_str), Some("Custom"));
    let custom = i32::try_from(sizes.len() - 1).unwrap();

    let width = the_labelled(&window, "Width", AccessibleRole::TextInput);
    let height = the_labelled(&window, "Height", AccessibleRole::TextInput);
    width.set_accessible_value("1234");
    height.set_accessible_value("567");
    assert_eq!(state.get_size_index(), custom);

    width.set_accessible_value("1920");
    height.set_accessible_value("1080");
    let index = usize::try_from(state.get_size_index()).unwrap();
    assert!(
        sizes[index].contains("1920 × 1080"),
        "{} is selected for 1920 × 1080",
        sizes[index]
    );

    the_labelled(&window, "Swap", AccessibleRole::Button).invoke_accessible_default_action();
    assert_eq!(state.get_width_text(), "1080");
    assert_eq!(state.get_height_text(), "1920");
}

/// The path field takes edits while an export runs and its extension picks
/// the format. While the sheet is idle the status line says that a file the
/// path names will be replaced, with a warning icon, and an export's phase
/// takes the line over.
#[test]
fn test_the_path_field_stays_editable_and_warns_before_replacing() {
    let (window, _sent) = export_sheet();
    let state = export_state(&window);
    let icons = |window: &MainWindow| {
        labelled(window, "Warning")
            .into_iter()
            .filter(|element| element.accessible_role() == Some(AccessibleRole::Image))
            .count()
    };

    let existing =
        std::env::temp_dir().join(format!("sunlit-export-sheet-{}.png", std::process::id()));
    std::fs::write(&existing, b"").unwrap();
    let field = the_labelled(&window, "Save to", AccessibleRole::TextInput);
    field.set_accessible_value(existing.display().to_string());
    let notice = format!(
        "{} exists and will be replaced.",
        existing.file_name().unwrap().to_string_lossy()
    );
    let warned = (labelled(&window, &notice).len(), icons(&window));
    std::fs::remove_file(&existing).unwrap();
    assert_eq!(warned, (1, 1), "no notice and icon for a file that exists");
    assert_eq!(state.get_format_index(), 0);

    state.set_exporting(true);
    state.set_status_shown(true);
    state.set_status("Saving…".into());
    assert_eq!(
        labelled(&window, &notice).len(),
        0,
        "the notice outlasted the export's start"
    );
    assert_eq!(icons(&window), 0);
    state.set_status_shown(false);
    state.set_exporting(false);

    field.set_accessible_value(existing.with_extension("jpg").display().to_string());
    assert_eq!(
        state.get_replace_notice(),
        "",
        "a notice for a file that is not there"
    );
    assert_eq!(icons(&window), 0);
    assert_eq!(
        state.get_format_index(),
        1,
        "the extension picks the format"
    );

    state.set_exporting(true);
    assert_eq!(field.accessible_enabled(), Some(true));
    field.set_accessible_value("/elsewhere/earth.png");
    assert_eq!(state.get_path(), "/elsewhere/earth.png");
    state.set_exporting(false);
}

/// Enter in a field of the sheet exports when Export is enabled and never
/// cancels a running export.
#[test]
fn test_enter_in_a_field_exports_and_never_cancels() {
    use slint::platform::Key;
    use std::cell::Cell;
    use std::rc::Rc;

    let (window, _sent) = export_sheet();
    let state = export_state(&window);
    let exports = Rc::new(Cell::new(0));
    let cancels = Rc::new(Cell::new(0));
    let counted = Rc::clone(&exports);
    state.on_export(move || counted.set(counted.get() + 1));
    let counted = Rc::clone(&cancels);
    state.on_cancel(move || counted.set(counted.get() + 1));
    sunlit_earth::export::textures_ready();

    for label in ["Width", "Height", "Save to"] {
        let field = the_labelled(&window, label, AccessibleRole::TextInput);
        press_at(&window, point_in(&field, 0.5, 0.5));
        release_at(&window, point_in(&field, 0.5, 0.5));

        let before = exports.get();
        tap(&window, Key::Return);
        assert_eq!(exports.get(), before + 1, "Enter in {label} did not export");

        state.set_exporting(true);
        tap(&window, Key::Return);
        assert_eq!(cancels.get(), 0, "Enter in {label} cancelled the export");
        assert_eq!(exports.get(), before + 1, "Enter in {label} exported again");
        state.set_exporting(false);
    }
}

/// An IPC export closes the sheet it opened on a hidden window once it has
/// its answer, so the scene is not left held; on a shown window the sheet
/// stays open.
#[test]
fn test_an_ipc_export_on_a_hidden_window_lets_the_scene_go() {
    for shown in [false, true] {
        let (window, sent, link) = wired_window_and_link();
        let screens = sunlit_earth::displays::shared_monitors();
        sunlit_earth::export::register(&window, &link, &screens);
        if shown {
            window.show().expect("the window shows");
        }
        sunlit_earth::export::export_from_ipc(
            "earth.png",
            64,
            64,
            sunlit_core::config::ExportFormat::Png,
            3,
        );
        assert!(window.get_export_sheet_open(), "the IPC export opens it");
        sunlit_earth::export::textures_ready();
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));

        assert_eq!(
            window.get_export_sheet_open(),
            shown,
            "shown {shown}: the sheet after the refused export"
        );
        let expected: &[bool] = if shown { &[true] } else { &[true, false] };
        assert_eq!(holds(&sent), expected, "shown {shown}");
        if shown {
            window.hide().expect("the window hides");
        }
    }
}

/// Closing the sheet lets the thumbnail go, and an export still stopping
/// after a close keeps the reopened sheet from starting another, saying so.
#[test]
fn test_reopening_while_an_export_stops_says_so() {
    use slint::platform::Key;

    let (window, sent) = export_sheet();
    let state = export_state(&window);
    sunlit_earth::export::textures_ready();
    let target =
        std::env::temp_dir().join(format!("sunlit-export-stopping-{}.png", std::process::id()));
    state.set_path(target.display().to_string().into());
    let export = the_labelled(&window, "Export", AccessibleRole::Button);
    export.invoke_accessible_default_action();
    assert!(state.get_exporting(), "the export started");

    let pixel = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(2, 2);
    state.set_thumbnail(slint::Image::from_rgba8(pixel));
    tap(&window, Key::Escape);
    assert!(!window.get_export_sheet_open());
    assert_eq!(
        (
            state.get_thumbnail().size().width,
            state.get_thumbnail().size().height
        ),
        (0, 0),
        "the thumbnail outlived the sheet"
    );

    choose(&window, "File", "Export Image…");
    sunlit_earth::export::textures_ready();
    assert!(!state.get_exporting());
    the_labelled(&window, "Export", AccessibleRole::Button).invoke_accessible_default_action();
    assert!(!state.get_exporting(), "a second export started");
    assert_eq!(state.get_status(), "The previous export is still stopping.");

    while sent.try_recv().is_ok() {}
    sunlit_earth::export::shutdown();
    assert!(!target.exists());
}

/// Esc, the × button and Close each close the sheet and let the scene go; a
/// click on the backdrop does not.
#[test]
fn test_the_sheet_closes_on_esc_and_its_buttons_but_not_the_backdrop() {
    use slint::platform::Key;

    let (window, sent) = export_sheet();
    press_at(&window, slint::LogicalPosition::new(4.0, 200.0));
    assert!(
        window.get_export_sheet_open(),
        "a click on the backdrop closed it"
    );
    tap(&window, Key::Escape);
    assert!(!window.get_export_sheet_open(), "Esc left it open");
    assert_eq!(holds(&sent), [true, false]);

    choose(&window, "File", "Export Image…");
    let closers = labelled(&window, "Close").len();
    assert_eq!(closers, 2, "the × button and Close");
    for index in 0..closers {
        if !window.get_export_sheet_open() {
            choose(&window, "File", "Export Image…");
        }
        labelled(&window, "Close")[index].invoke_accessible_default_action();
        assert!(
            !window.get_export_sheet_open(),
            "Close button {index} left it open"
        );
    }
    assert_eq!(holds(&sent), [true, false, true, false]);
}

/// While the sheet is open nothing over the preview or the panel gets
/// through: a click, a drag, the wheel and a preview shortcut change nothing.
/// Closing it gives the preview the keyboard again.
#[test]
fn test_the_open_sheet_blocks_the_window_behind_it() {
    let (window, sent) = export_sheet();
    let mut orientation = window.get_camera_orientation();
    orientation.tilt = 120.0;
    window.set_camera_orientation(orientation);
    let position = window.get_camera_position();
    let _ = sent.try_iter().count();

    let globe = slint::LogicalPosition::new(900.0, 300.0);
    let panel = slint::LogicalPosition::new(100.0, 300.0);
    for at in [globe, panel] {
        let to = slint::LogicalPosition::new(at.x + 80.0, at.y + 40.0);
        press_at(&window, at);
        hold_at(&window, at);
        drag_to(&window, to);
        release_at(&window, to);
        window
            .window()
            .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
                position: at,
                delta_x: 0.0,
                delta_y: -400.0,
            });
    }
    tap(&window, "n");
    tap(&window, "+");
    let_pass(400);
    assert_eq!(window.get_camera_position(), position);
    approx::assert_relative_eq!(window.get_camera_orientation().tilt, 120.0);
    assert!(
        sent.try_iter()
            .all(|command| !matches!(command, sunlit_core::engine::EngineCommand::UpdateParams(_))),
        "the scene changed under the sheet"
    );

    sunlit_earth::export::close();
    assert!(!window.get_export_sheet_open());
    tap(&window, "n");
    let_pass(400);
    approx::assert_relative_eq!(window.get_camera_orientation().tilt, 0.0);
}

/// Every item of every menu works with the sheet open, closing it.
#[test]
fn test_every_menu_item_works_under_the_sheet() {
    let [controls, guides, pin] = view_toggles();
    let items = [
        ("File", "Set as Wallpaper"),
        ("File", "Revert to Saved"),
        ("File", "Load Defaults"),
        ("File", "Close Window"),
        ("View", "Reset Camera"),
        ("View", controls),
        ("View", guides),
        ("View", pin),
        ("Help", "Mouse and Keyboard"),
        ("Help", "Website"),
        ("Help", "Report an Issue…"),
        ("Help", "Open Data Folder"),
        ("Help", "About Sunlit Earth"),
    ];
    let full_screen = [("View", "Enter Full Screen")];
    let items = items
        .iter()
        .chain(full_screen.iter().filter(|_| !cfg!(target_os = "macos")));
    for &(menu, item) in items {
        let (window, _sent) = export_sheet();
        let config = scratch_user_state().join("config.toml");
        let _ = std::fs::remove_file(&config);
        choose(&window, menu, item);
        assert!(
            !window.get_export_sheet_open(),
            "{menu} > {item} left the sheet open"
        );
        if item == "Set as Wallpaper" {
            assert!(
                config.is_file(),
                "Set as Wallpaper saved no config to {}",
                config.display()
            );
        }
    }
}

/// No property of the menu bar reads the sheet's state, so nothing in the
/// native menu changes when the sheet opens or closes. Read from the source,
/// since the drawn menu reports no item's enabled state; callback bodies may
/// read it.
#[test]
fn test_the_menus_do_not_follow_the_sheet() {
    const MAIN: &str = include_str!("../../../sunlit-ui/ui/main.slint");
    let start = MAIN
        .find("    MenuBar {")
        .expect("main.slint has a MenuBar");
    let mut depth = 0_usize;
    let mut callback_depth: Option<usize> = None;
    for line in MAIN[start..].lines() {
        if callback_depth.is_none() && line.replace("<=>", "").contains("=>") {
            callback_depth = Some(depth);
        }
        if callback_depth.is_none() {
            assert!(
                !line.contains("export-sheet") && !line.contains("ExportState"),
                "a menu property follows the sheet: {}",
                line.trim()
            );
        }
        depth = (depth + line.matches('{').count()).saturating_sub(line.matches('}').count());
        if callback_depth.is_some_and(|outer| depth <= outer) {
            callback_depth = None;
        }
        if depth == 0 {
            break;
        }
    }
    assert_eq!(depth, 0, "the MenuBar block ends");
}

/// A menu item chosen while the sheet is open closes the sheet and lets the
/// scene go before it does its own job; Export Image… and a second Ctrl + E
/// only close it.
#[test]
fn test_a_menu_item_closes_the_sheet_first() {
    use slint::platform::Key;

    let (window, sent) = export_sheet();
    let open_when_called = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&open_when_called);
    let weak = window.as_weak();
    window.on_set_wallpaper(move || {
        let window = weak.upgrade().expect("the window");
        seen.borrow_mut().push(window.get_export_sheet_open());
    });
    choose(&window, "File", "Set as Wallpaper");
    assert_eq!(*open_when_called.borrow(), [false], "Set as Wallpaper");
    assert!(!window.get_export_sheet_open());
    assert_eq!(holds(&sent), [true, false]);

    choose(&window, "File", "Export Image…");
    let shown = window.get_guides_shown();
    let [_, guides, _] = view_toggles();
    choose(&window, "View", guides);
    assert!(!window.get_export_sheet_open(), "{guides} left it open");
    assert_ne!(window.get_guides_shown(), shown, "{guides} did nothing");
    assert_eq!(holds(&sent), [true, false]);

    choose(&window, "File", "Export Image…");
    choose(&window, "File", "Export Image…");
    assert!(
        !window.get_export_sheet_open(),
        "Export Image… left it open"
    );
    assert_eq!(holds(&sent), [true, false]);

    key_down(&window, Key::Control);
    tap(&window, "e");
    key_up(&window, Key::Control);
    assert!(window.get_export_sheet_open(), "Ctrl + E did not open it");
    key_down(&window, Key::Control);
    tap(&window, "e");
    key_up(&window, Key::Control);
    assert!(!window.get_export_sheet_open(), "Ctrl + E left it open");
    assert_eq!(holds(&sent), [true, false]);
}

/// The card itself, which holds every control of the sheet.
fn the_card(window: &MainWindow) -> ElementHandle {
    let cards: Vec<_> = ElementHandle::find_by_element_id(window, "ExportSheet::card").collect();
    assert_eq!(cards.len(), 1, "one card");
    cards.into_iter().next().expect("the card")
}

fn rectangle_of(element: &ElementHandle) -> (f32, f32, f32, f32) {
    let at = element.absolute_position();
    let size = element.size();
    (at.x, at.y, size.width, size.height)
}

/// Every control of the card but its buttons (×, Browse…, Close, Export or
/// Cancel) has a hover text: it sits in one `WithHint`, and no two of those
/// overlap, so no two hover texts open together. The buttons have none. The
/// testing backend does not name the tooltip's own area.
#[test]
fn test_every_control_of_the_card_has_a_hover_text() {
    let (window, _sent) = export_sheet();
    sunlit_earth::export::textures_ready();
    let card = the_card(&window);
    let areas: Vec<_> = card
        .query_descendants()
        .match_predicate(|element| element.type_name().as_deref() == Some("WithHint"))
        .find_all()
        .iter()
        .map(rectangle_of)
        .collect();
    let controls: Vec<_> = card
        .query_descendants()
        .match_predicate(|element| {
            matches!(
                element.accessible_role(),
                Some(
                    AccessibleRole::Button
                        | AccessibleRole::Combobox
                        | AccessibleRole::TextInput
                        | AccessibleRole::Slider
                )
            )
        })
        .find_all();
    assert!(controls.len() >= 9, "{} controls", controls.len());
    for control in controls {
        let (x, y, width, height) = rectangle_of(&control);
        let (mid_x, mid_y) = (x + width / 2.0, y + height / 2.0);
        let over = areas
            .iter()
            .filter(|(ax, ay, aw, ah)| {
                (*ax..=ax + aw).contains(&mid_x) && (*ay..=ay + ah).contains(&mid_y)
            })
            .count();
        let label = control.accessible_label().unwrap_or_default();
        let wanted = usize::from(!matches!(
            label.as_str(),
            "Close" | "Browse…" | "Export" | "Cancel"
        ));
        assert_eq!(
            over,
            wanted,
            "{:?} '{label}' has {over} hover texts",
            control.accessible_role(),
        );
    }
    for (index, a) in areas.iter().enumerate() {
        for b in &areas[index + 1..] {
            let apart = a.0 + a.2 <= b.0 + 0.5
                || b.0 + b.2 <= a.0 + 0.5
                || a.1 + a.3 <= b.1 + 0.5
                || b.1 + b.3 <= a.1 + 0.5;
            assert!(apart, "hover texts at {a:?} and {b:?} overlap");
        }
    }
}

/// The card and its controls stay where they are whatever happens in it:
/// idle, running, done, after an error with a long text, PNG and JPEG, with
/// the replace notice, and with a portrait and a wide size and thumbnail.
#[test]
fn test_nothing_in_the_card_moves() {
    let (window, _sent) = export_sheet();
    let state = export_state(&window);
    sunlit_earth::export::textures_ready();
    let places = |window: &MainWindow| {
        let card = the_card(window);
        let mut found = vec![("card".to_owned(), rectangle_of(&card))];
        for element in card
            .query_descendants()
            .match_predicate(|element| {
                matches!(
                    element.accessible_role(),
                    Some(
                        AccessibleRole::Button
                            | AccessibleRole::Combobox
                            | AccessibleRole::TextInput
                            | AccessibleRole::Slider
                    )
                )
            })
            .find_all()
        {
            let name = match element.accessible_label().unwrap_or_default().as_str() {
                "Export" | "Cancel" => "Export or Cancel".to_owned(),
                "Compression" | "Quality" => "slider".to_owned(),
                label => label.to_owned(),
            };
            found.push((name, rectangle_of(&element)));
        }
        found
    };
    let idle = places(&window);
    let check = |what: &str| {
        let now = places(&window);
        assert_eq!(
            now.len(),
            idle.len(),
            "{what}: the controls changed: {now:?}"
        );
        for ((name, at), (_, was)) in now.iter().zip(&idle) {
            let moved = [at.0 - was.0, at.1 - was.1, at.2 - was.2, at.3 - was.3]
                .iter()
                .any(|delta| delta.abs() > 0.5);
            assert!(!moved, "{what}: {name} went from {was:?} to {at:?}");
        }
    };

    state.set_exporting(true);
    state.set_status_shown(true);
    state.set_progress_shown(true);
    state.set_progress(0.5);
    state.set_status("Saving…".into());
    check("running");

    state.set_exporting(false);
    state.set_progress(1.0);
    state.set_status("Saved to sunlit-earth.png".into());
    check("done");

    state.set_status(
        "The image could not be written: "
            .repeat(12)
            .trim_end()
            .to_owned()
            .into(),
    );
    check("a long error");

    state.set_status_shown(false);
    state.set_progress_shown(false);
    state.set_replace_notice("sunlit-earth.png exists and will be replaced.".into());
    check("the replace notice");
    state.set_replace_notice("".into());

    state.set_format_index(1);
    state.invoke_format_chosen(1);
    check("JPEG");
    state.set_format_index(0);
    state.invoke_format_chosen(0);
    check("PNG");

    for (width, height) in [(1080, 1920), (3440, 1440)] {
        state.set_width_text(width.to_string().into());
        state.set_height_text(height.to_string().into());
        state.invoke_size_edited();
        let small = sunlit_earth::export::thumbnail_size((width, height));
        let pixels = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(small.0, small.1);
        state.set_thumbnail(slint::Image::from_rgba8(pixels));
        check(&format!("{width} × {height}"));
    }
}

/// At the main window's minimum width and a short height the card's Export
/// and Close buttons are inside the window.
#[test]
fn test_the_cards_buttons_fit_the_smallest_window() {
    let (window, _sent) = export_sheet();
    let (width, height) = (window.get_window_min_width(), 320.0);
    window
        .window()
        .set_size(slint::LogicalSize::new(width, height));
    window.window().request_redraw();
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));
    for label in ["Export", "Close"] {
        for element in labelled(&window, label)
            .into_iter()
            .filter(|element| element.accessible_role() == Some(AccessibleRole::Button))
        {
            let at = element.absolute_position();
            let size = element.size();
            assert!(
                at.x >= 0.0
                    && at.y >= 0.0
                    && at.x + size.width <= width + 0.5
                    && at.y + size.height <= height + 0.5,
                "{label} at {at:?} {size:?} is outside {width} × {height}"
            );
        }
    }
}
