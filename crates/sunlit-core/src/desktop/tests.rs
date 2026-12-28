use super::*;

pub(super) fn commands(desktop: &str, path: &str, discovered: &str) -> Vec<Invocation> {
    commands_on(desktop, path, discovered, &[])
}

/// One image, shown on every monitor named, which is what a single-screen
/// session and every reach short of per-monitor come down to.
pub(super) fn commands_on(
    desktop: &str,
    path: &str,
    discovered: &str,
    monitors: &[&str],
) -> Vec<Invocation> {
    let placement = Placement {
        per_monitor: monitors
            .iter()
            .map(|m| ((*m).to_owned(), PathBuf::from(path)))
            .collect(),
        untouched: Vec::new(),
        by_position: std::iter::repeat_n(Some(PathBuf::from(path)), monitors.len().max(1))
            .collect(),
        single: PathBuf::from(path),
        spanned: false,
    };
    detect(desktop)
        .unwrap_or_else(|| panic!("{desktop} has a backend"))
        .commands(&placement, discovered)
}

/// A two-monitor session where each screen has its own picture.
pub(super) fn two_screens() -> Placement {
    Placement {
        per_monitor: vec![
            ("Virtual-1".to_owned(), PathBuf::from("/w-0.png")),
            ("Virtual-2".to_owned(), PathBuf::from("/w-1.png")),
        ],
        untouched: Vec::new(),
        by_position: vec![
            Some(PathBuf::from("/w-0.png")),
            Some(PathBuf::from("/w-1.png")),
        ],
        single: PathBuf::from("/w-0.png"),
        spanned: false,
    }
}

#[test]
fn gnome_sets_both_keys_as_uris() {
    let cmds = commands("GNOME", "/home/tester/w.png", "");
    // The fill mode first, then the two image keys.
    assert_eq!(cmds.len(), 3, "{cmds:?}");
    for (cmd, key) in cmds[1..].iter().zip(["picture-uri", "picture-uri-dark"]) {
        assert_eq!(cmd.program, "gsettings");
        assert_eq!(
            cmd.args,
            vec![
                "set".to_owned(),
                "org.gnome.desktop.background".to_owned(),
                key.to_owned(),
                "file:///home/tester/w.png".to_owned(),
            ]
        );
    }

    let cinnamon: Vec<String> = commands("X-Cinnamon", "/w.png", "")
        .into_iter()
        .map(|c| c.args[2].clone())
        .collect();
    assert!(
        !cinnamon.contains(&"picture-uri-dark".to_owned()),
        "{cinnamon:?}"
    );
}

#[test]
fn the_image_is_made_to_fill_the_screen_before_it_is_set() {
    for desktop in ["GNOME", "X-Cinnamon", "MATE", "Budgie"] {
        let cmds = commands(desktop, "/w.png", "");
        assert_eq!(cmds[0].args[2], "picture-options", "{desktop}: {cmds:?}");
        assert_eq!(cmds[0].args[3], "zoom", "{desktop}: {cmds:?}");
        // And the write that carries the picture comes after it, so the
        // repaint it triggers is the one showing the new image.
        assert!(cmds.len() > 1, "{desktop}: {cmds:?}");
        assert!(
            cmds.last().expect("a command").args[3].contains("/w.png"),
            "{desktop}: {cmds:?}"
        );
    }
    // Plasma's own tool decides its fill mode itself, and LXQt's row is one
    // that has never run, so neither gets an option invented for it.
    assert_eq!(commands("KDE", "/w.png", "").len(), 1);
    assert_eq!(commands("LXQt", "/w.png", "").len(), 1);
}

#[test]
fn the_session_names_itself_before_what_it_is_built_on() {
    // Both of these end in GNOME and only one of them is GNOME.
    assert_eq!(detect("Budgie:GNOME").map(|b| b.desktop), Some("Budgie"));
    assert_eq!(detect("ubuntu:GNOME").map(|b| b.desktop), Some("GNOME"));
    // And the guest's four, as their sessions set the variable.
    assert_eq!(detect("KDE").map(|b| b.desktop), Some("KDE Plasma"));
    assert_eq!(detect("XFCE").map(|b| b.desktop), Some("XFCE"));
    assert_eq!(detect("X-Cinnamon").map(|b| b.desktop), Some("Cinnamon"));
    assert_eq!(detect("GNOME").map(|b| b.desktop), Some("GNOME"));
}

/// What each of the table's desktops is called by the sessions that run it,
/// and the setter that name chose before there was anything but the table.
#[test]
fn the_desktops_in_the_table_choose_the_setter_they_always_chose() {
    for (session, setter) in [
        ("KDE", "kde"),
        ("plasma", "kde"),
        ("XFCE", "xfce"),
        ("X-Cinnamon", "cinnamon"),
        ("Cinnamon", "cinnamon"),
        ("MATE", "mate"),
        ("LXQt", "lxqt"),
        ("Budgie:GNOME", "budgie"),
        ("GNOME", "gnome"),
        ("ubuntu:GNOME", "gnome"),
        ("pop:GNOME", "gnome"),
        ("GNOME-Classic:GNOME", "gnome"),
        ("GNOME-Flashback:GNOME", "gnome"),
        ("Unity", "unity"),
        ("Unity:Unity7", "unity"),
    ] {
        assert_eq!(
            detect(session).map(|backend| backend.setter),
            Some(setter),
            "{session}"
        );
    }
}

#[test]
fn the_match_is_case_insensitive_and_ignores_padding() {
    for spelling in ["kde", "KDE", "Kde", " KDE ", "plasma:KDE"] {
        assert_eq!(
            detect(spelling).map(|b| b.desktop),
            Some("KDE Plasma"),
            "{spelling}"
        );
    }
}

#[test]
fn a_desktop_with_no_row_is_refused_by_name() {
    assert_eq!(detect("Enlightenment"), None);
    assert_eq!(detect("COSMIC"), None);
    assert_eq!(detect(""), None);
    assert_eq!(detect(":::"), None);
}

#[test]
fn mate_takes_a_path_where_the_others_take_a_uri() {
    // The key is `picture-filename`, and a URI in it leaves the desktop with
    // no wallpaper and no complaint.
    let cmds = commands("MATE", "/home/tester/w.png", "");
    let image = cmds.last().expect("the image is set");
    assert_eq!(image.args[2], "picture-filename");
    assert_eq!(image.args[3], "/home/tester/w.png");
    assert!(!image.args[3].contains("file://"));
}

#[test]
fn a_uri_escapes_what_would_change_its_meaning_and_nothing_more() {
    assert_eq!(
        file_uri(Path::new("/home/a b/w.png")),
        "file:///home/a%20b/w.png"
    );
    assert_eq!(
        file_uri(Path::new("/home/t/w-1_2.3~.png")),
        "file:///home/t/w-1_2.3~.png"
    );
    // A `#` would truncate the URI at the fragment, and a `?` at the query.
    assert_eq!(
        file_uri(Path::new("/t/a#b?c.png")),
        "file:///t/a%23b%3Fc.png"
    );
}

#[test]
fn every_backend_names_the_program_its_commands_run() {
    // The probe happens before anything is rendered, so it has to look for
    // the program the commands will actually invoke.
    for Row { names, backend, .. } in ROWS {
        let desktop = names[0];
        let discovered = "/backdrop/screen0/monitor0/workspace0/image-style\n\
                          /backdrop/screen0/monitor0/workspace0/last-image";
        let placement = Placement {
            per_monitor: vec![("Virtual-1".to_owned(), PathBuf::from("/w.png"))],
            ..Placement::single(PathBuf::from("/w.png"))
        };
        let cmds = backend.commands(&placement, discovered);
        assert!(!cmds.is_empty(), "{desktop} produced no command");
        for cmd in &cmds {
            assert_eq!(Some(cmd.program), backend.program, "{desktop}");
        }
        if let Some(discovery) = backend.discovery() {
            assert_eq!(Some(discovery.program), backend.program, "{desktop}");
        }
    }
}

/// The gsettings schemas have one wallpaper and a fit mode, and `spanned` is
/// the only thing in either that reaches past one screen.
#[test]
fn a_canvas_is_spanned_and_one_screens_image_is_zoomed() {
    for desktop in ["GNOME", "X-Cinnamon", "MATE", "Budgie"] {
        let backend = detect(desktop).expect(desktop);
        let spanned = Placement {
            per_monitor: Vec::new(),
            untouched: Vec::new(),
            by_position: vec![Some(PathBuf::from("/canvas.png"))],
            single: PathBuf::from("/canvas.png"),
            spanned: true,
        };
        let cmds = backend.commands(&spanned, "");
        assert_eq!(cmds[0].args[2], "picture-options", "{desktop}: {cmds:?}");
        assert_eq!(cmds[0].args[3], "spanned", "{desktop}: {cmds:?}");
        assert!(
            cmds.last().expect("a command").args[3].contains("canvas.png"),
            "{desktop}: {cmds:?}"
        );
    }
}

/// Every row says how far it reaches, and the reach is what decides what a
/// publish writes rather than the sink guessing per desktop.
///
/// Plasma has no span mode, so a view across the screens arrives already cut
/// and goes out the same way every other per-monitor publish does, which is
/// why it reaches every mode without degrading any of them.
#[test]
fn every_row_says_how_far_it_reaches() {
    assert_eq!(detect("XFCE").unwrap().reach(), Reach::PerMonitor);
    for desktop in ["GNOME", "X-Cinnamon", "MATE", "Budgie"] {
        assert_eq!(
            detect(desktop).unwrap().reach(),
            Reach::Spanned,
            "{desktop}"
        );
    }
    assert_eq!(detect("KDE").unwrap().reach(), Reach::PerMonitor);
    assert_eq!(detect("LXQt").unwrap().reach(), Reach::OneImage);
    for mode in DisplayMode::ALL {
        assert_eq!(
            detect("KDE").unwrap().degradation(mode, 2),
            None,
            "{mode:?}"
        );
    }
}

/// A mode a desktop cannot reach is not a failure, and the sentence that
/// says what happened instead names the desktop.
#[test]
fn a_desktop_that_cannot_reach_the_mode_says_what_it_did_instead() {
    // One screen has nothing to explain: all three modes mean the same.
    for Row { backend, .. } in ROWS {
        for mode in DisplayMode::ALL {
            assert_eq!(backend.degradation(mode, 1), None, "{}", backend.desktop);
        }
    }
    // XFCE reaches every mode on any number of screens.
    let xfce = detect("XFCE").unwrap();
    for mode in DisplayMode::ALL {
        assert_eq!(xfce.degradation(mode, 2), None, "{mode:?}");
    }
    // GNOME can span and cannot do anything else per screen.
    let gnome = detect("GNOME").unwrap();
    assert_eq!(gnome.degradation(DisplayMode::AcrossScreens, 2), None);
    let note = gnome
        .degradation(DisplayMode::EveryScreen, 2)
        .expect("GNOME cannot give two screens two images");
    assert!(note.contains("GNOME"), "{note}");
    // LXQt sets one wallpaper and cannot span, so the span mode loses
    // something the other two do not and gets its own sentence.
    let lxqt = detect("LXQt").unwrap();
    let spanning = lxqt
        .degradation(DisplayMode::AcrossScreens, 2)
        .expect("LXQt has no span mode");
    assert!(spanning.contains("LXQt"), "{spanning}");
    assert_ne!(
        Some(spanning),
        lxqt.degradation(DisplayMode::EveryScreen, 3),
        "the span mode loses something the other modes do not"
    );
    assert!(
        lxqt.degradation(DisplayMode::OneScreen, 3)
            .expect("three screens all get the one image")
            .contains('3')
    );
}

#[test]
fn no_two_backends_answer_to_the_same_name() {
    // One name in two rows would make the table's answer depend on its
    // order, which the detection deliberately does not use.
    let mut seen: Vec<&str> = ROWS.iter().flat_map(|row| row.names).copied().collect();
    let before = seen.len();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), before, "a desktop name appears in two rows");
    // Nor two rows to the same setter name, which is what the forcing
    // variable looks them up by.
    let mut setters: Vec<&str> = ROWS.iter().map(|row| row.backend.setter).collect();
    let rows = setters.len();
    setters.sort_unstable();
    setters.dedup();
    assert_eq!(setters.len(), rows, "a setter name appears in two rows");
    // And every name is already lower case, since that is what it is
    // compared against.
    for name in seen {
        assert_eq!(name, name.to_ascii_lowercase(), "{name}");
    }
}
