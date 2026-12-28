use super::*;

/// Real `xrandr --query` output from the Linux guest's shape: the connected
/// output with its mode, the mode list indented under it, and the head with
/// nothing on it.
const XRANDR: &str = "\
Screen 0: minimum 320 x 200, current 3840 x 1080, maximum 16384 x 16384
Virtual-1 connected primary 1920x1080+0+0 (normal left inverted right x axis y axis) 0mm x 0mm
   1920x1080     59.96*+
   1280x800      59.81
Virtual-2 connected 1920x1080+1920+0 (normal left inverted right x axis y axis) 0mm x 0mm
   1920x1080     59.96*+
Virtual-3 disconnected (normal left inverted right x axis y axis)
";

#[test]
fn the_screens_are_the_connected_outputs_with_their_places() {
    let screens = parse_screens(XRANDR);
    assert_eq!(
        screens,
        vec![
            Screen {
                name: "Virtual-1".to_owned(),
                geometry: "1920x1080+0+0".to_owned(),
            },
            Screen {
                name: "Virtual-2".to_owned(),
                geometry: "1920x1080+1920+0".to_owned(),
            },
        ],
        "the disconnected head or the mode list got in"
    );
}

#[test]
fn a_connected_output_with_no_mode_is_a_screen_with_nowhere_to_draw() {
    let screens = parse_screens(
        "Virtual-2 connected (normal left inverted right x axis y axis)\n   1920x1080 59.96\n",
    );
    assert_eq!(screens.len(), 1);
    assert!(screens[0].geometry.is_empty(), "{:?}", screens[0]);
    assert!(
        screen_report(&screens, 1).contains("no mode"),
        "a screen with nothing on it reads as one that has something"
    );
}

#[test]
fn a_session_that_came_up_with_fewer_screens_than_were_asked_for_says_so() {
    let report = screen_report(&parse_screens(XRANDR), 3);
    assert!(report.contains("warning:"), "{report}");
    assert!(report.contains("3 screens were asked for"), "{report}");
    assert!(report.contains("has 2"), "{report}");
}

/// Two screens at one origin is what X does on its own, and it counts as
/// two everywhere except on the console, where it is one picture twice.
#[test]
fn two_screens_stacked_on_one_origin_are_not_a_desktop_across_both() {
    let stacked = "\
Virtual-1 connected primary 1920x1080+0+0 (normal left inverted right x axis y axis) 0mm x 0mm
Virtual-2 connected 1920x1080+0+0 (normal left inverted right x axis y axis) 0mm x 0mm
";
    let report = screen_report(&parse_screens(stacked), 2);
    assert!(report.contains("share an origin"), "{report}");

    // And the layout that is right says nothing beyond what it is.
    let placed = screen_report(&parse_screens(XRANDR), 2);
    assert!(!placed.contains("warning:"), "{placed}");
    assert!(placed.contains("Virtual-1 1920x1080+0+0"), "{placed}");
    assert!(placed.contains("Virtual-2 1920x1080+1920+0"), "{placed}");
}

/// A pointer that covers a desktop wider than the window it is driven from
/// clicks somewhere else, so a guest that could not be mapped has to say so
/// rather than look like one that was.
#[test]
fn the_pointer_says_which_screen_it_clicks_on_and_which_it_does_not() {
    let mapped = pointer_report(&format!("something first\n{POINTER_MARK}Virtual-1\n"));
    assert!(mapped.contains("Virtual-1"), "{mapped}");
    assert!(!mapped.contains("warning"), "{mapped}");
    // The other screens are not the same as the mapped one, and a reader who
    // is not told that will click on them and wonder.
    assert!(mapped.contains("looking at"), "{mapped}");

    for answer in [format!("{POINTER_MARK}none"), String::new()] {
        let missing = pointer_report(&answer);
        assert!(missing.contains("warning"), "{missing}");
        assert!(missing.contains("xinput"), "{missing}");
    }
}

/// The command runs in a session it did not start, and everything it needs
/// to reach that session is in the file the guest contract writes at login.
#[test]
fn the_screen_placement_takes_the_sessions_own_environment() {
    let command = place_screens_command();
    assert!(
        command.contains(&format!(
            ". {}/session.env",
            crate::provider::GUEST_ROOT_LINUX
        )),
        "{command}"
    );
    assert!(command.contains("DISPLAY"), "{command}");
    // The placement is the point: without --right-of the second output
    // lands on the first and the guest has one screen shown twice.
    assert!(command.contains("--right-of"), "{command}");
    // And it ends by asking what happened rather than by trusting that it
    // worked, which is what the report reads.
    assert!(command.trim_end().ends_with("xrandr --query"), "{command}");
}
