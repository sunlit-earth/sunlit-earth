mod linux;
mod macos;
mod ui;

use std::path::PathBuf;

use sunlit_earth::autostart::*;

#[test]
fn a_stand_in_answers_the_reads_and_keeps_the_writes() {
    let _outer = stand_in_for_this_thread(Autostart::Unsupported {
        reason: "outer".to_owned(),
    });
    {
        let _inner = stand_in_for_this_thread(Autostart::Off);
        assert_eq!(read(), Autostart::Off);
        let (state, written) = set(true);
        assert_eq!(written, Ok(()));
        assert_eq!(state.exe(), this_exe().ok().as_deref());
        assert!(read().is_on());
        assert_eq!(set(false), (Autostart::Off, Ok(())));
    }
    assert_eq!(read().state_name(), "unsupported");
}

#[test]
#[cfg(any(windows, target_os = "macos"))]
#[should_panic(expected = "has not claimed user state")]
fn without_a_stand_in_a_test_may_not_read_the_entry() {
    let _ = read();
}

#[test]
fn the_status_line_names_the_state_and_the_executable_on_one_line() {
    let line = Autostart::On {
        exe: PathBuf::from("/opt/Sunlit Earth/sunlit-earth"),
    }
    .signal_line();
    assert_eq!(line.split_whitespace().count(), 3, "{line}");
    assert!(line.starts_with("autostart state=on exe="), "{line}");
    assert_eq!(
        Autostart::Off.signal_line(),
        "autostart state=off exe=",
        "no entry, no executable"
    );
    assert!(
        Autostart::TurnedOffBySystem {
            exe: PathBuf::from("x")
        }
        .signal_line()
        .contains("state=off-by-system")
    );
}

#[test]
fn the_status_line_reads_back() {
    let exe = PathBuf::from(r"C:\Program Files\Sunlit Earth 100%\sunlit-earth.exe");
    let line = format!(
        "SIGNAL:{}",
        Autostart::On { exe: exe.clone() }.signal_line()
    );
    assert_eq!(
        AutostartSignal::parse(&line),
        Some(AutostartSignal {
            state: "on".to_owned(),
            exe: exe.to_string_lossy().into_owned(),
        })
    );
    assert_eq!(
        AutostartSignal::parse(&Autostart::Off.signal_line()),
        Some(AutostartSignal {
            state: "off".to_owned(),
            exe: String::new(),
        })
    );
}

#[test]
fn only_an_entry_that_runs_shows_the_switch_on() {
    let exe = PathBuf::from("x");
    assert!(Autostart::On { exe: exe.clone() }.is_on());
    assert!(!Autostart::TurnedOffBySystem { exe }.is_on());
    assert!(!Autostart::Off.is_on());
    assert!(
        !Autostart::Unsupported {
            reason: String::new()
        }
        .is_on()
    );
}
