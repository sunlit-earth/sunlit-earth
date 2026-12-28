//! Resetting settings to their defaults.

use std::rc::Rc;

use i_slint_backend_testing::{ElementHandle, ElementQuery};
use sunlit_core::color::Rgb8;
use sunlit_core::params::SceneParams;
use sunlit_earth::{
    AtmosphereSettings, CloudSettings, DateTimeSettings, LightingSettings, MainWindow, ui_callbacks,
};

use crate::AA_COUNTS;
use crate::support::find::{all_of, the_element, the_labeled};
use crate::support::panel::{
    FIXED_ROWS, Part, is_fixed, is_reset_button, move_off_its_value, panel_parts, part_of,
    resets_offered, slider_of, swatch_of,
};
use crate::support::window::{counter, create_window, materialize};

/// Every row of the Advanced section, the sliders' and the colors', in tree
/// order.
fn all_rows(window: &MainWindow) -> Vec<ElementHandle> {
    ElementQuery::from_root(window)
        .match_predicate(|element| part_of(element) == Some(Part::Row))
        .find_all()
}

/// Every row of the Advanced section that offers a reset once it moves.
fn resettable_rows(window: &MainWindow) -> Vec<ElementHandle> {
    all_rows(window)
        .into_iter()
        .filter(|row| !is_fixed(row))
        .collect()
}

/// Whether a row is a color's rather than a slider's.
fn is_color_row(row: &ElementHandle) -> bool {
    row.type_name()
        .into_iter()
        .chain(row.bases().into_iter().flatten())
        .any(|name| name == "SettingColor")
}

/// The color a swatch reports.
fn swatch_color(swatch: &ElementHandle) -> Rgb8 {
    swatch
        .accessible_value()
        .and_then(|value| Rgb8::parse_hex(&value))
        .expect("a swatch reports its color as hex")
}

/// Move a color row the way a screen reader does, through the swatch's
/// accessible value, to a color far from the one it holds.
fn move_color_off_its_value(swatch: &ElementHandle) {
    let before = swatch_color(swatch);
    let target = Rgb8::new(255 - before.r, 255 - before.g, before.b.wrapping_add(128));
    swatch.set_accessible_value(target.to_hex());
    assert_eq!(
        swatch_color(swatch),
        target,
        "the swatch did not take {target}"
    );
}

/// Move one row of either kind off its value.
fn move_row_off_its_value(row: &ElementHandle) {
    if is_color_row(row) {
        move_color_off_its_value(&swatch_of(row));
    } else {
        move_off_its_value(&slider_of(row));
    }
}

/// Every row of the Advanced section that offers a reset moved off its
/// default, a slider's or a color's.
fn move_every_row(window: &MainWindow) -> usize {
    let rows = resettable_rows(window);
    for row in &rows {
        move_row_off_its_value(row);
    }
    rows.len()
}

/// Press a reset and check that it went away, which it does only once what it
/// covers is back at its default.
///
/// An `if` drops its instance when the tree is next visited rather than when
/// its condition changes, so the visit comes before the check.
fn press(window: &MainWindow, button: &ElementHandle) {
    button.invoke_accessible_default_action();
    let _ = resets_offered(window);
    assert!(
        !button.is_valid(),
        "'{}' is still offered after it was pressed",
        button.accessible_label().unwrap_or_default()
    );
}

/// With the default config applied, the Advanced section offers nothing to
/// reset. A row that forgot its `default-value` reads zero and fails here,
/// unless zero is its default.
#[test]
fn test_the_defaults_offer_no_reset() {
    let window = create_window();
    window.set_advanced_open(true);
    materialize(&window);
    assert!(
        !all_rows(&window).is_empty(),
        "the Advanced section is open"
    );
    assert_eq!(resets_offered(&window), Vec::<String>::new());

    let indices = ui_callbacks::ComboIndices::of_window(&window);
    window.set_texture_index((indices.texture + 1) % 4);
    window.set_aa_index(1 - indices.aa.clamp(0, 1));
    window.set_texture_resolution_index((indices.texture_resolution + 1) % 3);
    assert_eq!(
        resets_offered(&window),
        Vec::<String>::new(),
        "the Rendering group offers no reset"
    );
}

/// A slider inside a subsection offers three resets once it moves: its row's,
/// its subsection's and its group's.
#[test]
fn test_moving_one_slider_offers_three_resets() {
    let window = create_window();
    window.set_advanced_open(true);

    let row = the_element(&window, "CelestialGroup::sun-glow-slider");
    move_off_its_value(&slider_of(&row));

    assert_eq!(
        resets_offered(&window),
        ["Reset Celestial", "Reset Glare", "Reset Sun"]
    );
}

/// Every row's reset puts back its own default and nothing else.
///
/// Every slider is moved first and every row's reset pressed after, so a row
/// bound to one field and defaulting from another leaves that field off its
/// default, and the window then disagrees with the defaults.
#[test]
fn test_every_row_reset_returns_its_default() {
    let window = create_window();
    window.set_advanced_open(true);
    let moved = move_every_row(&window);
    assert!(moved > 0, "the Advanced section has sliders");
    assert_ne!(
        ui_callbacks::read_params_from_window(&window, &AA_COUNTS),
        SceneParams::default()
    );

    for row in resettable_rows(&window) {
        let reset = row
            .query_descendants()
            .match_predicate(is_reset_button)
            .find_first()
            .expect("a moved row offers its reset");
        press(&window, &reset);
    }

    assert_eq!(
        ui_callbacks::read_params_from_window(&window, &AA_COUNTS),
        SceneParams::default()
    );
    assert_eq!(resets_offered(&window), Vec::<String>::new());
}

/// Every subsection's reset and every group's puts back what it covers.
///
/// A heading or a group that compares one struct and assigns another still
/// differs from its default after the press, so its button stays and `press`
/// fails. The sliders move again before the groups, since a group whose rows
/// all sit under headings has nothing left to reset once the headings have
/// been pressed.
#[test]
fn test_every_heading_and_group_reset_clears_what_it_covers() {
    let window = create_window();
    window.set_advanced_open(true);
    move_every_row(&window);

    for heading in all_of(&window, "SettingHeading") {
        let reset = heading
            .query_descendants()
            .match_predicate(is_reset_button)
            .find_first()
            .expect("every subsection has a moved slider in it");
        press(&window, &reset);
    }

    move_every_row(&window);
    for group in all_of(&window, "SettingGroup") {
        let has_sliders = group
            .query_descendants()
            .match_predicate(|element| part_of(element) == Some(Part::Row) && !is_fixed(element))
            .find_first()
            .is_some();
        let title = group.accessible_label().expect("a group has a title");
        let own = group
            .query_descendants()
            .match_predicate(move |element| {
                element
                    .accessible_label()
                    .is_some_and(|label| label == format!("Reset {title}"))
            })
            .find_first();
        assert_eq!(
            own.is_some(),
            has_sliders,
            "a group offers its reset exactly when a slider in it has moved"
        );
        if let Some(reset) = own {
            press(&window, &reset);
        }
    }

    assert_eq!(
        ui_callbacks::read_params_from_window(&window, &AA_COUNTS),
        SceneParams::default()
    );
    assert_eq!(resets_offered(&window), Vec::<String>::new());
}

/// Whether each row, in tree order, is one the heading or group at `target`
/// covers: a group's rows are the ones up to the next group, and a heading's
/// the ones up to the next heading or the end of its group.
fn rows_covered_by(parts: &[(Part, ElementHandle)], target: usize) -> Vec<bool> {
    let kind = parts[target].0;
    let mut inside = false;
    let mut covered = Vec::new();
    for (index, (part, _)) in parts.iter().enumerate() {
        match part {
            Part::Row => covered.push(inside),
            Part::Group => inside = index == target,
            Part::Heading if index == target => inside = true,
            Part::Heading if kind == Part::Heading => inside = false,
            Part::Heading => {}
        }
    }
    covered
}

/// The reset a heading or a group offers for itself, rather than one of its
/// rows'.
fn own_reset(part: Part, element: &ElementHandle) -> Option<ElementHandle> {
    match part {
        Part::Heading => element
            .query_descendants()
            .match_predicate(is_reset_button)
            .find_first(),
        Part::Group => {
            let wanted = format!("Reset {}", element.accessible_label()?);
            element
                .query_descendants()
                .match_predicate(move |found| {
                    found
                        .accessible_label()
                        .is_some_and(|label| label == wanted.as_str())
                })
                .find_first()
        }
        Part::Row => None,
    }
}

/// Each heading's and each group's reset, pressed alone with every slider
/// moved, takes away the reset of exactly the rows it covers, which are read
/// off the tree rather than named.
///
/// Every press starts from a freshly moved window, so a reset that also puts
/// back something it does not cover takes that row's reset away wherever in
/// the panel the row is.
#[test]
fn test_each_heading_and_group_reset_changes_exactly_what_it_covers() {
    let targets = {
        let window = create_window();
        window.set_advanced_open(true);
        panel_parts(&window)
            .iter()
            .filter(|(part, _)| *part != Part::Row)
            .count()
    };
    assert!(targets > 0, "the Advanced section has headings and groups");

    let mut pressed = 0;
    for nth in 0..targets {
        let window = create_window();
        window.set_advanced_open(true);
        move_every_row(&window);
        let parts = panel_parts(&window);
        let (target, (kind, element)) = parts
            .iter()
            .enumerate()
            .filter(|(_, (part, _))| *part != Part::Row)
            .nth(nth)
            .expect("the same panel as the first window");
        let covered = rows_covered_by(&parts, target);
        let Some(reset) = own_reset(*kind, element) else {
            assert!(
                !covered.contains(&true),
                "a {kind:?} with a moved slider in it offers no reset"
            );
            continue;
        };
        assert!(
            covered.contains(&true),
            "a {kind:?} with no slider in it offers a reset"
        );
        let label = reset.accessible_label().unwrap_or_default();
        press(&window, &reset);
        pressed += 1;

        let rows = parts.iter().filter(|(part, _)| *part == Part::Row);
        for ((_, row), covered) in rows.zip(&covered) {
            let offered = row
                .query_descendants()
                .match_predicate(is_reset_button)
                .find_first()
                .is_some();
            let name = row
                .query_descendants()
                .match_type_name("Text")
                .find_first()
                .and_then(|text| text.accessible_label())
                .unwrap_or_default();
            assert_eq!(
                offered,
                !covered,
                "after '{label}', the '{name}' row's reset is {}",
                if offered { "still offered" } else { "gone" }
            );
        }
    }
    assert!(pressed > 0, "some heading or group offered its reset");
}

/// A group's reset puts its switch back on, and the rows the switch hides come
/// back with it.
#[test]
fn test_a_group_reset_turns_its_switch_back_on() {
    let window = create_window();
    window.set_advanced_open(true);
    window.set_clouds(CloudSettings {
        enabled: false,
        ..window.get_clouds()
    });
    window.set_atmosphere(AtmosphereSettings {
        enabled: false,
        ..window.get_atmosphere()
    });
    window.set_lighting(LightingSettings {
        diffuse_shading: false,
        ..window.get_lighting()
    });
    assert_eq!(
        resets_offered(&window),
        ["Reset Atmosphere", "Reset Clouds", "Reset Lighting"]
    );

    for group in ["Clouds", "Atmosphere", "Lighting"] {
        press(&window, &the_labeled(&window, &format!("Reset {group}")));
    }

    assert!(window.get_clouds().enabled);
    assert!(window.get_atmosphere().enabled);
    assert!(window.get_lighting().diffuse_shading);
    for id in [
        "CloudsGroup::cloud-opacity-slider",
        "AtmosphereGroup::rayleigh-intensity-slider",
    ] {
        the_element(&window, id);
    }
    assert_eq!(resets_offered(&window), Vec::<String>::new());
}

/// The override is the whole of what Date / Time offers to reset: the instant
/// it holds is written afresh each time it is turned on, so the hour and the
/// day have no default to go back to.
#[test]
fn test_date_time_offers_a_reset_while_overridden() {
    let window = create_window();
    window.set_advanced_open(true);
    window.set_datetime(DateTimeSettings {
        use_custom: true,
        ..window.get_datetime()
    });
    for id in [
        "DateTimeGroup::custom-hour-slider",
        "DateTimeGroup::custom-day-slider",
    ] {
        let row = the_element(&window, id);
        move_off_its_value(&slider_of(&row));
    }

    assert_eq!(resets_offered(&window), ["Reset Date / Time"]);
    press(&window, &the_labeled(&window, "Reset Date / Time"));
    assert!(!window.get_datetime().use_custom, "the time is live again");
    assert_eq!(resets_offered(&window), Vec::<String>::new());
}

/// Every reset carries a hover text of its own, which is also its accessible
/// description, and a heading's or a group's names what it covers.
#[test]
fn test_every_reset_says_what_it_does() {
    let window = create_window();
    window.set_advanced_open(true);
    move_every_row(&window);
    let resets = ElementQuery::from_root(&window)
        .match_predicate(is_reset_button)
        .find_all();
    assert!(!resets.is_empty(), "the moved sliders offer resets");

    let rows: Vec<String> = all_rows(&window)
        .iter()
        .filter_map(|row| {
            row.query_descendants()
                .match_type_name("Text")
                .find_first()
                .and_then(|text| text.accessible_label())
                .map(|label| label.to_string())
        })
        .collect();
    for reset in resets {
        let label = reset.accessible_label().unwrap_or_default();
        let target = label.trim_start_matches("Reset ");
        let description = reset.accessible_description().unwrap_or_default();
        assert!(!description.is_empty(), "'{label}' has no hover text");
        if !rows.iter().any(|row| row == target) {
            assert!(
                description.contains(target),
                "'{label}' says '{description}', which does not name {target}"
            );
        }
    }
}

/// The camera's position offers nothing to reset, neither its rows nor its
/// group, however far it moves.
#[test]
fn test_the_camera_position_offers_no_reset() {
    let window = create_window();
    window.set_advanced_open(true);
    for id in FIXED_ROWS {
        let row = the_element(&window, id);
        assert!(is_fixed(&row), "{id} is recognized as fixed");
        move_off_its_value(&slider_of(&row));
    }

    assert_ne!(
        window.get_camera_position(),
        window.get_defaults().camera_position
    );
    assert_eq!(resets_offered(&window), Vec::<String>::new());
}

/// Every kind of reset reaches the engine the way a drag does, through
/// `sliders-changed`, exactly once per press.
#[test]
fn test_a_reset_pushes_the_scene() {
    let window = create_window();
    window.set_advanced_open(true);
    let pushes = Rc::new(std::cell::Cell::new(0));
    let counter = Rc::clone(&pushes);
    window.on_sliders_changed(move || counter.set(counter.get() + 1));

    let row = the_element(&window, "CelestialGroup::sun-glow-slider");
    let slider = slider_of(&row);
    for label in ["Reset Glare", "Reset Sun", "Reset Celestial"] {
        move_off_its_value(&slider);
        let before = pushes.get();
        press(&window, &the_labeled(&window, label));
        assert_eq!(pushes.get() - before, 1, "'{label}' pushed the scene once");
    }
}

/// Every row of every group tells the window that it moved, in both camera
/// modes: the Date / Time rows through `datetime-edited`, which writes the
/// instant, and all others through `sliders-changed`.
#[test]
fn test_every_row_reaches_the_windows_callback() {
    let window = create_window();
    window.set_advanced_open(true);
    window.set_datetime(DateTimeSettings {
        use_custom: true,
        ..window.get_datetime()
    });
    window.set_max_day_of_year(365);
    let (scene_edits, count_scene) = counter();
    window.on_sliders_changed(count_scene);
    let (time_edits, count_time) = counter();
    window.on_datetime_edited(count_time);

    for sun_fixed in [false, true] {
        let mut position = window.get_camera_position();
        position.sun_fixed = sun_fixed;
        window.set_camera_position(position);
        for group in all_of(&window, "SettingGroup") {
            let title = group.accessible_label().expect("a group has a title");
            let rows = group
                .query_descendants()
                .match_predicate(|element| part_of(element) == Some(Part::Row))
                .find_all();
            assert_eq!(rows.is_empty(), title == "Rendering", "rows in {title}");
            for row in rows {
                let before = (*scene_edits.borrow(), *time_edits.borrow());
                move_row_off_its_value(&row);
                let after = (*scene_edits.borrow(), *time_edits.borrow());
                assert_eq!(
                    (after.0 > before.0, after.1 > before.1),
                    (title != "Date / Time", title == "Date / Time"),
                    "{:?} in {title}",
                    row.id()
                );
            }
        }
    }
}
