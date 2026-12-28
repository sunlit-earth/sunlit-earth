use super::*;
use crate::session::fake;
use crate::store::Store;

#[test]
fn an_interactive_shell_inherits_stdin_and_a_remote_command_does_not_change_that() {
    // `stream` gives a child a closed stdin unless the command says
    // otherwise, which is right for every orchestration step and wrong for
    // the one command whose purpose is to hand over the terminal.
    let reachable = crate::guest::ssh::SshTarget {
        user: "tester".to_owned(),
        host: "127.0.0.1".to_owned(),
        port: 2222,
        key: std::path::PathBuf::from("/srv/vm/ssh/id_ed25519"),
    };
    let shell = crate::guest::ssh::ssh_command(&reachable, None).interactive();
    assert!(
        shell.interactive,
        "a shell nobody can type into is not a shell"
    );
    // Every other ssh invocation stays non-interactive on purpose.
    let probe = crate::guest::ssh::ssh_command(&reachable, Some("echo hi"));
    assert!(!probe.interactive);
}

/// The smoke test proves the guest contract, and what there is to prove
/// differs: a desktop image has a session for a job to reach, a builder has
/// a compiler. Asking the wrong question prints a command that is not there,
/// which reads as a broken image rather than a wrong script.
#[test]
fn the_smoke_job_asks_each_image_about_what_it_has() {
    let desktop = smoke_script(Image::Linux);
    assert!(desktop.contains("xdpyinfo"), "{desktop}");
    assert!(!desktop.contains("cargo"), "{desktop}");

    let builder = smoke_script(Image::LinuxBuilder);
    assert!(builder.contains(".cargo/bin/cargo"), "{builder}");
    assert!(!builder.contains("xdpyinfo"), "{builder}");

    // Both builders, not only the one whose script had a question in it
    // already: a Windows builder with no toolchain is the same broken image
    // as a Linux one, and the smoke test is where that shows.
    let windows = smoke_script(Image::WindowsBuilder);
    assert!(windows.contains(r"\.cargo\bin\cargo.exe"), "{windows}");
    assert!(windows.contains("exit /b 1"), "{windows}");
    assert!(!smoke_script(Image::Windows).contains("cargo"));

    for image in Image::ALL {
        assert_eq!(
            smoke_script(image).contains("cargo"),
            image.is_builder(),
            "{image}"
        );
    }

    for image in Image::ALL {
        let script = smoke_script(image);
        assert!(script.contains("smoke.txt"), "{image}");
        if image.target() == Target::Windows {
            assert!(script.contains("\r\n"), "{image}");
        } else {
            assert!(!script.contains('\r'), "{image}");
        }
    }
}

/// Decision 5. The refusal quotes the reason rather than hiding behind
/// "unsupported", because the reason is the same one that keeps a compiler
/// out of these images and it is worth reading twice.
#[test]
fn stopping_a_guest_the_suite_runs_in_is_refused_by_naming_the_pristine_overlay() {
    for image in Image::ALL.into_iter().filter(|image| !image.is_builder()) {
        let text = persistence_refusal(image);
        assert!(text.contains("pristine overlay"), "{text}");
        assert!(
            text.contains(&format!("cargo xtask vm down {image}")),
            "{text}"
        );
        // And it says where the two commands do apply, so the reader is not
        // left thinking they do not exist.
        assert!(text.contains("The builders are what"), "{text}");
        assert!(text.contains("build directory"), "{text}");
    }
}

/// What a stop keeps matters as much as what it frees: the overlay is
/// gigabytes, and the command that reclaims it is the one thing a person who
/// never runs it will wish they had been told.
#[test]
fn a_stop_says_what_it_kept_what_it_freed_and_what_reclaims_it() {
    let line = stopped_line(
        Image::WindowsBuilder,
        "sunlit-e2e-windows-builder",
        provider::Stopped::ShutDown,
        Some(6 * 1024 * 1024 * 1024),
    );
    assert!(line.contains("is stopped"), "{line}");
    assert!(line.contains("6.0 GiB"), "{line}");
    assert!(
        line.contains("cargo xtask vm start windows-builder"),
        "{line}"
    );
    assert!(
        line.contains("cargo xtask vm down windows-builder"),
        "{line}"
    );
    assert_eq!(line.lines().count(), 1, "{line}");

    // A guest that had already gone away is recorded as stopped anyway, so
    // the next command resumes rather than clears, and the line does not
    // claim a stop that did not happen.
    let gone = stopped_line(
        Image::LinuxBuilder,
        "sunlit-e2e-linux-builder",
        provider::Stopped::WasNotRunning,
        None,
    );
    assert!(gone.contains("was not running"), "{gone}");

    // A guest that had to be killed kept its overlay too, and the cost of
    // that overlay is the sentence a clean stop does not carry: whoever
    // resumes it meets a repair pass, and this is where they hear about it.
    let killed = stopped_line(
        Image::WindowsBuilder,
        "sunlit-e2e-windows-builder",
        provider::Stopped::Killed,
        Some(6 * 1024 * 1024 * 1024),
    );
    assert!(killed.contains("was killed"), "{killed}");
    assert!(killed.contains("repair pass"), "{killed}");
    assert!(killed.contains("6.0 GiB"), "{killed}");
    assert!(
        killed.contains("cargo xtask vm start windows-builder"),
        "{killed}"
    );
    assert_eq!(killed.lines().count(), 1, "{killed}");
}

/// The two guests `is_running` cannot tell apart want opposite advice, and
/// the record is the only thing that says which is which.
#[test]
fn a_stopped_guest_is_offered_a_resume_and_a_crashed_one_a_teardown() {
    let store = Store::new("/srv/vm");
    let mut state = fake::state(&store, Image::WindowsBuilder, StartReason::Suite);
    let crashed = not_running_hint(Image::WindowsBuilder, &state);
    assert!(
        crashed.contains("cargo xtask vm down windows-builder"),
        "{crashed}"
    );
    assert!(!crashed.contains("vm start"), "{crashed}");

    state.stopped = true;
    let stopped = not_running_hint(Image::WindowsBuilder, &state);
    assert!(
        stopped.contains("cargo xtask vm start windows-builder"),
        "{stopped}"
    );
    assert!(!stopped.contains("vm down"), "{stopped}");
}

/// A builder is not a guest the suite runs in, and on this host the suite is
/// compiled in that very image: staging into it would mean a build whose
/// stopped guest the same command then discards.
#[test]
fn a_boot_stages_binaries_into_the_guests_the_suite_runs_in_and_no_others() {
    for image in Image::ALL {
        assert_eq!(stages_binaries(image), !image.is_builder(), "{image}");
    }
}
