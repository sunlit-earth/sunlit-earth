use super::*;

fn paths(target: Target) -> GuestPaths {
    paths_with_textures(target, true)
}

fn paths_with_textures(target: Target, textures: bool) -> GuestPaths {
    artifacts::guest_paths(
        target,
        if target == Target::Windows {
            "sunlit-earth.exe"
        } else {
            "sunlit-earth"
        },
        if target == Target::Windows {
            "e2e-1a2b.exe"
        } else {
            "e2e-1a2b"
        },
        textures,
    )
}

#[test]
fn the_host_target_is_not_a_guest() {
    assert_eq!(Where::Host.guest(), None);
    assert_eq!(Where::Linux.guest(), Some(Target::Linux));
    assert_eq!(Where::Windows.guest(), Some(Target::Windows));
}

use crate::provider::desktop::{Desktop, SessionType};

fn asked(
    desktop: Option<Desktop>,
    session_type: Option<SessionType>,
    screens: u16,
) -> vm::BootRequest {
    vm::BootRequest {
        desktop,
        session_type,
        screens,
    }
}

#[test]
fn a_host_run_refuses_a_session_type_rather_than_ignoring_it() {
    let runner = crate::runner::fake::FakeRunner::new();
    for session_type in SessionType::ALL {
        let refusal = run(
            &runner,
            Where::Host,
            false,
            false,
            asked(None, Some(session_type), 1),
        )
        .expect_err("a host run cannot choose a session type");
        assert!(refusal.contains("--session-type"), "{refusal}");
    }
    assert!(runner.calls().is_empty(), "{:?}", runner.calls());
}

/// The session pairs the image has no session for, and the Wayland layout
/// nothing can place, are refused before the build rather than after it.
#[test]
fn a_guest_run_refuses_a_session_it_cannot_boot_before_it_builds_anything() {
    let runner = crate::runner::fake::FakeRunner::new();
    let wayland = Some(SessionType::Wayland);
    for request in [
        asked(Some(Desktop::Xfce), wayland, 1),
        asked(Some(Desktop::Cinnamon), wayland, 1),
        asked(Some(Desktop::Kde), wayland, 2),
        asked(None, wayland, 2),
    ] {
        let refusal = run(&runner, Where::Linux, false, false, request)
            .expect_err("not a session this guest can boot");
        assert!(refusal.contains("--session-type"), "{refusal}");
    }
    let refusal = run(
        &runner,
        Where::Windows,
        false,
        false,
        asked(None, wayland, 1),
    )
    .expect_err("the Windows guest has one session");
    assert!(refusal.contains("--session-type wayland"), "{refusal}");
    assert!(
        runner.calls().is_empty(),
        "the refusal built something first: {:?}",
        runner.calls()
    );
}

/// `--desktop` chooses a session in a guest, and a host run has no session
/// to choose: the one it uses is the one the developer is sitting in.
///
/// The refusal comes before anything runs, which is the half worth pinning:
/// a run that took the flag, ignored it, and then replaced the developer's
/// wallpaper would have obeyed neither reading of the command line.
#[test]
fn a_host_run_refuses_a_desktop_rather_than_ignoring_it() {
    let runner = crate::runner::fake::FakeRunner::new();
    for desktop in Desktop::ALL {
        let refusal = run(
            &runner,
            Where::Host,
            false,
            false,
            asked(Some(desktop), None, 1),
        )
        .expect_err("a host run cannot choose a desktop");
        assert!(refusal.contains("--desktop"), "{refusal}");
        assert!(refusal.contains("Linux guest"), "{refusal}");
    }
    assert!(
        runner.calls().is_empty(),
        "the refusal ran something first: {:?}",
        runner.calls()
    );
}

/// And the same for the screens, for the same reason: a host run cannot
/// give the developer's desk another monitor, so taking the flag and
/// ignoring it would be a run whose results are about a layout nobody has.
#[test]
fn a_host_run_refuses_extra_screens_rather_than_ignoring_them() {
    let runner = crate::runner::fake::FakeRunner::new();
    let refusal = run(&runner, Where::Host, false, false, asked(None, None, 2))
        .expect_err("a host run cannot be given screens");
    assert!(refusal.contains("--screens"), "{refusal}");
    assert!(
        runner.calls().is_empty(),
        "the refusal ran something first: {:?}",
        runner.calls()
    );
}

/// Zero is not "no flag", it is a guest with nothing to look at, and every
/// guest refuses it. A host run took it silently, because the branch asked
/// whether more than one screen had been requested rather than whether the
/// number was one this run can give.
#[test]
fn a_host_run_refuses_no_screens_as_readily_as_two() {
    let runner = crate::runner::fake::FakeRunner::new();
    let refusal = run(&runner, Where::Host, false, false, asked(None, None, 0))
        .expect_err("a run cannot be given no screen at all");
    assert!(refusal.contains("--screens"), "{refusal}");
    assert!(runner.calls().is_empty(), "{:?}", runner.calls());
}

/// A usage error is worth little if it arrives after the build it was going
/// to waste. This asks the Windows guest for a second screen, which its
/// adapter cannot have, and the answer comes before the store is opened.
#[test]
fn a_guest_run_refuses_an_impossible_screen_count_before_it_builds_anything() {
    let runner = crate::runner::fake::FakeRunner::new();
    let refusal = run(&runner, Where::Windows, false, false, asked(None, None, 2))
        .expect_err("the Windows guest has one head");
    assert!(refusal.contains("--screens 2"), "{refusal}");
    assert!(
        runner.calls().is_empty(),
        "the refusal built something first: {:?}",
        runner.calls()
    );
}

#[test]
fn the_linux_guest_gets_at_least_as_much_time_as_the_windows_one() {
    // The Linux guest runs the two cases the Windows one gates itself out
    // of, so the suite's own budget is the larger of the two there.
    assert!(job_timeout(Target::Linux) >= job_timeout(Target::Windows));
    assert!(job_timeout(Target::Windows) >= Duration::from_mins(10));
}

#[test]
fn a_forced_setter_on_the_host_reaches_the_suite_and_a_blank_one_does_not() {
    for target in [Target::Linux, Target::Windows] {
        let plain = job_script(target, &paths(target));
        let forced = forward(target, &plain, |name| {
            (name == "SUNLIT_EARTH_WALLPAPER_SETTER").then(|| "swaybg".to_owned())
        });
        let harness = forced.find("--ignored").expect("the harness line");
        let set = forced
            .find("SUNLIT_EARTH_WALLPAPER_SETTER=")
            .unwrap_or_else(|| panic!("{forced}"));
        assert!(set < harness, "set after the suite starts: {forced}");
        assert!(forced.contains("swaybg"), "{forced}");
        assert_eq!(forward(target, &plain, |_| Some("  ".to_owned())), plain);
        assert_eq!(forward(target, &plain, |_| None), plain);
    }
}

#[test]
fn the_linux_job_points_the_harness_at_the_copied_binary() {
    let script = job_script(Target::Linux, &paths(Target::Linux));
    // Absolute, so the paths do not depend on the working directory the
    // guest's job runner happens to use.
    assert!(
        script.contains("SUNLIT_EARTH_BIN='/var/lib/sunlit-e2e/bin/sunlit-earth'"),
        "{script}"
    );
    assert!(
        script.contains("SUNLIT_EARTH_E2E_FIXTURES='/var/lib/sunlit-e2e/fixtures'"),
        "{script}"
    );
    assert!(
        script.contains("'/var/lib/sunlit-e2e/bin/e2e-1a2b' --ignored"),
        "{script}"
    );
    assert!(script.contains("--test-threads=1"), "{script}");
    assert!(script.starts_with("#!/usr/bin/env bash"), "{script}");
}

#[test]
fn no_job_script_depends_on_the_working_directory_it_is_run_from() {
    // Every path the job hands the guest, not just the binary: the
    // fixtures path is read by the render case, and the harness path is
    // what the shell executes. Any one of them being relative resolves
    // differently depending on where the guest's runner starts it.
    for target in Target::ALL {
        let script = job_script(target, &paths(target));
        let mut checked = 0;

        for line in script.lines() {
            let line = line.trim();
            for prefix in [
                "set SUNLIT_EARTH_BIN=",
                "export SUNLIT_EARTH_BIN=",
                "set SUNLIT_EARTH_E2E_FIXTURES=",
                "export SUNLIT_EARTH_E2E_FIXTURES=",
            ] {
                let Some(rest) = line.strip_prefix(prefix) else {
                    continue;
                };
                let value = rest.trim_matches('\'');
                assert!(
                    value.starts_with('/') || value.starts_with("C:"),
                    "{target}: {prefix}{value} is relative"
                );
                checked += 1;
            }
        }
        assert_eq!(checked, 2, "{target}: not both paths were checked");

        // The harness itself is invoked by path, and that path is
        // absolute too.
        let invocation = script
            .lines()
            .find(|line| line.contains("--ignored"))
            .unwrap_or_else(|| panic!("{target}: nothing runs the harness"));
        let invocation = invocation
            .trim()
            .trim_start_matches('"')
            .trim_start_matches('\'');
        assert!(
            invocation.starts_with('/') || invocation.starts_with("C:"),
            "{target}: the harness is invoked as {invocation}"
        );
    }
}

#[test]
fn the_windows_job_is_a_batch_file_that_propagates_the_exit_code() {
    let script = job_script(Target::Windows, &paths(Target::Windows));
    assert!(script.starts_with("@echo off"), "{script}");
    assert!(
        script.contains(r"set SUNLIT_EARTH_BIN=C:\sunlit-e2e\bin\sunlit-earth.exe"),
        "{script}"
    );
    assert!(
        script.contains(r#""C:\sunlit-e2e\bin\e2e-1a2b.exe" --ignored"#),
        "{script}"
    );
    assert!(script.contains("exit /b %ERRORLEVEL%"), "{script}");
    // cmd.exe needs its line endings, unlike everything else here, and
    // they reach the guest unchanged: `job::run` writes the script
    // verbatim rather than normalizing it.
    assert!(script.contains("\r\n"), "{script}");
}

#[test]
fn both_guest_jobs_opt_into_replacing_the_wallpaper() {
    // A developer's desktop must not have its wallpaper replaced behind
    // their back, so this is opt-in and a throwaway guest is where it is
    // switched on. Both guests can set one now, so both jobs do.
    let windows = job_script(Target::Windows, &paths(Target::Windows));
    assert!(
        windows.contains("set SUNLIT_EARTH_E2E_WALLPAPER=1"),
        "{windows}"
    );
    let linux = job_script(Target::Linux, &paths(Target::Linux));
    assert!(
        linux.contains("export SUNLIT_EARTH_E2E_WALLPAPER=1"),
        "{linux}"
    );
}

#[test]
fn both_guest_jobs_opt_into_writing_the_login_entry() {
    let windows = job_script(Target::Windows, &paths(Target::Windows));
    assert!(
        windows.contains("set SUNLIT_EARTH_E2E_AUTOSTART=1"),
        "{windows}"
    );
    let linux = job_script(Target::Linux, &paths(Target::Linux));
    assert!(
        linux.contains("export SUNLIT_EARTH_E2E_AUTOSTART=1"),
        "{linux}"
    );
}

#[test]
fn each_job_script_carries_the_line_endings_its_shell_expects() {
    let linux = job_script(Target::Linux, &paths(Target::Linux));
    assert!(
        !linux.contains('\r'),
        "a shell script with CRLF fails to run"
    );
    let windows = job_script(Target::Windows, &paths(Target::Windows));
    assert!(windows.contains("\r\n"), "{windows}");
}

#[test]
fn only_the_windows_job_picks_slints_software_renderer() {
    // A Hyper-V guest has no OpenGL and Windows ships no software
    // implementation, so the default GL renderer cannot start there at all.
    // The Linux guest has Mesa, which is a software GL implementation, so
    // asking for the CPU renderer there would test something the guest does
    // not do.
    let windows = job_script(Target::Windows, &paths(Target::Windows));
    assert!(
        windows.contains("set SLINT_BACKEND=winit-software"),
        "{windows}"
    );
    // The value is parsed by Slint as <event loop>-<renderer>, so the event
    // loop half has to stay winit: the windowed cases are about a real
    // window on a real desktop session.
    assert!(
        WINDOWS_SLINT_BACKEND.starts_with("winit-"),
        "{WINDOWS_SLINT_BACKEND}"
    );
    let linux = job_script(Target::Linux, &paths(Target::Linux));
    assert!(!linux.contains("SLINT_BACKEND"), "{linux}");
}

#[test]
fn the_textures_variable_appears_only_when_there_are_textures_in_the_guest() {
    // Naming a directory the guest does not have would make the render case
    // fall back to the procedural grid while the script claimed otherwise.
    for target in Target::ALL {
        let staged = job_script(target, &paths_with_textures(target, true));
        assert!(staged.contains("SUNLIT_EARTH_TEXTURES"), "{staged}");
        let expected = crate::provider::guest_textures(target);
        assert!(staged.contains(&expected), "{staged}");

        let bare = job_script(target, &paths_with_textures(target, false));
        assert!(!bare.contains("SUNLIT_EARTH_TEXTURES"), "{bare}");
        // Everything else is unchanged by the absence, including the line
        // that runs the harness.
        assert!(bare.contains("--ignored"), "{bare}");
    }
}

#[test]
fn both_jobs_run_the_ignored_cases_because_the_whole_suite_is_ignored() {
    for target in Target::ALL {
        assert!(
            job_script(target, &paths(target)).contains("--ignored"),
            "{target}"
        );
    }
}
