//! The hover hints, the shortcut sheet and the key caps.

use i_slint_backend_testing::ElementHandle;
use slint::ComponentHandle;
use sunlit_core::engine::excursion::{ExcursionKind, ExcursionState};

use crate::support::find::{edges, point_in, the_element, the_labeled};
use crate::support::input::{hint_over, let_pass, press_at};
use crate::support::scene::open_the_bar;
use crate::support::window::{create_window, init, set_content_size, wired_window};

/// The one element `id` under `parent`.
fn the_descendant(parent: &ElementHandle, id: &str) -> ElementHandle {
    let found = parent.query_descendants().match_id(id).find_all();
    assert_eq!(found.len(), 1, "expected exactly one '{id}'");
    found.into_iter().next().expect("one element")
}

/// Every key cap under `parent`, row by row and left to right, each wide
/// enough for its label and clear of the next one in its row.
fn caps_holding_their_labels(parent: &ElementHandle, what: &str) -> Vec<ElementHandle> {
    let mut caps = parent
        .query_descendants()
        .match_inherits("KeyCap")
        .find_all();
    caps.sort_by(|a, b| {
        let (a, b) = (a.absolute_position(), b.absolute_position());
        a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x))
    });
    for cap in &caps {
        let label = the_descendant(cap, "KeyCap::label");
        let [cap_left, _, cap_right, _] = edges(cap);
        let [label_left, _, label_right, _] = edges(&label);
        assert!(
            label_left >= cap_left + 4.0 && label_right <= cap_right - 4.0,
            "{what}: a cap {} px wide holds a label {} px wide",
            cap_right - cap_left,
            label_right - label_left
        );
    }
    for pair in caps.windows(2) {
        let [_, top, right, _] = edges(&pair[0]);
        let [next_left, next_top, _, _] = edges(&pair[1]);
        assert!(
            (top - next_top).abs() > 0.5 || right <= next_left,
            "{what}: two caps overlap"
        );
    }
    caps
}

/// The overlay controls whose hints carry keys, most of them a mouse gesture
/// too.
const HINTED_CONTROLS: [&str; 9] = [
    "CameraPanel::orbit",
    "CameraPanel::zoom-in",
    "CameraPanel::zoom-slider",
    "CameraPanel::zoom-out",
    "CameraPanel::look",
    "CameraPanel::frame",
    "CameraPanel::guides-button",
    "CameraPanel::help-button",
    "CameraPanel::hide-button",
];

/// Every hint's gesture and keys stay inside its border in both platforms'
/// key names: the keys keep their width on one line at the right, and the
/// gesture text takes the room left beside them.
#[test]
fn test_a_hints_gesture_and_keys_stay_inside_it() {
    for macos in [false, true] {
        let (window, _sent) = wired_window();
        window
            .global::<sunlit_earth::OverlayHints>()
            .set_is_macos(macos);
        for id in HINTED_CONTROLS {
            let what = format!("{id} (macOS: {macos})");
            let hint = hint_over(&window, &the_element(&window, id));
            let [left, top, right, bottom] = edges(&hint);
            let row = the_descendant(&hint, "OverlayHint::gesture-row");
            let [row_left, row_top, row_right, row_bottom] = edges(&row);
            assert!(
                row_left >= left + 10.0 - 0.5
                    && row_right <= right - 10.0 + 0.5
                    && row_top >= top
                    && row_bottom <= bottom - 8.0 + 0.5,
                "{what}: the gesture row runs out of the hint"
            );
            let gesture = the_descendant(&hint, "OverlayHint::gesture");
            let [_, text_top, text_right, text_bottom] = edges(&gesture);
            assert!(
                text_top >= row_top - 0.5 && text_bottom <= row_bottom + 0.5,
                "{what}: the gesture text spills out of its row"
            );
            let caps = caps_holding_their_labels(&hint, &what);
            assert!(!caps.is_empty(), "{what}: the hint names its keys");
            let [caps_left, caps_top, _, _] = edges(&caps[0]);
            assert!(
                text_right <= caps_left || text_bottom <= caps_top + 0.5,
                "{what}: the gesture text runs under the keys"
            );
            assert!(
                edges(&caps[caps.len() - 1])[2] <= row_right + 0.5,
                "{what}: the keys run out of the row"
            );
        }
    }
}

/// The keys each hinted control's action has, in the hint's own spelling,
/// with `SHIFT` and `MOD` standing for the platform's names; "or" between
/// keys is left out.
const HINT_KEYS: [(&str, &[&str]); 22] = [
    ("orbit", &["←↑↓→", "WASD"]),
    ("look", &["SHIFT", "←↑↓→", "WASD"]),
    ("frame", &["MOD", "←↑↓→", "WASD"]),
    ("roll", &["Q", "E"]),
    ("north", &["N"]),
    ("zoom", &["+", "−"]),
    ("zoom-in", &["+"]),
    ("zoom-out", &["−"]),
    ("guides", &["F"]),
    ("hide", &["H"]),
    ("show", &["H"]),
    ("skip-back", &[","]),
    ("skip-forward", &["."]),
    ("play", &["Space"]),
    ("ruler", &["J", "K", "L", "R"]),
    ("rate", &["J", "K", "L", "R"]),
    ("drive-time", &["T"]),
    ("drive-date", &["G"]),
    ("now", &["0"]),
    ("eclipse-mode", &["PgUp", "PgDn"]),
    ("eclipse-previous", &["PgUp"]),
    ("eclipse-next", &["PgDn"]),
];

/// The hinted controls no key does the same as: the resets, exact entry, the
/// zone, the state pill while live (not clickable) or in Preview (whose click
/// ends the excursion, which no key does alone), the pin and the tracks.
const HINTS_WITHOUT_KEYS: [&str; 12] = [
    "look-reset",
    "frame-reset",
    "pick-date",
    "pick-time",
    "zone",
    "live",
    "preview",
    "pin",
    "day-track",
    "day-track-sun-fixed",
    "day-track-eclipse",
    "year-track",
];

/// Every hint id a `.slint` expression picks, read from the source between
/// `marker` and the `""` that ends the choice.
fn hint_ids_in(source: &str, marker: &str) -> Vec<String> {
    let start = source
        .find(marker)
        .expect("the hint choice is in the source");
    let rest = &source[start + marker.len()..];
    let choice = &rest[..rest.find("\"\";").expect("the choice ends in \"\"")];
    choice
        .split('"')
        .skip(1)
        .step_by(2)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Every hint a control can show carries the keys that do what the control
/// does, in both platforms' names, and every id the overlays can pick is
/// classified here, so a new control states its keys or that it has none.
#[test]
fn test_every_hint_names_the_keys_of_its_control() {
    use slint::Model as _;

    let mut used = Vec::new();
    for (source, marker) in [
        (
            include_str!("../../../sunlit-ui/ui/overlays/camera-panel.slint"),
            "out property <string> hovered-hint:",
        ),
        (
            include_str!("../../../sunlit-ui/ui/overlays/time-bar.slint"),
            "out property <string> hovered-hint:",
        ),
        (
            include_str!("../../../sunlit-ui/ui/overlays/eclipse-panel.slint"),
            "out property <string> hovered-hint:",
        ),
        (
            include_str!("../../../sunlit-ui/ui/main.slint"),
            "property <string> hint-id:",
        ),
    ] {
        used.extend(hint_ids_in(source, marker));
    }
    let classified: Vec<&str> = HINT_KEYS
        .iter()
        .map(|(id, _)| *id)
        .chain(HINTS_WITHOUT_KEYS)
        .chain(["help", "full-screen", "exit-full-screen"])
        .collect();
    for id in &used {
        assert!(
            classified.contains(&id.as_str()),
            "the hint {id} is in neither HINT_KEYS nor HINTS_WITHOUT_KEYS"
        );
    }
    for id in &classified {
        assert!(
            used.iter().any(|used| used == id),
            "no control picks the hint {id}"
        );
    }

    for macos in [false, true] {
        let (window, _sent) = wired_window();
        let hints = window.global::<sunlit_earth::OverlayHints>();
        hints.set_is_macos(macos);
        let (shift, modifier) = if macos {
            ("⇧", "⌘")
        } else {
            ("Shift", "Ctrl")
        };
        let keys_of = |id: &str| {
            let content = hints.invoke_content(id.into());
            assert!(!content.title.is_empty(), "the hint {id} has no title");
            content
                .keys
                .iter()
                .map(|key: slint::SharedString| key.to_string())
                .filter(|key| key != "or")
                .collect::<Vec<_>>()
        };
        for (id, keys) in HINT_KEYS {
            let wanted: Vec<&str> = keys
                .iter()
                .map(|key| match *key {
                    "SHIFT" => shift,
                    "MOD" => modifier,
                    key => key,
                })
                .collect();
            assert_eq!(keys_of(id), wanted, "the hint {id} (macOS: {macos})");
        }
        for id in HINTS_WITHOUT_KEYS {
            assert!(
                keys_of(id).is_empty(),
                "the hint {id} (macOS: {macos}) names keys; move it to HINT_KEYS"
            );
        }
        let help = if macos {
            vec!["⌘", "?"]
        } else {
            vec!["F1", "Ctrl", "?"]
        };
        assert_eq!(keys_of("help"), help, "the help hint (macOS: {macos})");
        let full_screen = if macos {
            vec!["⌃", "⌘", "F"]
        } else {
            vec!["F11"]
        };
        assert_eq!(keys_of("full-screen"), full_screen, "macOS: {macos}");
        let mut exit = vec!["Esc"];
        exit.extend(&full_screen);
        assert_eq!(keys_of("exit-full-screen"), exit, "macOS: {macos}");
        for id in ["skip-back", "skip-forward"] {
            let body = hints.invoke_content(id.into()).body;
            assert!(
                body.contains(&format!("With {shift}, ")),
                "the hint {id} (macOS: {macos}) does not name {shift} for the bigger step"
            );
        }
    }
}

/// A gesture too long for the room beside the keys wraps, and the hint grows
/// to hold every line of it.
#[test]
fn test_a_wrapping_gesture_keeps_its_hint_around_it() {
    for macos in [false, true] {
        let (window, _sent) = wired_window();
        window
            .global::<sunlit_earth::OverlayHints>()
            .set_is_macos(macos);
        for id in ["CameraPanel::orbit", "CameraPanel::frame"] {
            let hint = hint_over(&window, &the_element(&window, id));
            let line = the_descendant(&hint, "OverlayHint::title").size().height;
            let gesture = the_descendant(&hint, "OverlayHint::gesture");
            assert!(
                gesture.size().height > 1.5 * line,
                "{id} (macOS: {macos}): the gesture is {} px high, one line {line} px",
                gesture.size().height
            );
            assert!(
                edges(&gesture)[3] <= edges(&hint)[3] - 8.0 + 0.5,
                "{id} (macOS: {macos}): the gesture runs over the hint's border"
            );
        }
    }
}

// A wrapping `Text` in the sheet's description font, whose minimum width is
// the width of the longest word of what it holds.
slint::slint! {
    #[edition = "1.19"]
    export component WordProbe inherits Window {
        in property <string> body;
        out property <length> longest-word: probe.min-width;
        probe := Text {
            text: root.body;
            font-size: 12px;
            wrap: word-wrap;
        }
    }
}

/// Window sizes from the app's narrowest at the default height up to a wide
/// one, with the default 1000 by 600 among them.
const SHEET_WINDOWS: [(u32, u32); 6] = [
    (520, 600),
    (700, 600),
    (800, 700),
    (900, 600),
    (1000, 600),
    (1400, 900),
];

/// The shortcut sheet fits its window, two equal columns side by side where
/// there is room and one under the other where not, and every description
/// stays on the card without a word broken inside, every key cap holding its
/// label. In the default window and at 800 by 700 the whole card shows
/// without scrolling.
#[test]
fn test_the_shortcut_sheet_keeps_its_text_on_the_card() {
    init();
    let probe = WordProbe::new().expect("a probe");
    for macos in [false, true] {
        for (width, height) in SHEET_WINDOWS {
            let what = format!("{width} by {height} (macOS: {macos})");
            let window = create_window();
            let menu_bar = set_content_size(&window, width, height);
            window
                .global::<sunlit_earth::OverlayHints>()
                .set_is_macos(macos);
            window.set_shortcut_sheet_open(true);
            let card = the_element(&window, "ShortcutSheet::card");
            let [left, top, right, bottom] = edges(&card);
            #[expect(clippy::cast_precision_loss, reason = "a window size")]
            let (window_width, window_height) = (width as f32, height as f32);
            assert!(
                left >= -0.5
                    && right <= window_width + 0.5
                    && top >= menu_bar - 0.5
                    && bottom <= menu_bar + window_height + 0.5,
                "{what}: the card runs out of the window"
            );

            let mouse = edges(&the_element(&window, "ShortcutSheet::mouse-column"));
            let keys = edges(&the_element(&window, "ShortcutSheet::keys-column"));
            approx::assert_abs_diff_eq!(mouse[2] - mouse[0], keys[2] - keys[0], epsilon = 0.5);
            assert!(
                keys[0] >= mouse[2] + 26.0 - 0.5 || keys[1] >= mouse[3] - 0.5,
                "{what}: the columns overlap"
            );
            if width >= 1000 {
                assert!(
                    keys[0] > mouse[2],
                    "{what}: the columns stand one under the other"
                );
            }

            let content = edges(&the_element(&window, "ShortcutSheet::card-layout"));
            if (width, height) == (1000, 600) || (width, height) == (800, 700) {
                assert!(
                    content[3] <= bottom + 0.5,
                    "{what}: the card scrolls, {} over {}",
                    content[3],
                    bottom
                );
            }

            // The testing backend leaves out what is scrolled out of sight,
            // and the text's widths do not depend on the height.
            window
                .window()
                .set_size(slint::PhysicalSize::new(width, 5000));
            let card = the_element(&window, "ShortcutSheet::card");
            let [left, _, right, _] = edges(&card);
            let content = edges(&the_element(&window, "ShortcutSheet::card-layout"));
            let texts = card
                .query_descendants()
                .match_inherits("SheetText")
                .find_all();
            assert_eq!(
                texts.len(),
                23,
                "{what}: the sheet lists every gesture and key"
            );
            for text in &texts {
                let label = text.accessible_label().expect("a description");
                let [text_left, _, text_right, text_bottom] = edges(text);
                assert!(
                    text_left >= left + 22.0 - 0.5
                        && text_right <= right - 22.0 + 0.5
                        && text_bottom <= content[3],
                    "{what}: {label:?} runs off the card"
                );
                probe.set_body(label.clone());
                assert!(
                    text_right - text_left >= probe.get_longest_word() - 0.5,
                    "{what}: {label:?} has {} px for a word {} px wide",
                    text_right - text_left,
                    probe.get_longest_word()
                );
            }
            caps_holding_their_labels(&card, &what);
        }
    }
}

/// The left and right edges of each row's elements in `column`, top to
/// bottom, the rows told apart by their vertical middles.
fn row_spans(column: &ElementHandle, component: &str) -> Vec<(f32, f32)> {
    let mut rows: Vec<(f32, f32, f32)> = Vec::new();
    for element in column
        .query_descendants()
        .match_inherits(component)
        .find_all()
    {
        let [left, top, right, bottom] = edges(&element);
        let middle = f32::midpoint(top, bottom);
        match rows.iter_mut().find(|row| (row.0 - middle).abs() < 1.0) {
            Some(row) => {
                row.1 = row.1.min(left);
                row.2 = row.2.max(right);
            }
            None => rows.push((middle, left, right)),
        }
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter()
        .map(|(_, left, right)| (left, right))
        .collect()
}

/// The sheet's descriptions start a small gap after the widest mouse glyph
/// and the widest row of keys, the keys stand flush right against that gap
/// and the descriptions flush left after it; the glyphs and the caps are
/// at least 22 px tall, and the sheet names no platform.
#[test]
fn test_the_shortcut_sheet_aligns_its_keys_against_their_descriptions() {
    for macos in [false, true] {
        for width in [1000, 520] {
            let what = format!("{width} px (macOS: {macos})");
            let window = create_window();
            window
                .window()
                .set_size(slint::PhysicalSize::new(width, 5000));
            window
                .global::<sunlit_earth::OverlayHints>()
                .set_is_macos(macos);
            window.set_shortcut_sheet_open(true);

            for platform in ["Windows and Linux", "macOS"] {
                assert_eq!(
                    ElementHandle::find_by_accessible_label(&window, platform).count(),
                    0,
                    "{what}: the sheet names {platform:?}"
                );
            }

            let mouse = the_element(&window, "ShortcutSheet::mouse-column");
            let glyphs = row_spans(&mouse, "MouseGlyph");
            let gestures = row_spans(&mouse, "SheetText");
            assert_eq!(glyphs.len(), gestures.len(), "{what}: a glyph per gesture");
            let widest_glyph = glyphs.iter().map(|g| g.1).fold(f32::MIN, f32::max);
            for (text_left, _) in &gestures {
                let gap = text_left - widest_glyph;
                assert!(
                    (4.0..=12.0).contains(&gap),
                    "{what}: a gesture's text stands {gap} px after the widest glyph"
                );
            }

            let keyboard = the_element(&window, "ShortcutSheet::keys-column");
            let keys = row_spans(&keyboard, "KeyCap");
            let texts = row_spans(&keyboard, "SheetText");
            assert_eq!(keys.len(), texts.len(), "{what}: keys for each description");
            let right = keys[0].1;
            let text_left = texts[0].0;
            for ((_, keys_right), (left, _)) in keys.iter().zip(&texts) {
                approx::assert_abs_diff_eq!(*keys_right, right, epsilon = 0.5);
                approx::assert_abs_diff_eq!(*left, text_left, epsilon = 0.5);
            }
            let gap = text_left - right;
            assert!(
                (4.0..=12.0).contains(&gap),
                "{what}: the descriptions stand {gap} px after the keys"
            );

            let card = the_element(&window, "ShortcutSheet::card");
            for (component, smallest) in [("MouseGlyph", 22.0), ("KeyCap", 22.0)] {
                for element in card
                    .query_descendants()
                    .match_inherits(component)
                    .find_all()
                {
                    assert!(
                        element.size().height >= smallest - 0.5,
                        "{what}: a {component} {} px tall",
                        element.size().height
                    );
                }
            }
        }
    }
}

/// The speed's hint names the speed, which a narrow bar shows as an arrow
/// alone, and follows it while the pointer rests on the readout.
#[test]
fn test_the_speed_hint_names_the_speed() {
    for width in [1000, 1400] {
        let (window, _sent) = wired_window();
        window
            .window()
            .set_size(slint::PhysicalSize::new(width, 5000));
        sunlit_earth::time_bar::refresh(&window);
        open_the_bar(&window);
        let rest = point_in(&the_labeled(&window, "Speed"), 0.5, 0.5);
        hint_over(&window, &the_labeled(&window, "Speed"));
        let names_the_speed = |what: &str| {
            let hints: Vec<_> =
                ElementHandle::find_by_element_id(&window, "MainWindow::hint").collect();
            assert_eq!(
                hints.len(),
                1,
                "{width} px window, {what}: the hint went away"
            );
            let title = the_descendant(&hints[0], "OverlayHint::title")
                .accessible_label()
                .expect("a title");
            let view = window.get_time_bar();
            assert!(
                title.contains(view.speed_text.as_str())
                    && title.contains(view.speed_note.as_str()),
                "{width} px window, {what}: the hint says {title}"
            );
        };
        names_the_speed("at the start");
        for state in [
            ExcursionState {
                running: true,
                rate: 3600,
                kind: ExcursionKind::Clock,
            },
            ExcursionState {
                running: true,
                rate: -5,
                kind: ExcursionKind::Clock,
            },
            ExcursionState {
                running: true,
                rate: 90,
                kind: ExcursionKind::Date,
            },
        ] {
            sunlit_earth::time_bar::excursion_changed(&window, Some(state));
            window
                .window()
                .dispatch_event(slint::platform::WindowEvent::PointerMoved { position: rest });
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));
            names_the_speed(&format!("{state:?}"));
        }
    }
}

// A key cap in a row narrower than its label asks for, beside text that would
// take every pixel the cap gives up, and the label alone in the cap's font.
slint::slint! {
    #[edition = "1.19"]
    import { KeyCap } from "../sunlit-ui/ui/overlays/common.slint";
    export component SqueezedCap inherits Window {
        out property <length> cap-width: cap.width;
        out property <length> label-width: label.preferred-width;
        HorizontalLayout {
            width: 24px;
            cap := KeyCap {
                text: "Space";
            }
            Text {
                text: "Play / pause";
                wrap: word-wrap;
                horizontal-stretch: 1;
            }
        }
        label := Text {
            text: "Space";
            font-size: 11px;
            visible: false;
        }
    }
}

/// A key cap squeezed by its row keeps the width its label needs.
#[test]
fn test_a_squeezed_key_cap_keeps_its_label_inside() {
    init();
    let window = SqueezedCap::new().expect("a window");
    window.show().expect("shown");
    assert!(
        window.get_cap_width() >= window.get_label_width() + 10.0 - 0.5,
        "a cap {} px wide holds a label {} px wide",
        window.get_cap_width(),
        window.get_label_width()
    );
}

/// In the list of every speed, each side's speeds stand flush right and
/// their meanings flush left, and each side's heading is centered over it,
/// for both kinds of play and at two window widths.
#[test]
fn test_the_speed_list_aligns_speeds_right_and_meanings_left() {
    for date in [false, true] {
        for width in [1000, 1400] {
            let what = format!("{width} px (date: {date})");
            let (window, _sent) = wired_window();
            window.invoke_time_kind(date);
            window
                .window()
                .set_size(slint::PhysicalSize::new(width, 5000));
            window.set_time_bar_pinned(true);
            let_pass(500);
            let readout = the_element(&window, "TimeBar::speed-readout");
            press_at(&window, point_in(&readout, 0.5, 0.5));
            let_pass(100);

            let rows: Vec<_> =
                ElementHandle::find_by_element_id(&window, "TimeBar::choice-row").collect();
            let labels: Vec<_> =
                ElementHandle::find_by_element_id(&window, "TimeBar::rate-label").collect();
            let notes: Vec<_> =
                ElementHandle::find_by_element_id(&window, "TimeBar::rate-note").collect();
            let headings: Vec<_> =
                ElementHandle::find_by_element_id(&window, "TimeBar::rates-heading").collect();
            assert!(rows.len() >= 4, "{what}: the list is open");
            assert_eq!(
                (labels.len(), notes.len()),
                (rows.len(), rows.len()),
                "{what}"
            );
            assert_eq!(headings.len(), 2, "{what}: a heading per side");

            for (side, heading) in headings.iter().enumerate() {
                let column: Vec<usize> = (side..rows.len()).step_by(2).collect();
                let label_rights: Vec<f32> = column.iter().map(|&i| edges(&labels[i])[2]).collect();
                let label_lefts: Vec<f32> = column.iter().map(|&i| edges(&labels[i])[0]).collect();
                for right in &label_rights {
                    approx::assert_abs_diff_eq!(*right, label_rights[0], epsilon = 0.5);
                }
                assert!(
                    label_lefts
                        .iter()
                        .any(|left| (left - label_lefts[0]).abs() > 2.0),
                    "{what}: the speeds of side {side} all start at one place: {label_lefts:?}"
                );
                for &i in &column {
                    let note = edges(&notes[i]);
                    approx::assert_abs_diff_eq!(
                        note[0],
                        edges(&notes[column[0]])[0],
                        epsilon = 0.5
                    );
                    assert!(
                        note[0] > label_rights[0],
                        "{what}: a meaning starts before its speed ends"
                    );
                }
                let row = edges(&rows[column[0]]);
                let heading = edges(heading);
                approx::assert_abs_diff_eq!(
                    f32::midpoint(heading[0], heading[2]),
                    f32::midpoint(row[0], row[2]),
                    epsilon = 0.5
                );
            }
        }
    }
}
