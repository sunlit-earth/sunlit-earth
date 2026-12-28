//! The time bar's layout.

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use slint::ComponentHandle;
use sunlit_core::engine::excursion::{ExcursionCommand, ExcursionKind, ExcursionState};
use sunlit_earth::MainWindow;

use crate::support::find::{
    all_of, edges, point_in, ruler_dot, ruler_dot_elements, the_element, the_labeled,
};
use crate::support::input::{let_pass, press_at};
use crate::support::scene::{excursion_commands, open_the_bar};
use crate::support::window::{set_content_size, wired_window};

/// The folded pill names the zone only in UTC, where its time would
/// otherwise be taken for local time.
#[test]
fn test_the_folded_pill_names_utc_and_leaves_local_time_plain() {
    let (window, _sent) = wired_window();
    let texts = |window: &MainWindow| -> Vec<String> {
        the_element(window, "TimeBar::pill-row")
            .query_descendants()
            .match_inherits("Text")
            .find_all()
            .iter()
            .filter_map(ElementHandle::accessible_label)
            .map(|label| label.to_string())
            .collect()
    };
    if window.get_time_zone_utc() {
        window.invoke_time_zone_toggled();
    }
    let local = texts(&window);
    assert!(local.len() >= 2, "the pill's texts: {local:?}");
    assert!(
        local.iter().all(|text| !text.contains("UTC")),
        "local time: {local:?}"
    );
    window.invoke_time_zone_toggled();
    let utc = texts(&window);
    assert!(utc.iter().any(|text| text == "UTC"), "UTC: {utc:?}");
}

/// The transport stands centered over the tracks whatever the bar's width.
#[test]
fn test_play_stands_centered_over_the_tracks() {
    for width in [1400, 1000] {
        let (window, _sent) = wired_window();
        window
            .window()
            .set_size(slint::PhysicalSize::new(width, 5000));
        open_the_bar(&window);
        let [play_left, _, play_right, _] = edges(&the_labeled(&window, "Play"));
        approx::assert_abs_diff_eq!(
            f32::midpoint(play_left, play_right),
            play_middle(&window),
            epsilon = 1.5
        );
    }
}

/// Where play's middle belongs: over the tracks' middle while the transport
/// centered there clears eclipse mode's button and its 6 px gap, and
/// otherwise in the middle of the room left of them.
fn play_middle(window: &MainWindow) -> f32 {
    let [track_left, _, track_right, _] = edges(&the_element(window, "TimeBar::day-track"));
    let row = edges(&the_element(window, "TimeBar::skip-forward"))[2]
        - edges(&the_element(window, "TimeBar::skip-back"))[0];
    let room_right = edges(&the_labeled(window, "Eclipse mode"))[0] - 6.0;
    let centered = f32::midpoint(track_left, track_right);
    if centered + row / 2.0 <= room_right + 0.5 {
        centered
    } else {
        f32::midpoint(track_left, room_right)
    }
}

/// Windows at the default panel from the narrowest whose bar holds the
/// compact transport with the time's twelve speeds up to one past the widest
/// bar.
const BAR_WINDOWS: [u32; 7] = [986, 1000, 1050, 1100, 1150, 1200, 1400];

fn overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] - 0.5 && b[0] < a[2] - 0.5 && a[1] < b[3] - 0.5 && b[1] < a[3] - 0.5
}

/// At every bar width the transport stays inside the tracks' column, which
/// keeps it off the clock column, clear of the speed readout and the radio
/// labels and of eclipse mode's button at the column's right end, with play
/// where `play_middle` puts it, for both kinds of play.
#[test]
fn test_the_transport_stays_over_the_tracks_and_clear_of_the_readout() {
    for date in [false, true] {
        for width in BAR_WINDOWS {
            let (window, _sent) = wired_window();
            window
                .window()
                .set_size(slint::PhysicalSize::new(width, 5000));
            open_the_bar(&window);
            if date {
                press_at(&window, point_in(&the_labeled(&window, "DATE"), 0.5, 0.5));
            }
            let what = format!("{width} px window, date: {date}");
            let [track_left, _, track_right, _] =
                edges(&the_element(&window, "TimeBar::day-track"));
            let play = the_labeled(&window, "Play");
            let mut transport: Vec<ElementHandle> = [
                "TimeBar::skip-back",
                "TimeBar::backward",
                "TimeBar::forward",
                "TimeBar::skip-forward",
            ]
            .iter()
            .map(|id| the_element(&window, id))
            .collect();
            transport.push(play.clone());
            let others = [
                the_element(&window, "TimeBar::speed-readout"),
                the_labeled(&window, "TIME"),
                the_labeled(&window, "DATE"),
            ];
            let mode = edges(&the_labeled(&window, "Eclipse mode"));
            approx::assert_abs_diff_eq!(mode[2], track_right, epsilon = 0.5);
            for part in &transport {
                let part = edges(part);
                assert!(
                    part[0] >= track_left - 0.5 && part[2] <= track_right + 0.5,
                    "{what}: the transport runs out of the tracks' column"
                );
                assert!(
                    part[2] <= mode[0] - 6.0 + 0.5,
                    "{what}: the transport runs into eclipse mode's button"
                );
                for other in &others {
                    assert!(
                        !overlap(part, edges(other)),
                        "{what}: the transport runs over {:?}",
                        other.accessible_label()
                    );
                }
            }
            let [play_left, _, play_right, _] = edges(&play);
            approx::assert_abs_diff_eq!(
                f32::midpoint(play_left, play_right),
                play_middle(&window),
                epsilon = 1.5
            );
        }
    }
}

/// The open bar's parts by id or label, those the preview does not cut away
/// entirely, with their left and right edges measured from the bar's left.
fn bar_parts(window: &MainWindow) -> Vec<(String, f32, f32)> {
    let bar_left = edges(&the_element(window, "MainWindow::time-bar"))[0];
    let mut parts = Vec::new();
    for id in [
        "TimeBar::skip-back",
        "TimeBar::backward",
        "TimeBar::forward",
        "TimeBar::skip-forward",
        "TimeBar::speed-readout",
        "TimeBar::day-track",
        "TimeBar::year-track",
    ] {
        if let Some(part) = ElementHandle::find_by_element_id(window, id).next() {
            let [left, _, right, _] = edges(&part);
            parts.push((id.to_owned(), left - bar_left, right - bar_left));
        }
    }
    for label in ["Play", "TIME", "DATE", "Now", "Time", "Date"] {
        if let Some(part) = ElementHandle::find_by_accessible_label(window, label)
            .find(|element| element.accessible_role() == Some(AccessibleRole::Button))
        {
            let [left, _, right, _] = edges(&part);
            parts.push((label.to_owned(), left - bar_left, right - bar_left));
        }
    }
    parts
}

/// A window at the default panel whose bar holds the compact transport with
/// the time's twelve speeds, and narrower ones down to the app's minimum.
const NARROWEST_BAR_WINDOW: u32 = 986;

const NARROWER_WINDOWS: [u32; 6] = [520, 600, 700, 800, 900, 985];

/// The open bar is never narrower than the bar that holds the compact
/// transport, whichever kind of play it shows: in a narrower preview it keeps
/// that width and that layout, centered on the preview, and the preview cuts
/// its edges.
#[test]
fn test_a_narrow_preview_cuts_the_bar_rather_than_squeezing_it() {
    for date in [false, true] {
        let (window, _sent) = wired_window();
        window.set_time_bar_pinned(true);
        window.invoke_time_kind(date);
        window
            .window()
            .set_size(slint::PhysicalSize::new(NARROWEST_BAR_WINDOW, 5000));
        let bar_width = the_element(&window, "MainWindow::time-bar").size().width;
        let layout = bar_parts(&window);
        assert_eq!(layout.len(), 13, "the whole bar shows at the narrowest");
        for width in NARROWER_WINDOWS {
            window
                .window()
                .set_size(slint::PhysicalSize::new(width, 5000));
            let what = format!("{width} px window, date: {date}");
            let [bar_left, _, bar_right, _] = edges(&the_element(&window, "MainWindow::time-bar"));
            let [preview_left, _, preview_right, _] =
                edges(&the_element(&window, "MainWindow::image-container"));
            approx::assert_abs_diff_eq!(bar_right - bar_left, bar_width, epsilon = 0.5);
            approx::assert_abs_diff_eq!(
                f32::midpoint(bar_left, bar_right),
                f32::midpoint(preview_left, preview_right),
                epsilon = 0.5
            );
            let shown = bar_parts(&window);
            assert!(
                shown.iter().any(|(name, _, _)| name == "Play"),
                "{what}: play is cut away"
            );
            for (name, left, right) in shown {
                let (_, at_left, at_right) = layout
                    .iter()
                    .find(|(id, _, _)| *id == name)
                    .expect("a part of the bar");
                assert!(
                    (left - at_left).abs() < 0.5 && (right - at_right).abs() < 0.5,
                    "{what}: {name} stands at {left}..{right} in the bar, not {at_left}..{at_right}"
                );
            }
        }
    }
}

/// Where the preview cuts the bar, open or folded, a strip at each of its
/// edges over the bar fades the controls out; where the bar fits there is none.
#[test]
fn test_the_cut_edges_of_the_bar_fade_out() {
    let (window, _sent) = wired_window();
    let check = |what: &str| -> bool {
        let [bar_left, bar_top, bar_right, bar_bottom] =
            edges(&the_element(&window, "MainWindow::time-bar"));
        let [preview_left, _, preview_right, _] =
            edges(&the_element(&window, "MainWindow::image-container"));
        let cut = bar_right - bar_left > preview_right - preview_left + 0.5;
        let fades: Vec<_> = ["MainWindow::bar-fade-left", "MainWindow::bar-fade-right"]
            .iter()
            .flat_map(|id| ElementHandle::find_by_element_id(&window, id))
            .collect();
        if !cut {
            assert!(fades.is_empty(), "{what}: a bar that fits does not fade");
            return false;
        }
        assert_eq!(fades.len(), 2, "{what}: a cut bar fades at both edges");
        let [left, right] = [edges(&fades[0]), edges(&fades[1])];
        approx::assert_abs_diff_eq!(left[0], preview_left, epsilon = 0.5);
        approx::assert_abs_diff_eq!(right[2], preview_right, epsilon = 0.5);
        for fade in [left, right] {
            approx::assert_abs_diff_eq!(fade[1], bar_top, epsilon = 0.5);
            approx::assert_abs_diff_eq!(fade[3], bar_bottom, epsilon = 0.5);
            assert!(fade[2] - fade[0] < 0.25 * (preview_right - preview_left));
        }
        true
    };
    window
        .window()
        .set_size(slint::PhysicalSize::new(520, 5000));
    check("the folded pill at 520 px");
    window.set_time_bar_pinned(true);
    for width in [520, 700, 900] {
        window
            .window()
            .set_size(slint::PhysicalSize::new(width, 5000));
        assert!(check(&format!("{width} px")), "{width} px: the bar is cut");
    }
    for width in [NARROWEST_BAR_WINDOW, 1000, 1400] {
        window
            .window()
            .set_size(slint::PhysicalSize::new(width, 5000));
        assert!(!check(&format!("{width} px")), "{width} px: the bar fits");
    }
}

/// The part of the bar the preview cuts away takes no clicks: a press on the
/// sidebar where the day track runs under it leaves the time setting alone,
/// and a press on the track's visible part does not.
#[test]
fn test_the_cut_part_of_the_bar_takes_no_clicks() {
    let (window, sent) = wired_window();
    window.set_time_bar_pinned(true);
    window
        .window()
        .set_size(slint::PhysicalSize::new(520, 5000));
    let track = edges(&the_element(&window, "TimeBar::day-track"));
    let preview_left = edges(&the_element(&window, "MainWindow::image-container"))[0];
    assert!(
        track[0] < preview_left - 10.0,
        "the track runs under the sidebar"
    );
    let y = f32::midpoint(track[1], track[3]);
    let _ = excursion_commands(&sent);

    press_at(&window, slint::LogicalPosition::new(preview_left - 5.0, y));
    assert!(
        excursion_commands(&sent).1.is_none(),
        "a press beside the preview reached the track"
    );
    press_at(&window, slint::LogicalPosition::new(preview_left + 5.0, y));
    assert!(
        excursion_commands(&sent).1.is_some(),
        "a press on the track's visible part sets the time"
    );
}

/// Where the picker `label` opens from a click on the part of its button the
/// preview shows, as its left, top, right and bottom edges in the window, or
/// `None` where the preview cuts the whole button away. The testing backend
/// reports a popup's elements from the popup's own origin, so the origin comes
/// from the window, moved inside the window the way Slint moves a popup that
/// would leave it, and a click on the picker's Cancel button there, which
/// closes it, proves the picker stood there.
fn picker_edges(window: &MainWindow, label: &str) -> Option<[f32; 4]> {
    let [preview_left, _, preview_right, _] =
        edges(&the_element(window, "MainWindow::image-container"));
    // A preview narrower than the bar can cut the button out of sight.
    let button = ElementHandle::find_by_accessible_label(window, label)
        .find(|element| element.accessible_role() == Some(AccessibleRole::Button))?;
    let [left, top, right, bottom] = edges(&button);
    let (left, right) = (left.max(preview_left + 1.0), right.min(preview_right - 1.0));
    if left >= right {
        return None;
    }
    press_at(
        window,
        slint::LogicalPosition::new(f32::midpoint(left, right), f32::midpoint(top, bottom)),
    );
    let dialogs = all_of(window, "Dialog");
    assert_eq!(dialogs.len(), 1, "the {label} button opens its picker");
    let size = dialogs[0].size();
    let (x, y) = if label == "Date" {
        (window.get_date_picker_x(), window.get_date_picker_y())
    } else {
        (window.get_time_picker_x(), window.get_time_picker_y())
    };
    let room = window.window().size().to_logical(1.0);
    let (x, y) = (
        x.clamp(0.0, room.width - size.width),
        y.clamp(0.0, room.height - size.height),
    );
    let cancel = point_in(&the_labeled(window, "Cancel"), 0.5, 0.5);
    press_at(
        window,
        slint::LogicalPosition::new(x + cancel.x, y + cancel.y),
    );
    assert!(
        all_of(window, "Dialog").is_empty(),
        "the {label} picker was not at {x}, {y}"
    );
    Some([x, y, x + size.width, y + size.height])
}

/// The date and time pickers open inside the preview wherever they fit, above
/// the bar. Where one is wider than the preview it stands against the
/// window's right edge, so it covers no more of the side bar than its excess
/// width.
#[test]
fn test_the_pickers_open_inside_the_preview() {
    let (window, _sent) = wired_window();
    window.set_time_bar_pinned(true);
    let (mut opened, mut wider) = (0, 0);
    for width in [520, 600, 700, 800, 900, 1000] {
        set_content_size(&window, width, 700);
        let preview = edges(&the_element(&window, "MainWindow::image-container"));
        let bar_top = edges(&the_element(&window, "MainWindow::time-bar"))[1];
        for label in ["Date", "Time"] {
            let what = format!("{width} px window, {label} picker");
            let Some([left, top, right, bottom]) = picker_edges(&window, label) else {
                continue;
            };
            opened += 1;
            assert!(
                top >= preview[1] && bottom <= bar_top,
                "{what}: {top}..{bottom} is not between the preview's top and the bar"
            );
            assert!(
                right <= preview[2] + 0.5,
                "{what}: its right edge {right} is past the window's {}",
                preview[2]
            );
            if right - left <= preview[2] - preview[0] {
                assert!(
                    left >= preview[0] - 0.5,
                    "{what}: {left}..{right} reaches over the side bar left of {}",
                    preview[0]
                );
            } else {
                wider += 1;
                approx::assert_abs_diff_eq!(right, preview[2], epsilon = 0.5);
            }
        }
    }
    assert!(opened >= 8, "only {opened} pickers opened");
    assert!(wider > 0, "no window was narrower than a picker");
}

/// In the app's default window the rulers are packed closer than at full
/// size, and a press on each dot still runs at that dot's speed.
#[test]
fn test_each_dot_of_a_compact_ruler_runs_at_its_own_rate() {
    let (window, sent) = wired_window();
    window
        .window()
        .set_size(slint::PhysicalSize::new(1000, 5000));
    open_the_bar(&window);
    let ladder = ExcursionKind::Clock.ladder();
    for (id, side) in [("TimeBar::forward", 1), ("TimeBar::backward", -1)] {
        let ruler = the_element(&window, id);
        let dots = ruler_dot_elements(&ruler);
        assert_eq!(dots.len(), ladder.len());
        let pitch = point_in(&dots[1], 0.5, 0.5).x - point_in(&dots[0], 0.5, 0.5).x;
        assert!(pitch < 10.5, "{id}: the dots stand {pitch} px apart");
        for slot in 0..dots.len() {
            let _ = excursion_commands(&sent);
            press_at(&window, ruler_dot(&ruler, slot));
            let index = if side < 0 {
                ladder.len() - 1 - slot
            } else {
                slot
            };
            let rate = side * i32::try_from(ladder[index]).expect("a rate");
            assert_eq!(
                excursion_commands(&sent).0,
                [ExcursionCommand::Play {
                    rate,
                    kind: ExcursionKind::Clock
                }],
                "{id}, dot {slot}"
            );
        }
    }
}

/// Every speed of `kind`'s ladder in both directions, running.
fn running_speeds(kind: ExcursionKind) -> Vec<ExcursionState> {
    kind.ladder()
        .iter()
        .map(|&rate| i32::try_from(rate).expect("a rate"))
        .flat_map(|rate| [rate, -rate])
        .map(|rate| ExcursionState {
            running: true,
            rate,
            kind,
        })
        .collect()
}

/// Whether the speed readout shows the speed and what it means in words
/// rather than its arrow alone.
fn the_readout_speaks(window: &MainWindow) -> bool {
    let view = window.get_time_bar();
    let labels: Vec<String> = the_element(window, "TimeBar::speed-readout")
        .query_descendants()
        .find_all()
        .iter()
        .filter_map(|element| element.accessible_label().map(|label| label.to_string()))
        .collect();
    let speaks = |text: &str| labels.iter().any(|label| label == text);
    speaks(view.speed_text.as_str()) && speaks(view.speed_note.as_str())
}

/// At the bar's full width the readout gives every speed of both kinds in
/// words, clear of the transport.
#[test]
fn test_a_full_bar_names_every_speed_in_words() {
    let (window, _sent) = wired_window();
    window
        .window()
        .set_size(slint::PhysicalSize::new(1400, 5000));
    open_the_bar(&window);
    let bar = edges(&the_element(&window, "MainWindow::time-bar"));
    approx::assert_abs_diff_eq!(bar[2] - bar[0], 800.0, epsilon = 0.5);
    for kind in [ExcursionKind::Clock, ExcursionKind::Date] {
        for state in running_speeds(kind) {
            sunlit_earth::time_bar::excursion_changed(&window, Some(state));
            let what = format!("{} ({kind:?})", window.get_time_bar().speed_text);
            assert!(the_readout_speaks(&window), "{what}: the readout is folded");
            let readout = edges(&the_element(&window, "TimeBar::speed-readout"));
            for id in [
                "TimeBar::skip-back",
                "TimeBar::backward",
                "TimeBar::forward",
                "TimeBar::skip-forward",
            ] {
                assert!(
                    !overlap(readout, edges(&the_element(&window, id))),
                    "{what}: the readout runs into {id}"
                );
            }
        }
    }
}

/// Whether the readout folds at each forward speed of `kind` in a window
/// `width` px wide.
fn folds_by_speed(window: &MainWindow, kind: ExcursionKind, width: u32) -> Vec<bool> {
    window
        .window()
        .set_size(slint::PhysicalSize::new(width, 5000));
    running_speeds(kind)
        .into_iter()
        .filter(|state| state.rate > 0)
        .map(|state| {
            sunlit_earth::time_bar::excursion_changed(window, Some(state));
            !the_readout_speaks(window)
        })
        .collect()
}

/// Whether the readout folds depends on the bar's width and the kind of
/// play, never on the speed: from the narrowest window that holds the compact
/// row to the widest bar, and a pixel either side of the fold.
fn the_readout_folds_alike_at_every_speed(kind: ExcursionKind) {
    let (window, _sent) = wired_window();
    open_the_bar(&window);
    let alike = |width: u32| {
        let folds = folds_by_speed(&window, kind, width);
        assert!(
            folds.iter().all(|&folded| folded == folds[0]),
            "{width} px window, {kind:?}: the readout folds at some speeds only: {folds:?}"
        );
        folds[0]
    };
    let mut widths: Vec<u32> = (BAR_WINDOWS[0]..1400).step_by(32).collect();
    widths.push(1400);
    let folded: Vec<bool> = widths.iter().map(|&width| alike(width)).collect();
    assert!(
        folded[0] && !folded[folded.len() - 1],
        "{kind:?}: the readout folds in the narrowest window and speaks at the widest bar"
    );
    let flip = folded
        .iter()
        .position(|&f| !f)
        .expect("a width that speaks");
    let (mut narrow, mut wide) = (widths[flip - 1], widths[flip]);
    while wide - narrow > 1 {
        let middle = narrow.midpoint(wide);
        if alike(middle) {
            narrow = middle;
        } else {
            wide = middle;
        }
    }
    assert!(
        alike(narrow) && !alike(wide),
        "{kind:?}: the fold sits between {narrow} and {wide} px"
    );
}

#[test]
fn test_the_readout_folds_alike_at_every_speed_of_the_clock() {
    the_readout_folds_alike_at_every_speed(ExcursionKind::Clock);
}

#[test]
fn test_the_readout_folds_alike_at_every_speed_of_the_date() {
    the_readout_folds_alike_at_every_speed(ExcursionKind::Date);
}

/// Pick another day in the open date picker, or another hour in the open
/// time picker, and check that the picker shows it.
fn pick_another(window: &MainWindow, label: &str) {
    if label == "Date" {
        let day = ["15", "16"]
            .into_iter()
            .map(|day| the_labeled(window, day))
            .find(|day| day.accessible_checked() != Some(true))
            .expect("a day not picked");
        day.invoke_accessible_default_action();
        assert_eq!(day.accessible_checked(), Some(true), "the day is picked");
        return;
    }
    let field = || {
        ElementHandle::find_by_accessible_label(window, "hour")
            .next()
            .expect("an hour field")
            .accessible_value()
            .expect("an hour")
    };
    let hour = field();
    let other = (hour.parse::<u32>().expect("a number") + 5) % 24;
    the_labeled(window, &format!("{other} Hours or minutes of 24"))
        .invoke_accessible_default_action();
    assert_eq!(field(), other.to_string(), "the hour is picked");
}

/// A click outside the date or the time picker closes it as Cancel does: a
/// day or an hour picked in it is dropped, the time setting stays as it was,
/// nothing reaches the engine, and the bar folds again once the pointer has
/// left it. The same pick taken with OK changes the setting, which shows the
/// pick is one the setting would follow.
#[test]
fn test_a_click_outside_a_picker_closes_it_as_cancel_does() {
    let away = slint::LogicalPosition::new(900.0, 300.0);
    for (label, ok) in [
        ("Date", true),
        ("Date", false),
        ("Time", true),
        ("Time", false),
    ] {
        let (window, sent) = wired_window();
        let setting = window.get_datetime();
        let _ = excursion_commands(&sent);
        open_the_bar(&window);
        press_at(&window, point_in(&the_labeled(&window, label), 0.5, 0.5));
        assert_eq!(
            all_of(&window, "Dialog").len(),
            1,
            "{label}: the picker opens"
        );
        pick_another(&window, label);
        if ok {
            the_labeled(&window, "OK").invoke_accessible_default_action();
            assert_ne!(
                window.get_datetime(),
                setting,
                "{label}: OK left the setting as it was"
            );
            continue;
        }

        press_at(&window, away);
        let_pass(100);
        assert!(
            all_of(&window, "Dialog").is_empty(),
            "{label}: a click outside closes the picker"
        );
        assert_eq!(
            window.get_datetime(),
            setting,
            "{label}: the setting changed"
        );
        let (commands, pushed) = excursion_commands(&sent);
        assert!(
            commands.is_empty() && pushed.is_none(),
            "{label}: the close reached the engine: {commands:?}"
        );

        window
            .window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved { position: away });
        let_pass(1000);
        assert!(
            the_element(&window, "MainWindow::time-bar").size().height < 40.0,
            "{label}: the bar stays open after its picker closed"
        );
    }
}
