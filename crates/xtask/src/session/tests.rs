use super::*;
use crate::store::manifest::eval_state;
use crate::util::SECS_PER_DAY;

#[test]
fn the_expiry_help_explains_the_symptom_and_both_ways_out() {
    let text = expired_help(Image::Windows, eval_state(0, 95 * SECS_PER_DAY));
    assert!(text.contains("expired"), "{text}");
    assert!(text.contains("once an hour"), "{text}");
    assert!(
        text.contains("cargo xtask vm build-image windows"),
        "{text}"
    );
    assert!(text.contains("--allow-expired-image"), "{text}");
}

#[test]
fn a_running_image_build_is_not_cleared_away_to_make_room() {
    let running = may_clear(Image::Windows, StartReason::Build, true).unwrap_err();
    assert!(running.contains("image build is running"), "{running}");
    assert!(running.contains("vm down windows"), "{running}");
    // The refusal is about the reason rather than about the image, so it
    // names the image it was asked about and not the one builds usually
    // happen on.
    let linux = may_clear(Image::Linux, StartReason::Build, true).unwrap_err();
    assert!(linux.contains("vm down linux"), "{linux}");
    assert!(!linux.contains("windows"), "{linux}");
    // A crashed build is exactly what clearing is for, and every other
    // guest holds nothing worth keeping.
    assert!(may_clear(Image::Windows, StartReason::Build, false).is_ok());
    for reason in [StartReason::Run, StartReason::Keep, StartReason::Up] {
        for image in Image::ALL {
            assert!(may_clear(image, reason, true).is_ok(), "{reason:?}");
            assert!(may_clear(image, reason, false).is_ok(), "{reason:?}");
        }
    }
}

#[test]
fn being_told_to_end_a_build_says_what_that_ends() {
    // The one-VM-at-a-time refusal points at `vm down <other>`, and for a
    // build that command costs an install rather than a boot. The clause
    // itself lives on the reason, because the teardown that stops a guest
    // has to say the same thing.
    let build = StartReason::Build
        .cost_of_ending()
        .expect("ending a build costs something");
    assert!(build.contains("ends the image build"), "{build}");
    assert!(build.contains("over from the media"), "{build}");
    for reason in [StartReason::Run, StartReason::Keep, StartReason::Up] {
        assert_eq!(reason.cost_of_ending(), None, "{reason:?}");
    }
}

/// A guest kept after a release build is not a release build in progress,
/// and the difference is not cosmetic: `StartReason::Dist` carries a cost of
/// ending, so the `vm down` the closing text has just recommended would warn
/// about ending a build that finished minutes ago.
#[test]
fn a_guest_kept_after_its_work_is_no_longer_named_as_that_work() {
    assert_eq!(reason_when_kept(StartReason::Run), StartReason::Keep);
    assert_eq!(reason_when_kept(StartReason::Dist), StartReason::Keep);
    assert!(
        reason_when_kept(StartReason::Dist)
            .cost_of_ending()
            .is_none()
    );
    // An image build never reaches a hand-over, and an interactive guest is
    // already what it says it is.
    assert_eq!(reason_when_kept(StartReason::Build), StartReason::Build);
    assert_eq!(reason_when_kept(StartReason::Up), StartReason::Up);
    assert_eq!(reason_when_kept(StartReason::Keep), StartReason::Keep);
}

/// The line a boot prints between SSH and the job is about a session the
/// Linux builder has none of: it writes its readiness marker from a oneshot
/// unit at boot, so a wait that returns instantly there is the image working
/// rather than a desktop that failed to appear. The Windows builder is the
/// other way round, and the seconds it spends here are a real logon.
#[test]
fn only_an_image_with_a_desktop_is_said_to_be_waiting_for_one() {
    for image in Image::ALL {
        let waiting = readiness_wait_line(image);
        let ready = readiness_ready_line(image, Duration::from_secs(6));
        assert_eq!(waiting.contains("desktop"), image.has_desktop(), "{image}");
        assert_eq!(ready.contains("desktop"), image.has_desktop(), "{image}");
        assert!(ready.contains("after 6s"), "{image}: {ready}");
    }
    assert_eq!(
        readiness_wait_line(Image::WindowsBuilder),
        "waiting for the desktop session"
    );
    assert_eq!(
        readiness_wait_line(Image::LinuxBuilder),
        "waiting for the guest to be ready for a job"
    );
}

/// The whole difference between a boot and a resume, on the path where it
/// matters most. A boot's failure tears its guest down because it made the
/// overlay; a resume was called to keep one, and the failure it is most
/// likely to hit is a guest running a repair pass after decision 2's kill,
/// which is the moment the build directory is worth the most and the moment
/// this used to delete it.
#[test]
fn a_resume_that_fails_keeps_the_overlay_and_the_record() {
    let store = fake::store("failed_resume_keeps_the_overlay");
    let image = Image::WindowsBuilder;
    let mut state = fake::state(&store, image, StartReason::Up);
    // What a resume starts from: a record that said stopped, cleared on the
    // way in by `resume` itself, and an overlay with a build directory in it.
    state.stopped = false;
    std::fs::write(&state.overlay, b"a cargo build directory").expect("the overlay");
    write_state(&store, image, &state).expect("the record");

    let mut session = Session {
        // Not running: the resume failed before the guest existed.
        provider: Box::new(fake::Undestroyable(false)),
        state,
        image,
    };
    let text = after_failed_resume(&mut session, &store);

    assert!(session.state.overlay.is_file(), "{text}");
    let recorded = load_state(&store, image).expect("the record is still there");
    assert!(recorded.stopped, "{recorded:?}");
    assert!(
        text.contains("cargo xtask vm start windows-builder"),
        "{text}"
    );
    assert!(
        text.contains("cargo xtask vm down windows-builder"),
        "{text}"
    );
}

/// The other half: a guest that is up and not answering is left up. Powering
/// it off would start whatever it is doing over, and the record already says
/// what is true, so the only thing this owes is a way to look at it and two
/// ways out that differ in what they cost.
#[test]
fn a_resume_that_fails_with_the_guest_up_leaves_it_up_and_says_so() {
    let store = fake::store("failed_resume_leaves_it_up");
    let image = Image::WindowsBuilder;
    let mut state = fake::state(&store, image, StartReason::Up);
    state.stopped = false;
    std::fs::write(&state.overlay, b"a cargo build directory").expect("the overlay");
    write_state(&store, image, &state).expect("the record");

    let mut session = Session {
        provider: Box::new(fake::Undestroyable(true)),
        state,
        image,
    };
    let text = after_failed_resume(&mut session, &store);

    assert!(session.state.overlay.is_file(), "{text}");
    assert!(text.contains("it is still running"), "{text}");
    // The record is left alone, because a running guest is what it says.
    let recorded = load_state(&store, image).expect("the record is still there");
    assert!(!recorded.stopped, "{recorded:?}");
    assert!(
        text.contains("cargo xtask vm ssh windows-builder"),
        "{text}"
    );
    assert!(
        text.contains("cargo xtask vm stop windows-builder"),
        "{text}"
    );
    assert!(
        text.contains("cargo xtask vm down windows-builder"),
        "{text}"
    );
}

/// Neither message may read like a teardown: what a person does after a
/// failed resume depends entirely on believing the overlay is still there.
#[test]
fn neither_failed_resume_message_says_anything_was_destroyed() {
    for image in Image::ALL.into_iter().filter(|image| image.is_builder()) {
        for text in [
            resume_left_running(image, "sunlit-e2e-x"),
            resume_left_stopped(image, "sunlit-e2e-x"),
        ] {
            assert!(!text.contains("was destroyed"), "{text}");
            assert!(text.contains("untouched"), "{text}");
            assert!(
                text.contains(&format!("cargo xtask vm down {image}")),
                "{text}"
            );
        }
    }
}

/// A run kept after its work failed is as finished as one kept after its
/// work passed, so its record has to say so: `StartReason::Dist` carries a
/// cost of ending, and the `vm down` this very message recommends would
/// warn about ending a build that stopped when the failure did.
#[test]
fn a_guest_kept_after_a_failure_is_no_longer_recorded_as_the_work_that_failed() {
    let store = fake::store("kept_after_failure");
    let mut session = Session {
        provider: Box::new(fake::Fake),
        state: fake::state(&store, Image::LinuxBuilder, StartReason::Dist),
        image: Image::LinuxBuilder,
    };
    write_state(&store, session.image, &session.state).expect("write the record");

    let text = after_failure(&mut session, &store, true);
    assert!(text.contains("still running"), "{text}");

    let recorded = load_state(&store, session.image).expect("the record is still there");
    assert_eq!(recorded.reason, StartReason::Keep);
    assert_eq!(recorded.reason.cost_of_ending(), None);
}

/// What a teardown removes is the guest's own run state and nothing else:
/// the record, the overlay, and the scratch the job script was written into.
/// The last of those is why a green run used to leave run state behind under
/// an image with nothing running.
#[test]
fn a_teardown_removes_the_run_state_it_wrote_and_leaves_the_rest() {
    let store = fake::store("tear_down_run_state");
    let image = Image::LinuxBuilder;
    let state = fake::state(&store, image, StartReason::Dist);
    let session = Session {
        provider: Box::new(fake::Fake),
        state: state.clone(),
        image,
    };

    assert_eq!(
        run_state_paths(&store, image, &state),
        [
            store.state_file(image),
            state.overlay.clone(),
            store.job_scratch(image),
            store.handover_scratch(image),
            store.firmware_vars(image),
        ]
    );

    write_state(&store, image, &state).expect("write the record");
    std::fs::write(&state.overlay, b"overlay").expect("write the overlay");
    std::fs::create_dir_all(store.job_scratch(image)).expect("the job scratch");
    std::fs::write(store.job_scratch(image).join("job.sh"), b"echo hi").expect("the script");
    // Written by staging in every Windows guest and by every QEMU boot
    // respectively, so a run that leaves either behind leaves run state
    // under an image with nothing running.
    std::fs::create_dir_all(store.handover_scratch(image)).expect("the handover scratch");
    std::fs::write(
        store.handover_scratch(image).join("run-app.cmd"),
        b"@echo off",
    )
    .expect("the launcher");
    std::fs::write(store.firmware_vars(image), b"vars").expect("the firmware variables");
    std::fs::write(store.vm_log(image), b"qemu").expect("the log");
    // The bundle a release build assembles is in the run directory too, and
    // it is the one thing there that outlives the guest it was staged into:
    // `dist` writes the final record into it and archives it after the
    // verification boot is over. It was on the list above once, and the
    // teardown then deleted the bundle that boot had just proved.
    std::fs::create_dir_all(store.bundle_scratch(image)).expect("the bundle scratch");
    std::fs::write(store.bundle_scratch(image).join("sunlit-earth"), b"elf")
        .expect("the bundled binary");

    session.tear_down(&store).expect("the teardown");

    assert!(!store.state_file(image).exists());
    assert!(!state.overlay.exists());
    assert!(!store.job_scratch(image).exists());
    assert!(!store.handover_scratch(image).exists());
    assert!(!store.firmware_vars(image).exists());
    // The log is what a failed boot's message quotes and names, so a
    // teardown is not what removes it.
    assert!(store.vm_log(image).is_file());
    assert!(store.bundle_scratch(image).is_dir());
    // What removes the bundle is `dist` itself, and what sweeps one a run
    // died in the middle of is `vm down`, which takes the run directory
    // whole rather than reading this list.
    assert!(
        store
            .bundle_scratch(image)
            .starts_with(store.run_dir(image))
    );
}

/// Decision 1, in both directions. What the one-VM rule protects is a host
/// oversubscribed by two guests each sized for the whole of it, and a
/// builder beside a guest under test is not that pair: it is the compiler
/// beside the thing it compiles for, which is what a Windows host has always
/// had in WSL.
#[test]
fn a_builder_may_run_beside_a_guest_under_test_and_two_desktop_guests_may_not() {
    for target in Target::ALL {
        let desktop = Image::desktop(target);
        let builder = Image::builder(target);
        assert!(may_run_beside(desktop, builder), "{target}");
        assert!(may_run_beside(builder, desktop), "{target}");
    }
    // Across targets too: what the exemption is about is what the guest is
    // for, not which operating system is in it.
    assert!(may_run_beside(Image::Linux, Image::WindowsBuilder));
    assert!(may_run_beside(Image::WindowsBuilder, Image::LinuxBuilder));
    // And the pair the rule was written about stays refused.
    assert!(!may_run_beside(Image::Windows, Image::Linux));
    assert!(!may_run_beside(Image::Linux, Image::Windows));
}

/// The exemption comes with the number, because what makes two guests fine
/// is this host's memory rather than a principle, and a smaller host is the
/// case that breaks.
#[test]
fn a_boot_beside_another_guest_names_it_and_what_the_two_hold() {
    let line = beside_line(Image::Windows, Image::WindowsBuilder);
    assert!(line.contains("sunlit-e2e-windows-builder"), "{line}");
    let total = u64::from(crate::provider::resources_for(Image::Windows).0)
        + u64::from(crate::provider::resources_for(Image::WindowsBuilder).0);
    assert!(
        line.contains(&util::format_bytes(total * 1024 * 1024)),
        "{line}"
    );
    // One line, because that is the whole output budget decision 9 gives it.
    assert_eq!(line.lines().count(), 1, "{line}");
}

/// A stopped builder is a build directory somebody kept, and `vm up` and
/// `dist` both want a pristine overlay: they take it, and the line says what
/// went with it rather than calling it a leftover.
#[test]
fn a_boot_that_discards_a_stopped_builder_says_so_rather_than_calling_it_a_leftover() {
    let store = Store::new("/srv/vm");
    let mut state = fake::state(&store, Image::WindowsBuilder, StartReason::Suite);
    let crashed = clearing_line(Image::WindowsBuilder, &state);
    assert!(
        crashed.contains("left behind by an earlier run"),
        "{crashed}"
    );

    state.stopped = true;
    let stopped = clearing_line(Image::WindowsBuilder, &state);
    assert!(stopped.contains("build directory"), "{stopped}");
    assert!(
        stopped.contains("cargo xtask vm start windows-builder"),
        "{stopped}"
    );
    assert_eq!(stopped.lines().count(), 1, "{stopped}");
}

#[test]
fn a_detached_layer_is_refused_by_naming_the_rebuild_of_the_layer() {
    let text = detached_help(
        Image::WindowsBuilder,
        "the windows image was rebuilt: golden.vhdx is crc32:1 now and this \
         layer was built over crc32:2",
    );
    // The layer, not its parent: rebuilding the parent is what caused this.
    assert!(
        text.contains("cargo xtask vm build-image windows-builder"),
        "{text}"
    );
    assert!(text.contains("was rebuilt"), "{text}");
    // The reason a disk whose own checksum matches is unusable anyway.
    assert!(text.contains("only what its own build changed"), "{text}");
}
