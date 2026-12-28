use super::*;

#[test]
fn the_windows_job_goes_through_the_scheduled_task() {
    // A process started over SSH cannot touch the interactive desktop, so
    // this indirection is the whole reason the task exists.
    assert!(launch_command(Target::Windows).contains("schtasks /run"));
    assert!(launch_command(Target::Windows).contains("sunlit-e2e-job"));
}

#[test]
fn the_linux_job_is_detached_from_the_ssh_session() {
    let command = launch_command(Target::Linux);
    assert!(command.contains("setsid"), "{command}");
    assert!(command.contains("</dev/null"), "{command}");
    assert!(command.trim_end().ends_with("echo started"), "{command}");
}

#[test]
fn the_job_file_matches_the_guests_shell() {
    assert_eq!(job_file(Target::Windows), "job.cmd");
    assert_eq!(job_file(Target::Linux), "job.sh");
    assert_eq!(job_destination(Target::Windows), r"C:\sunlit-e2e\job.cmd");
    assert_eq!(job_destination(Target::Linux), "/var/lib/sunlit-e2e/job.sh");
}

#[test]
fn the_exit_code_probe_is_quiet_when_the_file_is_not_there_yet() {
    let windows = exit_code_command(Target::Windows);
    assert!(windows.starts_with("if exist "), "{windows}");
    let linux = exit_code_command(Target::Linux);
    assert!(linux.contains("2>/dev/null"), "{linux}");
    assert!(linux.contains("|| true"), "{linux}");
}

/// The guest is asked for its whole log every poll, so what makes the
/// output readable is this deciding what is new. Printing a line twice is
/// the visible failure; printing nothing at all is the silent one.
#[test]
fn a_tail_prints_each_line_once_and_survives_a_restarted_job() {
    let mut tail = OutputTail::new();
    assert_eq!(tail.absorb(""), None);
    assert_eq!(tail.absorb("Compiling wgpu\n"), Some("Compiling wgpu\n"));
    assert_eq!(tail.absorb("Compiling wgpu\n"), None);
    assert_eq!(
        tail.absorb("Compiling wgpu\nCompiling slint\n"),
        Some("Compiling slint\n")
    );
    // The runner clears the results directory when a job starts, so a log
    // that got shorter is a new job rather than nothing to say.
    assert_eq!(tail.absorb("Compiling se\n"), Some("Compiling se\n"));
    assert_eq!(tail.absorb("Compiling se\n"), None);
}

/// The guest's log is decoded from the bytes that were there when the poll
/// read it, so a character the job was in the middle of writing arrives as
/// one replacement character and becomes itself on the next poll. Both
/// lengths change under a byte index kept from the poll before: a four-byte
/// character grows the log by a byte, which used to put the index inside a
/// character and panic seven minutes into a build, and a two- or three-byte
/// one leaves it the same length or shorter, which used to drop the rest of
/// the line in silence.
#[test]
fn a_character_caught_half_written_neither_panics_nor_swallows_the_line() {
    for (half, whole) in [
        ("Compiling \u{fffd}", "Compiling \u{1f389}"),
        ("Compiling \u{fffd}", "Compiling \u{20ac}b"),
        ("Compiling \u{fffd}", "Compiling \u{e9}b"),
    ] {
        let mut tail = OutputTail::new();
        let mut printed = String::new();
        if let Some(fresh) = tail.absorb(half) {
            printed.push_str(fresh);
        }
        if let Some(fresh) = tail.absorb(whole) {
            printed.push_str(fresh);
        }
        assert_eq!(printed, whole, "{whole:?}");
        assert_eq!(tail.absorb(whole), None, "{whole:?}");
    }
}

#[test]
fn the_log_probe_is_quiet_when_there_is_no_log_yet() {
    let windows = output_log_command(Target::Windows);
    assert!(windows.starts_with("if exist "), "{windows}");
    assert!(windows.contains("type "), "{windows}");
    let linux = output_log_command(Target::Linux);
    assert!(linux.contains("cat "), "{linux}");
    assert!(linux.contains("|| true"), "{linux}");
    for target in Target::ALL {
        assert!(
            output_log_command(target).contains("output.log"),
            "{target}"
        );
    }
}

#[test]
fn an_absent_exit_code_reads_as_still_running() {
    assert_eq!(parse_exit_code(""), Ok(None));
    assert_eq!(parse_exit_code("   \n"), Ok(None));
}

#[test]
fn an_exit_code_is_read_from_the_first_line() {
    assert_eq!(parse_exit_code("0\n"), Ok(Some(0)));
    assert_eq!(parse_exit_code("101\r\n"), Ok(Some(101)));
    assert_eq!(parse_exit_code(" 3 \nextra\n"), Ok(Some(3)));
}

#[test]
fn a_broken_exit_code_is_an_error_rather_than_a_pass() {
    let err = parse_exit_code("Access is denied.").unwrap_err();
    assert!(err.contains("unreadable exit code"), "{err}");
    assert!(parse_exit_code("0x1").is_err());
}

#[test]
fn the_session_probe_looks_for_the_marker_the_image_writes() {
    for target in Target::ALL {
        assert!(
            session_ready_command(target).contains(SESSION_READY_MARKER),
            "{target}"
        );
        assert!(session_ready_command(target).contains("ready"), "{target}");
    }
}

use crate::provider::target::ProviderKind;
use crate::runner::CommandOutput;
use crate::runner::fake::FakeRunner;
use crate::store::state::StartReason;

/// A provider whose guest answers whatever the runner's table says and
/// whose death verdict is fixed. Only what the waits consult is real;
/// everything a wait has no business calling is unreachable.
struct FakeProvider<'a> {
    runner: &'a FakeRunner,
    defunct: Option<String>,
}

impl crate::provider::Provider for FakeProvider<'_> {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Qemu
    }
    fn create_from_golden(
        &self,
        _: crate::provider::target::Image,
        _: StartReason,
    ) -> Result<RunState, String> {
        unreachable!("the waits create nothing")
    }
    fn start(&self, _: &mut RunState) -> Result<(), String> {
        unreachable!("the waits start nothing")
    }
    fn destroy(&self, _: &RunState) -> Result<crate::provider::Stopped, String> {
        unreachable!("the waits destroy nothing")
    }
    fn stop(&self, _: &RunState) -> Result<crate::provider::Stopped, String> {
        unreachable!("the waits stop nothing")
    }
    fn is_running(&self, _: &RunState) -> bool {
        self.defunct.is_none()
    }
    fn defunct(&self, _: &RunState) -> Option<String> {
        self.defunct.clone()
    }
    fn view(&self, _: &RunState) -> Result<String, String> {
        unreachable!("the waits view nothing")
    }
    fn ssh_target(&self, state: &RunState) -> crate::guest::ssh::SshTarget {
        crate::guest::ssh::SshTarget::from_state(state, "/srv/vm/ssh/id_ed25519")
    }
    fn runner(&self) -> &dyn crate::runner::Runner {
        self.runner
    }
}

fn state() -> RunState {
    let mut state = RunState::new(
        crate::provider::target::Image::Linux,
        ProviderKind::Qemu,
        std::path::PathBuf::from("/srv/vm/run/linux/overlay.qcow2"),
        StartReason::Run,
        0,
    );
    state.ssh_host = "127.0.0.1".to_owned();
    state.ssh_port = 2222;
    state.ssh_user = "tester".to_owned();
    state
}

#[test]
fn a_dead_guest_ends_the_session_wait_with_the_providers_reason() {
    // Refused, which is what a dead guest's forwarded port answers with.
    // The timeout is short only so that a regression fails in seconds
    // instead of hanging; the death verdict must win long before it.
    let runner = FakeRunner::new().on(
        SESSION_READY_MARKER,
        CommandOutput::failed(255, "Connection refused"),
    );
    let provider = FakeProvider {
        runner: &runner,
        defunct: Some("qemu has exited: port taken".to_owned()),
    };
    let err = wait_for_session(
        &provider,
        &state(),
        Target::Linux,
        Duration::from_millis(200),
    )
    .unwrap_err();
    assert!(err.contains("stopped before its desktop session"), "{err}");
    assert!(err.contains("qemu has exited: port taken"), "{err}");
}

#[test]
fn a_windows_guest_that_never_logs_on_names_an_expired_password() {
    let runner = FakeRunner::new()
        .on(SESSION_READY_MARKER, CommandOutput::ok(""))
        .on(
            "-EncodedCommand",
            CommandOutput::ok("SUNLIT_PASSWORD_EXPIRED\n"),
        );
    let provider = FakeProvider {
        runner: &runner,
        defunct: None,
    };
    let err = wait_for_session(
        &provider,
        &state(),
        Target::Windows,
        Duration::from_millis(1),
    )
    .unwrap_err();
    assert!(err.contains("autologon did not complete"), "{err}");
    assert!(err.contains("expired password"), "{err}");
}

#[test]
fn a_guest_that_never_logs_on_for_another_reason_says_no_more() {
    let runner = FakeRunner::new()
        .on(SESSION_READY_MARKER, CommandOutput::ok(""))
        .on("-EncodedCommand", CommandOutput::ok(""));
    let provider = FakeProvider {
        runner: &runner,
        defunct: None,
    };
    let err = wait_for_session(
        &provider,
        &state(),
        Target::Windows,
        Duration::from_millis(1),
    )
    .unwrap_err();
    assert!(err.contains("autologon did not complete"), "{err}");
    assert!(!err.contains("expired password"), "{err}");
}

#[test]
fn the_password_probe_asks_about_the_guests_own_account() {
    let script = password_expiry_script("tester");
    assert!(script.contains("Get-LocalUser -Name 'tester'"), "{script}");
    assert!(script.contains(PASSWORD_EXPIRED_MARKER), "{script}");
}

#[test]
fn a_session_that_answers_outranks_a_stale_death_verdict() {
    // The probe settles it: a guest that answered is alive whatever the
    // process table said a poll ago.
    let runner = FakeRunner::new().on(
        SESSION_READY_MARKER,
        CommandOutput::ok("SUNLIT_SESSION_READY\n"),
    );
    let provider = FakeProvider {
        runner: &runner,
        defunct: Some("a stale verdict".to_owned()),
    };
    wait_for_session(
        &provider,
        &state(),
        Target::Linux,
        Duration::from_millis(200),
    )
    .expect("the marker answers");
}

#[test]
fn a_dead_guest_ends_the_job_wait_rather_than_the_timeout() {
    // An empty exit-code file reads as "still running", which is exactly
    // the answer a dead guest would leave in place forever.
    let runner = FakeRunner::new().on("exit_code.txt", CommandOutput::ok(""));
    let provider = FakeProvider {
        runner: &runner,
        defunct: Some("qemu has exited".to_owned()),
    };
    let err = wait_for_exit_code(
        &provider,
        &state(),
        Target::Linux,
        Duration::from_millis(200),
        None,
    )
    .unwrap_err();
    assert!(err.contains("stopped while the job was running"), "{err}");
    assert!(err.contains("qemu has exited"), "{err}");
}

#[test]
fn an_exit_code_outranks_a_stale_death_verdict() {
    let runner = FakeRunner::new().on("exit_code.txt", CommandOutput::ok("0\n"));
    let provider = FakeProvider {
        runner: &runner,
        defunct: Some("a stale verdict".to_owned()),
    };
    assert_eq!(
        wait_for_exit_code(
            &provider,
            &state(),
            Target::Linux,
            Duration::from_millis(200),
            None
        ),
        Ok(0)
    );
}

/// A poll reads the log and then asks for the exit code, and those are two
/// round trips: a job that ends between them wrote its last lines after the
/// read. Without a read after the answer, that is the tail of a
/// forty-minute build lost from the console, which is where the docs send a
/// person to watch one.
#[test]
fn the_last_of_the_output_survives_a_job_that_ends_mid_poll() {
    let runner = FakeRunner::new()
        .on_each(
            "output.log",
            [
                CommandOutput::ok("Compiling sunlit-core\n"),
                CommandOutput::ok("Compiling sunlit-core\nFinished in 63s\n"),
            ],
        )
        .on("exit_code.txt", CommandOutput::ok("0\n"));
    let provider = FakeProvider {
        runner: &runner,
        defunct: None,
    };
    let mut tail = OutputTail::new();
    assert_eq!(
        wait_for_exit_code(
            &provider,
            &state(),
            Target::Linux,
            Duration::from_millis(200),
            Some(&mut tail),
        ),
        Ok(0)
    );
    // Nothing of the whole log is still owed, and nothing was printed
    // twice: the tail counts what it has printed against what it is given.
    assert_eq!(
        tail.absorb("Compiling sunlit-core\nFinished in 63s\n"),
        None
    );
}
