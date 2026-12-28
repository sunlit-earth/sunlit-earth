use std::path::{Path, PathBuf};

use sunlit_earth::autostart::Autostart;
use sunlit_earth::autostart::ui::*;

#[test]
fn an_entry_for_this_copy_has_no_note() {
    let exe = PathBuf::from("/usr/bin/sunlit-earth");
    assert_eq!(
        view(&Autostart::On { exe: exe.clone() }, Some(&exe)),
        View {
            on: true,
            available: true,
            note: String::new()
        }
    );
}

#[test]
fn an_entry_for_another_copy_names_it() {
    let view = view(
        &Autostart::On {
            exe: PathBuf::from("/opt/other/sunlit-earth"),
        },
        Some(Path::new("/usr/bin/sunlit-earth")),
    );
    assert!(view.on);
    assert!(view.note.contains("/opt/other/sunlit-earth"), "{view:?}");
}

#[test]
fn the_systems_switch_off_reads_as_off_and_says_where() {
    let view = view(
        &Autostart::TurnedOffBySystem {
            exe: PathBuf::from("x"),
        },
        None,
    );
    assert!(!view.on);
    assert!(view.available);
    assert!(view.note.starts_with("Turned off in"), "{view:?}");
}

#[test]
fn an_unsupported_session_disables_the_switch_with_its_reason() {
    let view = view(
        &Autostart::Unsupported {
            reason: "Add `exec x` to its config.".to_owned(),
        },
        None,
    );
    assert!(!view.on && !view.available);
    assert_eq!(view.note, "Add `exec x` to its config.");
}
