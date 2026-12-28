use super::*;
use crate::test_support::ScratchDir;
use sunlit_core::user_state::{ScratchGuard, scratch_for_this_thread};

/// On macOS the lock is a file in the data folder.
fn scratch_data_folder(case: &str) -> (ScratchGuard, ScratchDir) {
    let dir = ScratchDir::new(case);
    (scratch_for_this_thread(dir.path()), dir)
}

#[test]
fn a_second_claim_on_a_held_name_finds_the_first_running() {
    let _data = scratch_data_folder("tray_second_claim");
    let name = format!("sunlit-earth-guard-test-{}", std::process::id());
    let InstanceCheck::Alone(guard) = acquire_single_instance(&name) else {
        panic!("nothing else holds a name made for this test");
    };
    assert!(!guard.held.is_empty());
    assert!(matches!(
        acquire_single_instance(&name),
        InstanceCheck::AlreadyRunning
    ));
}

#[test]
fn a_name_held_elsewhere_is_a_running_instance_whatever_the_legacy_name_says() {
    for legacy in [
        None,
        Some(Claim::Taken),
        Some(Claim::HeldElsewhere),
        Some(Claim::Failed),
    ] {
        assert_eq!(
            decide(Claim::HeldElsewhere, legacy),
            Decision::AlreadyRunning,
            "{legacy:?}"
        );
    }
}

#[test]
fn a_legacy_name_held_elsewhere_is_an_older_version() {
    for current in [Claim::Taken, Claim::Failed] {
        assert_eq!(
            decide(current, Some(Claim::HeldElsewhere)),
            Decision::OlderVersionRunning,
            "{current:?}"
        );
    }
}

#[test]
fn with_neither_name_held_elsewhere_the_run_is_alone() {
    for current in [Claim::Taken, Claim::Failed] {
        for legacy in [None, Some(Claim::Taken), Some(Claim::Failed)] {
            assert_eq!(
                decide(current, legacy),
                Decision::Alone,
                "{current:?} {legacy:?}"
            );
        }
    }
}

#[test]
fn a_legacy_name_held_only_for_another_probe_is_free_the_second_time() {
    let mut answers = [Claim::HeldElsewhere, Claim::Taken].into_iter();
    let mut slept = Vec::new();
    let found = probe_legacy(
        || answers.next().expect("two probes at most"),
        |d| slept.push(d),
    );
    assert_eq!(found, Claim::Taken);
    assert_eq!(slept, [LEGACY_RECHECK]);
}

#[test]
fn a_legacy_name_still_held_after_the_pause_is_an_older_version() {
    let mut probes = 0;
    let found = probe_legacy(
        || {
            probes += 1;
            Claim::HeldElsewhere
        },
        |_| {},
    );
    assert_eq!(found, Claim::HeldElsewhere);
    assert_eq!(probes, 2);
    assert_eq!(
        decide(Claim::Taken, Some(found)),
        Decision::OlderVersionRunning
    );
}

#[test]
fn a_legacy_name_that_is_free_is_asked_for_once() {
    for first in [Claim::Taken, Claim::Failed] {
        let mut probes = 0;
        let found = probe_legacy(
            || {
                probes += 1;
                first
            },
            |_| panic!("no pause without a held name"),
        );
        assert_eq!(found, first);
        assert_eq!(probes, 1);
    }
}

#[test]
fn a_tray_host_that_is_there_is_not_waited_for() {
    let mut slept = Duration::ZERO;
    let waited = wait_for(TRAY_HOST_WAIT, TRAY_HOST_POLL, || true, |d| slept += d);
    assert_eq!(waited, Some(Duration::ZERO));
    assert_eq!(slept, Duration::ZERO);
}

#[test]
fn a_tray_host_that_comes_ends_the_wait_when_it_comes() {
    let mut asked = 0;
    let mut slept = Duration::ZERO;
    let waited = wait_for(
        TRAY_HOST_WAIT,
        TRAY_HOST_POLL,
        || {
            asked += 1;
            asked > 3
        },
        |d| slept += d,
    );
    assert_eq!(waited, Some(slept));
    assert!(
        slept > Duration::ZERO && slept < TRAY_HOST_WAIT,
        "{slept:?}"
    );
}

#[test]
fn a_tray_host_that_never_comes_is_waited_for_exactly_the_limit() {
    let mut slept = Duration::ZERO;
    let waited = wait_for(TRAY_HOST_WAIT, TRAY_HOST_POLL, || false, |d| slept += d);
    assert_eq!(waited, None);
    assert_eq!(slept, TRAY_HOST_WAIT);
}

#[test]
fn icon_is_32x32() {
    let icon = create_icon();
    assert_eq!(icon.size().width, ICON_SIZE);
    assert_eq!(icon.size().height, ICON_SIZE);
}

/// The name comes from `--ipc-socket`, and Windows reads the backslash in
/// it as a namespace separator and refuses the mutex outright.
#[cfg(windows)]
#[test]
fn a_mutex_name_windows_refuses_leaves_the_app_running_alone() {
    assert!(matches!(
        acquire_single_instance(r"sunlit-earth-bad\name"),
        InstanceCheck::Alone(guard) if guard.held.is_empty()
    ));
}

/// On macOS the name has to be an absolute path. Everywhere else it is a
/// name in a namespace of its own and arrives unchanged.
#[test]
fn the_instance_lock_is_a_real_path_on_the_platform_that_makes_it_a_file() {
    let (_data, dir) = scratch_data_folder("tray_instance_lock");
    let name = instance_name("sunlit-earth-app");
    if cfg!(target_os = "macos") {
        let path = std::path::Path::new(&name);
        assert!(path.is_absolute(), "{name}");
        assert!(path.starts_with(dir.path()), "{name}");
        assert!(name.ends_with("instance-sunlit-earth-app.lock"), "{name}");
        assert!(
            path.parent().is_some_and(std::path::Path::is_dir),
            "the lock's directory has to exist for the create to work: {name}"
        );
    } else if cfg!(windows) {
        assert_eq!(name, "sunlit-earth-app");
    } else {
        assert!(name.starts_with("sunlit-earth-app-"), "{name}");
        assert_eq!(
            name,
            instance_name("sunlit-earth-app"),
            "stable for one user"
        );
    }
}

#[test]
fn the_tray_icon_is_a_disk_on_a_transparent_field() {
    // The length assertion above catches a bake at the wrong size; this
    // catches the other way a swap goes wrong, an all-zero or an
    // edge-to-edge buffer, which is a tray icon nobody can see either way.
    let alpha_at = |x: u32, y: u32| TRAY_RGBA[((y * ICON_SIZE + x) * 4 + 3) as usize];
    assert_eq!(alpha_at(ICON_SIZE / 2, ICON_SIZE / 2), 255);
    assert_eq!(alpha_at(0, ICON_SIZE - 1), 0);
}
