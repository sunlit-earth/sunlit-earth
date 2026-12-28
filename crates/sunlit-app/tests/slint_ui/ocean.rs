//! The ocean colors and their picker.

use std::rc::Rc;

use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementQuery};
use slint::ComponentHandle;
use sunlit_core::color::Rgb8;
use sunlit_core::params::SceneParams;
use sunlit_earth::{MainWindow, ui_callbacks};

use crate::AA_COUNTS;
use crate::support::input::press_at;
use crate::support::panel::{Part, accessible_number, panel_parts, swatch_of};
use crate::support::window::create_window;

/// The two color rows, the day's and the night's.
fn ocean_rows(window: &MainWindow) -> [ElementHandle; 2] {
    [
        "MainWindow::day-ocean-color",
        "MainWindow::night-ocean-color",
    ]
    .map(|id| {
        let found: Vec<_> = ElementHandle::find_by_element_id(window, id).collect();
        assert_eq!(found.len(), 1, "expected one {id}");
        found.into_iter().next().expect("one row")
    })
}

/// The window's two ocean colors, as the scene reads them.
fn ocean_colors(window: &MainWindow) -> [Rgb8; 2] {
    let params = ui_callbacks::read_params_from_window(window, &AA_COUNTS);
    [params.day_ocean_color, params.night_ocean_color]
}

/// The one element of an open picker that carries this accessible label.
fn in_the_picker(window: &MainWindow, label: &'static str) -> Option<ElementHandle> {
    ElementQuery::from_root(window)
        .match_predicate(move |element| {
            element
                .accessible_label()
                .is_some_and(|found| found == label)
        })
        .find_first()
}

/// Where a point of an open picker is in the window, from where the testing
/// backend places it: inside a popup it reports a position from the popup's
/// own origin, which `SettingColor` puts 2 px under the swatch of `row`.
fn picker_in_window(row: &ElementHandle, inside: slint::LogicalPosition) -> slint::LogicalPosition {
    let swatch = swatch_of(row);
    let at = swatch.absolute_position();
    slint::LogicalPosition::new(
        at.x + inside.x,
        at.y + swatch.size().height + 2.0 + inside.y,
    )
}

/// The middle of an element of the picker `row` opened, in the window.
fn middle_of(row: &ElementHandle, element: &ElementHandle) -> slint::LogicalPosition {
    let at = element.absolute_position();
    let size = element.size();
    picker_in_window(
        row,
        slint::LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0),
    )
}

/// Open a color row's picker the way a click on its swatch does.
fn open_picker(window: &MainWindow, row: &ElementHandle) {
    swatch_of(row).invoke_accessible_default_action();
    assert!(
        in_the_picker(window, "Hue").is_some(),
        "the picker did not open"
    );
}

/// A click well away from the panel, where no picker reaches.
fn click_outside(window: &MainWindow) {
    press_at(window, slint::LogicalPosition::new(1100.0, 4800.0));
    assert!(
        in_the_picker(window, "Hue").is_none(),
        "a click outside the picker left it open"
    );
}

/// The colors reach the window from `SceneParams` and come back exactly,
/// every channel of each.
#[test]
fn test_the_ocean_colors_round_trip_through_scene_params() {
    let window = create_window();
    let params = SceneParams {
        day_ocean_color: Rgb8::new(1, 254, 128),
        night_ocean_color: Rgb8::new(255, 0, 7),
        ..SceneParams::default()
    };
    ui_callbacks::apply_params_to_window(&window, &params);
    assert_eq!(
        ocean_colors(&window),
        [params.day_ocean_color, params.night_ocean_color]
    );
    assert_eq!(
        ui_callbacks::read_params_from_window(&window, &AA_COUNTS),
        params
    );
}

/// Each color row stands first under its heading in Color Correction.
#[test]
fn test_the_ocean_rows_lead_the_day_and_night_texture_headings() {
    let window = create_window();
    window.set_advanced_open(true);
    let parts = panel_parts(&window);
    for (heading, row) in ["Day Texture", "Night Texture"]
        .into_iter()
        .zip(ocean_rows(&window))
    {
        let at = parts
            .iter()
            .position(|(part, element)| {
                *part == Part::Heading
                    && element
                        .query_descendants()
                        .match_type_name("Text")
                        .find_first()
                        .and_then(|text| text.accessible_label())
                        .is_some_and(|label| label == heading)
            })
            .unwrap_or_else(|| panic!("no '{heading}' heading"));
        let next = &parts[at + 1].1;
        assert_eq!(next.id(), row.id(), "the row after '{heading}'");
    }
}

/// Opening a picker and closing it with a click outside changes neither
/// color and pushes nothing to the engine: the picker writes the color from
/// its handlers alone.
#[test]
fn test_opening_and_closing_the_picker_changes_no_color() {
    let window = create_window();
    window.set_advanced_open(true);
    let pushes = Rc::new(std::cell::Cell::new(0));
    let counter = Rc::clone(&pushes);
    window.on_sliders_changed(move || counter.set(counter.get() + 1));
    let before = ocean_colors(&window);
    for row in ocean_rows(&window) {
        open_picker(&window, &row);
        click_outside(&window);
    }
    assert_eq!(ocean_colors(&window), before);
    assert_eq!(pushes.get(), 0, "an untouched picker pushed the scene");
}

/// The picker's hex field sets the color on Enter, with or without the hash,
/// and leaves it where the text is not a color.
#[test]
fn test_a_hex_entered_in_the_picker_sets_the_color() {
    use slint::platform::{Key, WindowEvent};
    let window = create_window();
    window.set_advanced_open(true);
    let [day, _] = ocean_rows(&window);
    open_picker(&window, &day);
    let field = ElementQuery::from_root(&window)
        .match_accessible_role(AccessibleRole::TextInput)
        .match_predicate(|element| {
            element
                .accessible_label()
                .is_some_and(|label| label == "Hex")
        })
        .find_first()
        .expect("the picker has a hex field");
    press_at(&window, middle_of(&day, &field));
    let enter = |text: &str| {
        field.set_accessible_value(text);
        window.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Return.into(),
        });
        window.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Return.into(),
        });
    };

    enter("#123456");
    assert_eq!(ocean_colors(&window)[0], Rgb8::new(0x12, 0x34, 0x56));
    enter("A0B0C0");
    assert_eq!(ocean_colors(&window)[0], Rgb8::new(0xa0, 0xb0, 0xc0));
    for invalid in ["#12345g", "#1234", "blue", ""] {
        enter(invalid);
        assert_eq!(
            ocean_colors(&window)[0],
            Rgb8::new(0xa0, 0xb0, 0xc0),
            "'{invalid}' moved the color"
        );
    }
    assert_eq!(
        ocean_colors(&window)[1],
        window_defaults_night(&window),
        "the night's color moved with the day's"
    );
}

/// The night's default as the window's resets hold it.
fn window_defaults_night(window: &MainWindow) -> Rgb8 {
    ui_callbacks::rgb8(window.get_defaults().color_correction.night.ocean)
}

/// The hue strip sets the hue through its accessible value, and a press in
/// the square sets the color of that place: saturation across, and value
/// down the square root axis.
#[test]
fn test_the_hue_strip_and_a_press_in_the_square_set_that_color() {
    let window = create_window();
    window.set_advanced_open(true);
    let [_, night] = ocean_rows(&window);
    open_picker(&window, &night);
    let hue = in_the_picker(&window, "Hue").expect("the picker has a hue strip");
    hue.set_accessible_value("120");
    approx::assert_relative_eq!(accessible_number(&hue), 120.0);

    let squares: Vec<_> =
        ElementHandle::find_by_element_id(&window, "ColorPicker::square").collect();
    assert_eq!(squares.len(), 1, "one open picker, one square");
    let at = squares[0].absolute_position();
    let size = squares[0].size();
    for (across, down) in [(0.25_f32, 0.25_f32), (0.75, 0.5), (0.5, 0.875)] {
        let position = picker_in_window(
            &night,
            slint::LogicalPosition::new(at.x + size.width * across, at.y + size.height * down),
        );
        press_at(&window, position);
        let saturation = across;
        let up = 1.0 - down;
        let expected = ui_callbacks::rgb8(slint::Color::from_hsva(120.0, saturation, up * up, 1.0));
        let drawn = ocean_colors(&window)[1];
        assert!(
            drawn
                .channels()
                .iter()
                .zip(expected.channels())
                .all(|(&d, e)| d.abs_diff(e) <= 1),
            "a press at ({across}, {down}) set {drawn}, the square's color there is {expected}"
        );
    }
}
