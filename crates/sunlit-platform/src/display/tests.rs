use super::linux::parse_outputs;
use super::*;

/// The shape `xrandr --query` answers with in the Linux test guest: one
/// virtio output, primary, with its mode list indented under it, and the
/// second virtio head that guest has with nothing plugged into it.
const GUEST: &str = "\
Screen 0: minimum 320 x 200, current 1920 x 1080, maximum 16384 x 16384
Virtual-1 connected primary 1920x1080+0+0 (normal left inverted right x axis y axis) 0mm x 0mm
   1920x1080     59.96*+
   1280x800      59.81
Virtual-2 disconnected (normal left inverted right x axis y axis)
";

/// Two monitors, the second above and to the left of the origin, and a
/// connected output with no mode assigned.
///
/// The primary is deliberately not the first output listed, and the
/// disconnected `DP-3` deliberately still carries geometry.
const DESK: &str = "\
Screen 0: minimum 8 x 8, current 5120 x 1440, maximum 32767 x 32767
DP-1 connected 3440x1440+1680+0 (normal left inverted right x axis y axis) 800mm x 335mm
   3440x1440    143.92*+
HDMI-1 connected primary 1680x1050+0-200 right (normal left inverted right x axis y axis) 474mm x 296mm
   1680x1050     59.95*+
DP-2 connected (normal left inverted right x axis y axis)
DP-3 disconnected 1920x1080+5120+0 (normal left inverted right x axis y axis) 0mm x 0mm
eDP-1 disconnected (normal left inverted right x axis y axis)
";

/// The guest's one output, read whole.
///
/// "0mm x 0mm" and "normal left inverted right x axis y axis" sit on the
/// same line and both contain an `x`, so a parser that searched for one
/// would find more geometry than there is.
#[test]
fn the_guests_single_output_is_read_with_its_mode() {
    let outputs = parse_outputs(GUEST);
    assert_eq!(
        outputs,
        vec![Output {
            name: "Virtual-1".to_owned(),
            primary: true,
            width: 1920,
            height: 1080,
            x: 0,
            y: 0,
        }]
    );
    assert_eq!(
        primary_of(&outputs).map(|o| (o.width, o.height)),
        Some((1920, 1080))
    );
}

/// The desk's five outputs come to exactly two, with their signs intact.
///
/// Each of the three the parser drops is dropped for its own reason.
/// "disconnected" contains "connected", which is why whole tokens are
/// compared rather than the line searched. `DP-3` is disconnected and still
/// holding a mode, which is what xrandr prints for an output that was
/// configured and then unplugged, so the geometry filter alone would let it
/// through. `DP-2` is connected with nothing displayed on it, so a window
/// placed there would be on a black screen. `eDP-1` is neither.
#[test]
fn the_desk_parses_to_the_outputs_a_window_could_go_on() {
    assert_eq!(
        parse_outputs(DESK),
        vec![
            Output {
                name: "DP-1".to_owned(),
                primary: false,
                width: 3440,
                height: 1440,
                x: 1680,
                y: 0,
            },
            Output {
                name: "HDMI-1".to_owned(),
                primary: true,
                width: 1680,
                height: 1050,
                x: 0,
                y: -200,
            },
        ]
    );
}

#[test]
fn the_primary_is_the_one_xrandr_marked_and_not_the_first_listed() {
    // The two are the same on most sessions, which is why this fixture makes
    // them differ: xrandr lists outputs in the X server's own order, and the
    // monitor a person is looking at is whichever one is marked.
    let outputs = parse_outputs(DESK);
    assert_eq!(outputs[0].name, "DP-1", "{outputs:?}");
    assert_eq!(
        primary_of(&outputs).map(|o| o.name.as_str()),
        Some("HDMI-1")
    );
    // The resolution too, because that is what taking the first costs: a
    // wallpaper rendered for the wrong monitor, which the desktop's own zoom
    // fill then crops.
    assert_eq!(
        primary_of(&outputs).map(|o| (o.width, o.height)),
        Some((1680, 1050))
    );
    // With nothing marked the first is the answer, which is the commonest
    // case here: XFCE marks no output at all, and neither does a
    // single-output session.
    let unmarked: Vec<Output> = outputs
        .iter()
        .map(|o| Output {
            primary: false,
            ..o.clone()
        })
        .collect();
    assert_eq!(primary_of(&unmarked).map(|o| o.name.as_str()), Some("DP-1"));
}

#[test]
fn nothing_at_all_is_no_outputs_rather_than_a_guess() {
    assert_eq!(parse_outputs(""), [] as [Output; 0]);
    assert_eq!(
        parse_outputs("xrandr: Can't open display\n"),
        [] as [Output; 0]
    );
    assert!(primary_of(&[]).is_none());
}

#[test]
fn an_output_becomes_a_monitor_with_its_connector_as_both_names() {
    // The connector name is the key a setter addresses and the name a
    // person recognizes, and on Linux those are the same string.
    let monitors: Vec<Monitor> = parse_outputs(DESK).into_iter().map(Monitor::from).collect();
    assert_eq!(monitors.len(), 2, "{monitors:?}");
    assert_eq!(monitors[0].id, "DP-1");
    assert_eq!(monitors[0].label, "DP-1");
    assert_eq!((monitors[0].width, monitors[0].height), (3440, 1440));
    assert_eq!((monitors[0].x, monitors[0].y), (1680, 0));
    assert!(!monitors[0].primary);
    assert_eq!((monitors[1].x, monitors[1].y), (0, -200));
    assert!(monitors[1].primary);
    assert_eq!(
        monitors[0].rect(),
        layout::Rect {
            x: 1680,
            y: 0,
            width: 3440,
            height: 1440
        }
    );
}

/// Everything above this reads one list, so a platform that cannot ask has
/// to be distinguishable from a session with nothing on it.
#[test]
fn a_platform_with_no_query_answers_that_it_cannot_ask() {
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    assert!(monitors().is_none());
    // Where there is a query, it either answered or said it could not, and
    // both are answers this run must not confuse for a monitor list.
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    if let Some(list) = monitors() {
        assert!(
            list.iter().all(|m| !m.id.is_empty()),
            "a monitor nothing can address is not one to plan around: {list:?}"
        );
    }
}

fn overlaps(output: &Output, x: i32, y: i32, width: i32, height: i32) -> bool {
    let rect = layout::Rect {
        x,
        y,
        width: width.unsigned_abs(),
        height: height.unsigned_abs(),
    };
    let output = layout::Rect {
        x: output.x,
        y: output.y,
        width: output.width,
        height: output.height,
    };
    output.overlap_area(&rect) > 0
}

#[test]
fn overlap_is_half_open_on_the_far_edges() {
    let output = Output {
        name: "DP-1".to_owned(),
        primary: true,
        width: 1920,
        height: 1080,
        x: 0,
        y: 0,
    };
    // A title bar inside it.
    assert!(overlaps(&output, 100, 100, 800, 30));
    // Its top left corner exactly.
    assert!(overlaps(&output, 0, 0, 1, 1));
    // One pixel past the right and bottom edges, which is the next monitor.
    assert!(!overlaps(&output, 1920, 0, 10, 10));
    assert!(!overlaps(&output, 0, 1080, 10, 10));
    // Straddling the left edge from outside still overlaps.
    assert!(overlaps(&output, -5, 10, 10, 10));
    // Entirely off to the left does not.
    assert!(!overlaps(&output, -100, 10, 50, 10));
}

#[test]
fn an_output_far_from_the_origin_does_not_overflow_the_check() {
    let output = Output {
        name: "DP-1".to_owned(),
        primary: true,
        width: 1920,
        height: 1080,
        x: i32::MAX - 10,
        y: i32::MAX - 10,
    };
    assert!(!overlaps(&output, 0, 0, 100, 100));
    assert!(overlaps(
        &output,
        i32::MAX - 5,
        i32::MAX - 5,
        i32::MAX,
        i32::MAX
    ));
}
