use super::*;
use crate::test_support::Scratch;

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn running(elapsed: u64, disk: u64) -> Sample {
    Sample {
        elapsed: secs(elapsed),
        disk,
        guest: Guest::Running,
        screen: None,
    }
}

fn stopped(elapsed: u64, disk: u64, at: Option<&str>) -> Sample {
    Sample {
        elapsed: secs(elapsed),
        disk,
        guest: Guest::Stopped {
            status: "paused".to_owned(),
            at: at.map(str::to_owned),
        },
        screen: None,
    }
}

fn text(action: &Action) -> String {
    match action {
        Action::Quiet => "(quiet)".to_owned(),
        Action::Say(t) | Action::Resume(t) | Action::GiveUp(t) => t.clone(),
    }
}

#[test]
fn the_first_reading_is_printed_and_the_next_few_are_not() {
    let mut trend = Trend::new();
    assert!(matches!(trend.observe(&running(5, 1024)), Action::Say(_)));
    assert_eq!(trend.observe(&running(10, 2048)), Action::Quiet);
    assert_eq!(trend.observe(&running(30, 4096)), Action::Quiet);
    let minute = trend.observe(&running(65, 8192));
    assert!(matches!(minute, Action::Say(_)), "{minute:?}");
}

#[test]
fn a_line_carries_the_size_the_rate_and_the_guest() {
    let mut trend = Trend::new();
    let _ = trend.observe(&running(5, 1_000_000_000));
    let line = text(&trend.observe(&running(65, 2_000_000_000)));
    assert!(line.starts_with("1m05s  "), "{line}");
    assert!(line.contains("1.9 GiB on disk"), "{line}");
    // A gigabyte in the minute since the last line.
    assert!(line.contains("/min"), "{line}");
    assert!(line.contains("guest running"), "{line}");
}

#[test]
fn a_disk_that_stopped_growing_says_how_long_for() {
    let mut trend = Trend::new();
    let _ = trend.observe(&running(5, 12_000_000_000));
    let line = text(&trend.observe(&running(605, 12_000_000_000)));
    assert!(line.contains("unchanged for 10m00s"), "{line}");
    assert!(!line.contains("/min"), "{line}");
}

#[test]
fn a_still_screen_is_told_from_a_changing_one() {
    let mut trend = Trend::new();
    let mut sample = running(5, 1024);
    sample.screen = Some("crc32:aaaaaaaa".to_owned());
    let first = text(&trend.observe(&sample));
    assert!(first.contains("screen changing"), "{first}");

    let mut later = running(65, 1024);
    later.screen = Some("crc32:bbbbbbbb".to_owned());
    let changed = text(&trend.observe(&later));
    assert!(changed.contains("screen changing"), "{changed}");

    let mut same = running(600, 1024);
    same.screen = Some("crc32:bbbbbbbb".to_owned());
    let still = text(&trend.observe(&same));
    assert!(still.contains("screen unchanged for 8m55s"), "{still}");
}

#[test]
fn a_stopped_guest_is_reported_and_started_again() {
    let mut trend = Trend::new();
    let _ = trend.observe(&running(5, 12_000_000_000));
    let action = trend.observe(&stopped(10, 12_000_000_000, Some("0xfffd3da2")));
    let line = text(&action);
    assert!(matches!(action, Action::Resume(_)), "{action:?}");
    assert!(line.contains("the guest is stopped (paused)"), "{line}");
    assert!(line.contains("at 0xfffd3da2"), "{line}");
    assert!(line.contains("starting it again"), "{line}");
}

#[test]
fn a_guest_that_stops_twice_in_the_same_place_ends_the_build() {
    let mut trend = Trend::new();
    let _ = trend.observe(&stopped(10, 12_000_000_000, Some("0xfffd3da2")));
    let action = trend.observe(&stopped(15, 12_000_000_000, Some("0xfffd3da2")));
    let line = text(&action);
    assert!(matches!(action, Action::GiveUp(_)), "{action:?}");
    assert!(line.contains("stopped again"), "{line}");
    assert!(line.contains("not going to run"), "{line}");
    assert!(line.contains("SSH timeout"), "{line}");
}

#[test]
fn a_stop_that_moved_on_is_started_again_rather_than_given_up_on() {
    let mut trend = Trend::new();
    let _ = trend.observe(&stopped(10, 12_000_000_000, Some("0xfffd3da2")));
    // A different instruction, and a disk that grew: the machine is doing
    // something between the stops, whatever it is.
    let moved = trend.observe(&stopped(15, 12_000_000_000, Some("0xdeadbeef")));
    assert!(matches!(moved, Action::Resume(_)), "{moved:?}");
    let mut trend = Trend::new();
    let _ = trend.observe(&stopped(10, 12_000_000_000, Some("0xfffd3da2")));
    let wrote = trend.observe(&stopped(15, 12_500_000_000, Some("0xfffd3da2")));
    assert!(matches!(wrote, Action::Resume(_)), "{wrote:?}");
}

#[test]
fn a_guest_that_comes_back_says_so_instead_of_ending_the_build() {
    let mut trend = Trend::new();
    let _ = trend.observe(&stopped(10, 12_000_000_000, Some("0xfffd3da2")));
    let back = trend.observe(&running(15, 12_000_000_000));
    assert!(text(&back).contains("running again"), "{back:?}");
    // And the stop is forgotten, so a later one is resumed on its own
    // merits rather than being treated as the second of a pair.
    let again = trend.observe(&stopped(20, 12_000_000_000, Some("0xfffd3da2")));
    assert!(matches!(again, Action::Resume(_)), "{again:?}");
}

#[test]
fn an_unmonitored_image_still_reports_its_disk() {
    let mut trend = Trend::new();
    let sample = Sample {
        elapsed: secs(5),
        disk: 3_000_000_000,
        guest: Guest::Unmonitored,
        screen: None,
    };
    let line = text(&trend.observe(&sample));
    assert!(line.contains("2.8 GiB on disk"), "{line}");
    assert!(!line.contains("guest"), "{line}");
}

#[test]
fn a_guest_that_turned_itself_off_is_said_at_once_and_not_resumed() {
    // The Hyper-V build's signal for "the install ended". Reported the
    // moment it changes rather than at the next heartbeat, and never as
    // something to start again: there is nothing wedged to recover.
    let mut trend = Trend::new();
    let _ = trend.observe(&running(5, 12_000_000_000));
    let sample = Sample {
        elapsed: secs(10),
        disk: 12_000_000_000,
        guest: Guest::Off {
            state: "Off".to_owned(),
        },
        screen: None,
    };
    let action = trend.observe(&sample);
    assert!(matches!(action, Action::Say(_)), "{action:?}");
    let line = text(&action);
    assert!(line.contains("the guest is Off"), "{line}");
    assert!(!line.contains("starting it again"), "{line}");
}

#[test]
fn a_monitor_that_goes_quiet_is_reported_when_it_happens() {
    let mut trend = Trend::new();
    let _ = trend.observe(&running(5, 1024));
    let sample = Sample {
        elapsed: secs(10),
        disk: 1024,
        guest: Guest::Silent("the QMP socket closed".to_owned()),
        screen: None,
    };
    // Not held back for the heartbeat: the state changed.
    let line = text(&trend.observe(&sample));
    assert!(line.contains("stopped answering"), "{line}");
    assert!(line.contains("the QMP socket closed"), "{line}");
}

#[test]
fn the_verdict_names_the_screenshot_when_there_is_one() {
    let dir = Scratch::new("verdict");
    let screen = dir.join("screen.png");
    assert!(
        !gave_up(&screen).contains("screen"),
        "a screenshot that was never taken is not offered"
    );
    std::fs::write(&screen, b"not really a png").expect("write");
    let named = gave_up(&screen);
    assert!(named.contains("could not be started again"), "{named}");
    assert!(
        named.contains(&screen.display().to_string()),
        "the path itself has to be in the line: {named}"
    );
}

#[test]
fn presses_are_counted_in_english() {
    assert_eq!(presses(1), "1 press");
    assert_eq!(presses(51), "51 presses");
}

#[test]
fn a_watcher_over_a_guest_that_will_not_run_ends_the_build() {
    // The whole thread, against a monitor that answers "paused" forever:
    // the boot key, the polling, the resume, the verdict, and the `quit`
    // that makes Packer fail now rather than at its SSH timeout.
    let dir = Scratch::new("watch_giveup");
    let disk = dir.join(crate::commands::build_image::BUILT_DISK);
    // Sparse rather than written: this only has to look big enough for the
    // boot key to see an installer at work and stop pressing.
    let file = std::fs::File::create(&disk).expect("create the test disk");
    file.set_len(INSTALLER_WRITING_BYTES + 1)
        .expect("size the test disk");
    drop(file);

    // A screenshot from an earlier poll, so the verdict has one to name.
    let screen = dir.join("screen.png");
    std::fs::write(&screen, b"not really a png").expect("write the screen");

    let server = qmp::fake::Server::start(&["paused"]);
    let watcher = spawn(Watch {
        image: Image::Windows,
        qmp_port: Some(server.port),
        disk,
        screen: screen.clone(),
        poll: Duration::from_millis(20),
    });
    for _ in 0..500 {
        if watcher.finished() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let verdict = watcher.stop().expect("a watcher that gave up says so");
    assert!(verdict.contains("could not be started again"), "{verdict}");
    assert!(
        verdict.contains(&screen.display().to_string()),
        "the verdict carries the screenshot path into the command's error: {verdict}"
    );
    let asked = server.received();
    assert!(
        asked.iter().any(|line| line.contains("send-key")),
        "the boot prompt is answered first: {asked:?}"
    );
    assert!(
        asked.iter().any(|line| line.contains("\"cont\"")),
        "a stopped guest is started again before it is given up on: {asked:?}"
    );
    assert!(
        asked.iter().any(|line| line.contains("\"quit\"")),
        "and then ended, so the build fails now: {asked:?}"
    );
}

#[test]
fn the_boot_key_stops_once_the_installer_is_writing() {
    // The signal has to distinguish "the firmware is still deciding", where
    // the disk is a couple of hundred kilobytes, from "setup is running",
    // where it is tens of megabytes within seconds. Pressing past that point
    // put an "are you sure you want to quit" dialog over a real install.
    let dir = Scratch::new("boot_key_disk");
    let disk = dir.join(crate::commands::build_image::BUILT_DISK);
    assert!(
        !installer_started(&disk, INSTALLER_WRITING_BYTES),
        "a disk that does not exist yet has not started"
    );
    std::fs::write(&disk, vec![0u8; 197_632]).expect("write");
    assert!(
        !installer_started(&disk, INSTALLER_WRITING_BYTES),
        "the firmware writes nothing, and this is what that looks like"
    );
    std::fs::write(&disk, vec![0u8; 96 * 1024 * 1024]).expect("write");
    assert!(installer_started(&disk, INSTALLER_WRITING_BYTES));
}
