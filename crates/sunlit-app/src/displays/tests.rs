use super::*;

fn monitor(id: &str, x: i32, y: i32, width: u32, height: u32, primary: bool) -> Monitor {
    Monitor {
        id: id.to_owned(),
        label: id.to_owned(),
        x,
        y,
        width,
        height,
        primary,
    }
}

fn side_by_side() -> Vec<Monitor> {
    vec![
        monitor("DP-1", 0, 0, 1920, 1080, true),
        monitor("DP-2", 1920, 0, 1920, 1080, false),
    ]
}

#[test]
fn a_screen_reads_as_its_name_its_size_and_whether_it_is_the_primary() {
    let monitors = side_by_side();
    assert_eq!(screen_label(&monitors[0]), "DP-1  1920x1080  primary");
    assert_eq!(screen_label(&monitors[1]), "DP-2  1920x1080");
}

#[test]
fn the_screen_combo_offers_the_automatic_row_before_any_screen() {
    let options = screen_options(&side_by_side());
    assert_eq!(options[0], AUTOMATIC_SCREEN);
    assert_eq!(options.len(), 3);
    assert_eq!(screen_ids(&side_by_side())[0], "");
}

#[test]
fn an_anchor_round_trips_through_the_row_it_is_shown_on() {
    let ids = screen_ids(&side_by_side());
    for stored in ["", "DP-1", "DP-2"] {
        let index = anchor_index(&ids, stored);
        assert_eq!(anchor_at(&ids, index), stored, "stored {stored}");
    }
}

#[test]
fn an_anchor_this_session_does_not_have_shows_as_automatic() {
    let ids = screen_ids(&side_by_side());
    assert_eq!(anchor_index(&ids, "HDMI-9"), 0);
    assert_eq!(anchor_at(&ids, anchor_index(&ids, "HDMI-9")), "");
}

#[test]
fn a_combo_index_no_row_answers_to_is_the_automatic_anchor() {
    let ids = screen_ids(&side_by_side());
    assert_eq!(anchor_at(&ids, 7), "");
    assert_eq!(anchor_at(&ids, -1), "");
}

#[test]
fn two_screens_side_by_side_are_two_halves_of_a_wide_board() {
    let diagram = diagram(&side_by_side(), Some(1));
    approx::assert_relative_eq!(diagram.aspect, 3840.0 / 1080.0);
    let tiles = &diagram.tiles;
    assert_eq!(tiles.len(), 2);
    approx::assert_relative_eq!(tiles[0].x, 0.0);
    approx::assert_relative_eq!(tiles[0].width, 0.5);
    approx::assert_relative_eq!(tiles[1].x, 0.5);
    approx::assert_relative_eq!(tiles[1].height, 1.0);
    assert!(!tiles[0].anchor && tiles[1].anchor);
    assert_eq!(tiles[0].label, "1");
    assert_eq!(tiles[1].label, "2");
}

#[test]
fn a_monitor_left_of_the_primary_still_starts_at_the_boards_edge() {
    let monitors = vec![
        monitor("DP-1", 0, 0, 1920, 1080, true),
        monitor("DP-2", -1280, 0, 1280, 1024, false),
    ];
    let tiles = diagram(&monitors, Some(0)).tiles;
    approx::assert_relative_eq!(tiles[1].x, 0.0);
    approx::assert_relative_eq!(tiles[0].x, 1280.0 / 3200.0);
}

#[test]
fn a_stacked_layout_keeps_its_shape() {
    let monitors = vec![
        monitor("DP-1", 0, 0, 1920, 1080, true),
        monitor("DP-2", 0, 1080, 1920, 1080, false),
    ];
    let diagram = diagram(&monitors, Some(0));
    approx::assert_relative_eq!(diagram.aspect, 1920.0 / 2160.0);
    approx::assert_relative_eq!(diagram.tiles[1].y, 0.5);
}

#[test]
fn a_screen_with_no_pixels_is_not_drawn_and_does_not_renumber_the_rest() {
    let monitors = vec![
        monitor("DP-1", 0, 0, 1920, 1080, true),
        monitor("DP-2", 1920, 0, 0, 0, false),
        monitor("DP-3", 1920, 0, 1920, 1080, false),
    ];
    let tiles = diagram(&monitors, Some(0)).tiles;
    assert_eq!(tiles.len(), 2);
    assert_eq!(tiles[1].label, "3");
}

#[test]
fn a_session_with_nothing_to_draw_has_no_tiles() {
    let diagram = diagram(&[], None);
    assert_eq!(diagram.tiles, [] as [MonitorTile; 0]);
    approx::assert_relative_eq!(diagram.aspect, 1.0);
}

#[test]
fn a_stored_anchor_the_session_still_has_is_the_row_it_names() {
    let ids = screen_ids(&side_by_side());
    assert_eq!(anchor_index(&ids, "DP-2"), 2);
    assert_eq!(anchor_index(&ids, "  DP-2  "), 2);
}

fn settings() -> Framing {
    Framing {
        camera_fov: 20.0,
        sky_fov: 86.0,
        offset_x: 0.0,
        offset_y: 0.0,
    }
}

#[test]
fn the_report_names_every_screen_and_the_renders_it_asks_for() {
    let report = report(&side_by_side(), DisplayMode::EveryScreen, None, settings());
    assert!(report.contains("2 monitors"), "{report}");
    assert!(
        report.contains("DP-1  1920x1080 at (0, 0)  primary"),
        "{report}"
    );
    assert!(report.contains("DP-2  1920x1080 at (1920, 0)"), "{report}");
    assert!(report.contains("anchor: DP-1"), "{report}");
    // Two screens of one size are one render, which is the whole point of
    // the grouping and the thing a person checks this output for.
    assert!(report.contains("1920x1080  screens 1, 2"), "{report}");
}

#[test]
fn the_report_describes_the_canvas_a_span_would_render() {
    let report = report(
        &side_by_side(),
        DisplayMode::AcrossScreens,
        None,
        settings(),
    );
    assert!(report.contains("canvas: 3840x1080 at (0, 0)"), "{report}");
    assert!(
        report.contains("lens: camera 20.0 deg vertical, sky 21"),
        "{report}"
    );
    assert!(
        !report.contains("as wide as it goes"),
        "two screens are inside the sky's range now: {report}"
    );
    assert!(report.contains("3840x1080  screens 1, 2"), "{report}");
}

#[test]
fn the_report_says_when_the_anchor_is_not_the_one_that_was_asked_for() {
    let report = report(
        &side_by_side(),
        DisplayMode::OneScreen,
        Some("HDMI-9"),
        settings(),
    );
    assert!(
        report.contains("anchor: DP-1 (the config asks for \"HDMI-9\""),
        "{report}"
    );
    // One screen is painted and the other is left alone.
    assert!(
        report.contains(
            "1920x1080  screen 1
"
        ),
        "{report}"
    );
}

#[test]
fn the_signal_line_carries_the_rectangles_and_the_exports() {
    let line = signal_line(&side_by_side(), DisplayMode::AcrossScreens, Some("DP-2"));
    assert_eq!(
        line,
        "monitors=2 mode=across-screens anchor=1 fell_back=0 rects=0,0,1920,1080;1920,0,1920,1080 images=3840x1080"
    );
    assert!(
        !line.contains("  "),
        "every value has to be one space-free token: {line}"
    );
}

#[test]
fn the_signal_line_reports_a_session_with_no_screens_rather_than_inventing_one() {
    let line = signal_line(&[], DisplayMode::EveryScreen, None);
    assert!(line.contains("monitors=0"), "{line}");
    assert!(line.contains("anchor=-1"), "{line}");
    assert!(line.ends_with("rects= images="), "{line}");
}

#[test]
fn the_mode_combo_offers_every_mode_in_order() {
    let options = mode_options();
    assert_eq!(options.len(), DisplayMode::ALL.len());
    for mode in DisplayMode::ALL {
        assert_eq!(options[mode.index()], mode.label());
    }
}
