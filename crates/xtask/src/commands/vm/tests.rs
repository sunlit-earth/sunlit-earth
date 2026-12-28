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

/// A guest's closing-text facts, every one of them stated.
///
/// `Prepared::bare` asks this host what it can build, and a session asks its
/// provider which console it opened; a test that left either to the machine
/// it runs on would assert something different on each one.
fn prepared(console: ProviderKind, staged: Staging, enhanced_session: bool) -> Prepared {
    Prepared {
        staged,
        console,
        enhanced_session,
    }
}

/// The same, for a guest with nothing of ours in it.
fn bare(console: ProviderKind, staged: Staging) -> Prepared {
    prepared(console, staged, false)
}

use super::*;
use crate::store::manifest::eval_state;
use crate::test_support::Scratch;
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

/// The text used to open by denying that a stop existed, which argues with
/// a reader who is right: `vm down` is the stop, and an idle guest is worth
/// stopping. What is missing is a save or a pause, and the rest of what the
/// old wording said is true and stays.
#[test]
fn the_lifecycle_explainer_names_the_stop_and_what_it_frees() {
    let text = lifecycle_explainer(
        Image::Linux,
        prepared(ProviderKind::Qemu, Staging::Done, false),
    );
    assert!(text.contains("`vm down` is the stop"), "{text}");
    assert!(!text.contains("no stop or pause"), "{text}");
    assert!(text.contains("no way to do is save or pause"), "{text}");
    // The reason to take an idle one down, in the guest's own numbers.
    assert!(text.contains("4.0 GiB of this host's memory"), "{text}");
    assert!(text.contains("golden image untouched"), "{text}");
    assert!(text.contains("cargo xtask vm down linux"), "{text}");
    assert!(text.contains("clicking during one perturbs it"), "{text}");
    assert!(text.contains("clipboard"), "{text}");
    // Mesa answers in the Linux guest, so there is nothing to set there.
    assert!(!text.contains("SLINT_BACKEND"), "{text}");
}

/// A figure printed to argue for a teardown has to be the one the guest
/// actually holds. Both hypervisors read it from one function now, so what
/// this pins is that the text and that function agree, and that the two
/// images a target has are not described by one number.
#[test]
fn the_memory_a_guest_is_said_to_hold_is_the_memory_it_gets() {
    for image in Image::ALL {
        let (mib, _) = crate::provider::resources_for(image);
        let expected = util::format_bytes(u64::from(mib) * 1024 * 1024);
        assert!(
            lifecycle_explainer(image, bare(ProviderKind::Qemu, Staging::Skipped))
                .contains(&format!("{expected} of this host's memory")),
            "{image} is described as holding something other than {expected}"
        );
    }
    // And the two images of a target are not described by one number where
    // they do not hold one: the Linux builder gets twice the desktop
    // guest's memory, and both texts have to say their own figure.
    let desktop = lifecycle_explainer(Image::Linux, bare(ProviderKind::Qemu, Staging::Skipped));
    let builder = lifecycle_explainer(
        Image::LinuxBuilder,
        bare(ProviderKind::Qemu, Staging::Skipped),
    );
    let (desktop_mib, _) = crate::provider::resources_for(Image::Linux);
    let (builder_mib, _) = crate::provider::resources_for(Image::LinuxBuilder);
    assert!(builder_mib > desktop_mib);
    assert!(
        !desktop.contains(&util::format_bytes(u64::from(builder_mib) * 1024 * 1024)),
        "{desktop}"
    );
    assert!(
        !builder.contains(&util::format_bytes(u64::from(desktop_mib) * 1024 * 1024)),
        "{builder}"
    );
}

/// The Linux guest's root is outside any home directory on purpose, and
/// until the hand-over existed nothing ever named it: the first person handed
/// a KDE guest had nowhere to look for the app. So the closing text names the
/// root, the launcher, and how to start it without an icon.
#[test]
fn handing_over_a_linux_guest_says_where_the_app_is_and_how_to_start_it() {
    let text = lifecycle_explainer(
        Image::Linux,
        prepared(ProviderKind::Qemu, Staging::Done, false),
    );
    assert!(text.contains(crate::provider::GUEST_ROOT_LINUX), "{text}");
    assert!(
        text.contains(&crate::guest::handover::linux_launcher_path()),
        "{text}"
    );
    assert!(text.contains(crate::guest::handover::ENTRY_NAME), "{text}");
    // GNOME draws no desktop icons at all, so the menu and the desktop are
    // named separately rather than a launcher promised on every desktop.
    assert!(text.contains("applications menu"), "{text}");
    assert!(text.contains("GNOME does not"), "{text}");
}

/// A guest with nothing in it because the builder image is missing has one
/// actionable command, and `vm up` is not it: that is the command that just
/// ran, and it will do the same thing again until the image exists.
#[test]
fn a_windows_guest_with_no_builder_image_names_the_image_and_not_vm_up() {
    let text = lifecycle_explainer(
        Image::Windows,
        bare(ProviderKind::Qemu, Staging::Impossible),
    );
    assert!(!text.contains("cargo xtask vm up windows"), "{text}");
    assert!(
        text.contains("cargo xtask vm build-image windows-builder"),
        "{text}"
    );
    assert!(text.contains("cargo xtask vm view windows"), "{text}");
    assert!(text.contains("cargo xtask vm ssh windows"), "{text}");
    // The other two texts about the same guest are about a guest that could
    // have been staged, and neither may claim this one's excuse.
    for staged in [Staging::Skipped, Staging::Done] {
        let text = lifecycle_explainer(Image::Windows, bare(ProviderKind::HyperV, staged));
        assert!(!text.contains("can compile"), "{text}");
    }
}

/// The same guest, and the console is the hypervisor's rather than the
/// guest's: a Windows guest under QEMU is a VNC framebuffer, so none of
/// what `vmconnect` offers, asks for, or warns about applies to it.
#[test]
fn a_windows_guest_under_qemu_is_described_as_the_vnc_console_it_has() {
    let text = lifecycle_explainer(
        Image::Windows,
        bare(ProviderKind::Qemu, Staging::Impossible),
    );
    assert!(!text.contains("basic session"), "{text}");
    assert!(!text.contains("enhanced session"), "{text}");
    assert!(
        !text.contains(crate::provider::hyperv::CREDENTIAL_DIALOG_CAVEAT),
        "{text}"
    );
    assert!(text.contains("no clipboard integration"), "{text}");
}

/// Nothing staged is the host's answer rather than the command's when what
/// would compile the binaries is a builder guest that has not been built:
/// a Linux host with the image gets Windows binaries, and without it gets
/// none.
#[test]
fn staging_is_impossible_when_the_builder_it_would_use_is_not_there() {
    let dir = Scratch::new("staging_no_images");
    let empty = Store::new(&dir);
    assert_eq!(
        Staging::skipped_for(&empty, HostOs::Linux, Target::Windows),
        Staging::Impossible
    );
    // The cells that compile on the host itself, or in WSL, need no image
    // and are the command's answer whatever the store holds.
    for (host, target) in [
        (HostOs::Linux, Target::Linux),
        (HostOs::Windows, Target::Windows),
        (HostOs::Windows, Target::Linux),
    ] {
        assert_eq!(
            Staging::skipped_for(&empty, host, target),
            Staging::Skipped,
            "{host:?} {target}"
        );
    }
}

/// `vm smoke --keep` leaves a Linux guest with nothing of ours in it either,
/// and being told which entry to click is worse than being told there is
/// none. The Windows arm has said so since it existed; this is the same rule.
#[test]
fn a_bare_linux_guest_promises_no_launcher_and_names_what_would_stage_one() {
    let text = lifecycle_explainer(Image::Linux, bare(ProviderKind::Qemu, Staging::Skipped));
    assert!(text.contains("Nothing of ours was staged"), "{text}");
    assert!(!text.contains(crate::guest::handover::ENTRY_NAME), "{text}");
    assert!(
        !text.contains(&crate::guest::handover::linux_launcher_path()),
        "{text}"
    );
    assert!(text.contains("cargo xtask vm up linux"), "{text}");
    assert!(text.contains(&keep_command(Image::Linux)), "{text}");
}

/// The Linux builder has no session for an entry to appear in, so neither
/// of its texts may name one: a guest that was told to look in a menu it
/// does not have reads as a guest that failed to stage.
#[test]
fn a_linux_builder_is_never_promised_a_menu_or_a_desktop_entry() {
    for prepared in [
        bare(ProviderKind::Qemu, Staging::Skipped),
        prepared(ProviderKind::Qemu, Staging::Done, false),
    ] {
        let text = lifecycle_explainer(Image::LinuxBuilder, prepared);
        assert!(!text.contains("desktop entries"), "{text}");
        assert!(!text.contains(crate::guest::handover::ENTRY_NAME), "{text}");
        assert!(!text.contains("applications menu"), "{text}");
        assert!(text.contains("vm ssh linux-builder"), "{text}");
    }
    // The desktop image keeps every one of those promises, which is what
    // makes the builder's silence about them a difference and not a loss.
    let desktop = lifecycle_explainer(
        Image::Linux,
        prepared(ProviderKind::Qemu, Staging::Done, false),
    );
    assert!(desktop.contains("applications menu"), "{desktop}");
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

#[test]
fn handing_over_a_windows_guest_says_what_the_app_needs_in_it() {
    // The job sets this; a shell does not, and the failure without it names
    // an OpenGL symbol rather than the guest. What sets it for a person is
    // the desktop launcher, so both shortcuts are named as well.
    let text = lifecycle_explainer(
        Image::Windows,
        prepared(ProviderKind::HyperV, Staging::Done, true),
    );
    assert!(
        text.contains(&format!(
            "SLINT_BACKEND={}",
            crate::commands::e2e::WINDOWS_SLINT_BACKEND
        )),
        "{text}"
    );
    assert!(text.contains("no OpenGL"), "{text}");
    assert!(text.contains("Sunlit Earth"), "{text}");
    assert!(text.contains("sunlit-e2e"), "{text}");
    // Named the way Explorer shows them, without the extension it hides.
    assert!(!text.contains(".lnk"), "{text}");
    // An enhanced session is RDP, and RDP brings the clipboard with it.
    assert!(text.contains("carries the clipboard"), "{text}");
}

/// `vm smoke --keep` stages nothing and hands nothing over, so it may not
/// promise either. This is the text a person reads while looking at an empty
/// desktop in a session that asks them for nothing.
#[test]
fn a_guest_that_was_left_as_it_stood_promises_neither_shortcuts_nor_a_session() {
    let text = lifecycle_explainer(Image::Windows, bare(ProviderKind::HyperV, Staging::Skipped));
    assert!(text.contains("`vm down` is the stop"), "{text}");
    // Neither shortcut, and no launcher behind one.
    assert!(!text.contains("Sunlit Earth"), "{text}");
    assert!(!text.contains("SLINT_BACKEND"), "{text}");
    assert!(text.contains("cargo xtask vm up windows"), "{text}");
    // And the basic session, which is what a guest nobody handed over has.
    assert!(text.contains("basic session"), "{text}");
    assert!(!text.contains("leave that field empty"), "{text}");
    assert!(text.contains("no clipboard"), "{text}");
}

/// A guest nobody handed over is the one that can ask for credentials
/// anyway, and this text is read by the two commands that leave one: `vm
/// smoke --keep`, and a `vm up` whose hand-over did not take. Both get the
/// same sentence `vm view` gives, because the alternative is a console the
/// two commands describe differently.
#[test]
fn every_text_about_a_guest_that_offers_no_enhanced_session_carries_the_same_caveat() {
    let caveat = crate::provider::hyperv::CREDENTIAL_DIALOG_CAVEAT;
    for prepared in [
        bare(ProviderKind::HyperV, Staging::Skipped),
        prepared(ProviderKind::HyperV, Staging::Done, false),
    ] {
        let text = lifecycle_explainer(Image::Windows, prepared);
        assert!(text.contains(caveat), "{text}");
    }
    assert!(crate::provider::hyperv::view_note(Target::Windows, false).contains(caveat));

    // A guest that was handed over expects the dialog and can answer it, so
    // the caveat would contradict the advice it is printed beside.
    let handed_over = lifecycle_explainer(
        Image::Windows,
        prepared(ProviderKind::HyperV, Staging::Done, true),
    );
    assert!(!handed_over.contains(caveat), "{handed_over}");
    assert!(!crate::provider::hyperv::view_note(Target::Windows, true).contains(caveat));
    // And a Linux guest has no vmconnect dialog to be surprised by.
    assert!(
        !lifecycle_explainer(
            Image::Linux,
            prepared(ProviderKind::Qemu, Staging::Done, false)
        )
        .contains(caveat)
    );
}

/// Only one image carries four desktops, so only one guest can be asked
/// which to use, and the other refuses rather than ignoring the flag.
///
/// Ignoring it is the failure this guards: a Windows run that recorded a
/// desktop nobody could boot into would have `vm status` naming an XFCE
/// session on a guest that has no such thing, and the run's results would be
/// about a desktop nobody chose.
#[test]
fn only_the_linux_guest_can_be_asked_which_desktop_to_boot() {
    for desktop in Desktop::ALL {
        assert_eq!(
            desktop_for(Image::Linux, Some(desktop)),
            Ok(Some(desktop)),
            "{desktop}"
        );
        let refusal = desktop_for(Image::Windows, Some(desktop))
            .expect_err("the Windows image has one desktop");
        // What was asked for and why it cannot be, both in the message: the
        // flag is right for the other image rather than wrong everywhere.
        assert!(refusal.contains(desktop.flag()), "{refusal}");
        assert!(refusal.contains("Debian 13 guest option"), "{refusal}");

        // The Linux builder is the sharper case: it has no desktop at all,
        // and saying "the other image has one" would send somebody looking
        // for a session that is not in there. The Windows builder is not
        // that case, because it logs on the session its parent was built
        // with, so it gets the same refusal the desktop image gets.
        let refusal = desktop_for(Image::LinuxBuilder, Some(desktop))
            .expect_err("the Linux builder has no desktop");
        assert!(refusal.contains("no desktop at all"), "{refusal}");
        let refusal = desktop_for(Image::WindowsBuilder, Some(desktop))
            .expect_err("the Windows builder has one desktop");
        assert!(refusal.contains("Debian 13 guest option"), "{refusal}");
        assert!(!refusal.contains("no desktop at all"), "{refusal}");
    }
    // Neither guest has to be asked. On Linux that is the image's own
    // default session, which is the whole point of the flag being optional.
    for image in Image::ALL {
        assert_eq!(desktop_for(image, None), Ok(None), "{image}");
    }
}

#[test]
fn a_session_type_is_asked_of_the_linux_guest_alone_and_defaults_to_kde() {
    let wayland = Some(SessionType::Wayland);
    assert_eq!(
        login_for(Image::Linux, None, wayland),
        Ok(Login::new(Desktop::Kde, SessionType::Wayland).ok())
    );
    assert_eq!(
        login_for(Image::Linux, Some(Desktop::Gnome), wayland),
        Ok(Login::new(Desktop::Gnome, SessionType::Wayland).ok())
    );
    assert_eq!(
        login_for(Image::Linux, Some(Desktop::Xfce), None),
        Ok(Login::new(Desktop::Xfce, SessionType::X11).ok()),
        "a desktop alone is its X11 session, as it always was"
    );
    assert_eq!(login_for(Image::Linux, None, None), Ok(None));
    let refusal = login_for(Image::Linux, Some(Desktop::Cinnamon), wayland)
        .expect_err("Cinnamon has no Wayland session here");
    assert!(refusal.contains("--desktop gnome"), "{refusal}");

    let refusal = login_for(Image::Windows, None, wayland).expect_err("the Windows image has one");
    assert!(refusal.contains("Debian 13 guest option"), "{refusal}");
    let refusal = login_for(Image::Windows, None, Some(SessionType::X11))
        .expect_err("even the one it would have anyway");
    assert!(refusal.contains("--session-type x11"), "{refusal}");
    let refusal = login_for(Image::LinuxBuilder, None, wayland)
        .expect_err("the Linux builder has no desktop");
    assert!(refusal.contains("no desktop at all"), "{refusal}");
}

#[test]
fn a_wayland_guest_is_refused_a_second_screen_and_an_x11_one_is_not() {
    let request = |session_type, screens| BootRequest {
        desktop: Some(Desktop::Gnome),
        session_type,
        screens,
    };
    let refusal = request(Some(SessionType::Wayland), 2)
        .check(Image::Linux)
        .expect_err("xrandr cannot place a Wayland session's outputs");
    assert!(refusal.contains("--screens 2"), "{refusal}");
    assert!(refusal.contains("--session-type x11"), "{refusal}");
    assert!(refusal.contains("GNOME (Wayland)"), "{refusal}");
    assert!(
        request(Some(SessionType::Wayland), 1)
            .check(Image::Linux)
            .is_ok()
    );
    assert!(
        request(Some(SessionType::X11), 2)
            .check(Image::Linux)
            .is_ok()
    );
    assert!(request(None, 2).check(Image::Linux).is_ok());
    assert_eq!(BootRequest::PLAIN.check(Image::Windows), Ok((None, 1)));

    let sway = BootRequest {
        desktop: Some(Desktop::Sway),
        session_type: None,
        screens: 2,
    };
    let refusal = sway.check(Image::Linux).expect_err("sway is Wayland only");
    assert!(refusal.contains("sway (Wayland)"), "{refusal}");
    assert!(refusal.contains("no X11 session"), "{refusal}");
    assert!(!refusal.contains("--session-type"), "{refusal}");
}

#[test]
fn only_the_linux_guest_can_be_asked_for_more_than_one_screen() {
    assert_eq!(screens_for(Image::Linux, 2), Ok(2));
    assert_eq!(screens_for(Image::Linux, MAX_SCREENS), Ok(MAX_SCREENS));

    // Windows is the refusal that has to explain itself, because the flag
    // exists, the guest is a real desktop, and the thing that cannot do it
    // is the video adapter rather than the xtask.
    let refusal = screens_for(Image::Windows, 2).expect_err("one head, one screen");
    assert!(refusal.contains("--screens 2"), "{refusal}");
    assert!(refusal.contains("display driver"), "{refusal}");
    let refusal = screens_for(Image::LinuxBuilder, 2).expect_err("no session to put a screen in");
    assert!(refusal.contains("no desktop at all"), "{refusal}");

    let refusal = screens_for(Image::Linux, MAX_SCREENS + 1).expect_err("past the cap");
    assert!(refusal.contains(&MAX_SCREENS.to_string()), "{refusal}");
    let refusal = screens_for(Image::Linux, 0).expect_err("a guest has at least one screen");
    assert!(refusal.contains("--screens 0"), "{refusal}");

    // One is what every guest already has, so no image refuses it: a flag
    // that changes nothing is not worth a refusal, and every boot that does
    // not mention screens passes exactly this.
    for image in Image::ALL {
        assert_eq!(screens_for(image, 1), Ok(1), "{image}");
    }
}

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

/// The same two facts for a guest that was staged but whose hand-over did
/// not take: the shortcuts are there and the enhanced session is not.
#[test]
fn a_failed_hand_over_still_describes_the_console_the_guest_has() {
    let text = lifecycle_explainer(
        Image::Windows,
        prepared(ProviderKind::HyperV, Staging::Done, false),
    );
    assert!(text.contains("Sunlit Earth"), "{text}");
    assert!(text.contains("basic session"), "{text}");
    assert!(!text.contains("leave that field empty"), "{text}");
}

#[test]
fn the_command_that_keeps_a_guest_is_the_one_that_runs_in_that_image() {
    assert_eq!(
        keep_command(Image::Linux),
        "cargo xtask e2e --target linux --keep"
    );
    // Not `e2e`, which has no image to run its suite in here, and not the
    // image's own slug, which neither command takes. `--no-verify` is what
    // makes the builder the last guest of the run and so the one kept.
    assert_eq!(
        keep_command(Image::WindowsBuilder),
        "cargo xtask dist --target windows --keep --no-verify"
    );
    for image in Image::ALL {
        let text = keep_command(image);
        assert!(!text.contains("--image"), "{text}");
        assert!(!text.contains("builder"), "{text}");
    }
}

/// The flag on its own keeps the last guest of the run, which for a
/// verifying `dist` is the desktop image: a text offering the builder has
/// to name the command that actually leaves the builder up.
#[test]
fn the_command_that_keeps_a_builder_is_one_that_keeps_a_builder() {
    use crate::commands::dist::{Boot, Options, Which, keeps_guest};
    for image in Image::ALL {
        let text = keep_command(image);
        if !image.is_builder() {
            assert!(!text.contains("--no-verify"), "{text}");
            continue;
        }
        let options = Options {
            which: match image.target() {
                Target::Windows => Which::Windows,
                Target::Linux => Which::Linux,
            },
            keep: true,
            verify: !text.contains("--no-verify"),
            allow_expired: false,
            allow_dirty: false,
        };
        let boot = Boot {
            target: image.target(),
            builder: true,
            failed: false,
        };
        assert!(
            keeps_guest(options, boot),
            "`{text}` does not keep the {image} guest"
        );
    }
}

/// The image with no session must not be offered a desktop, and the ones
/// with a session must not be offered a console: a closing text is one
/// screen about one guest, and the Windows builder is where it used to give
/// both answers, offering a console four lines above two sentences about its
/// desktop.
#[test]
fn the_line_that_offers_a_console_calls_it_what_the_image_has() {
    for image in Image::ALL {
        let expected = if image.has_desktop() {
            "desktop: cargo xtask vm view"
        } else {
            "console: cargo xtask vm view"
        };
        let text = lifecycle_explainer(image, bare(ProviderKind::Qemu, Staging::Skipped));
        assert!(text.contains(expected), "{text}");
        let store = Store::new("/srv/vm");
        let hint = Session {
            provider: Box::new(fake::Fake),
            state: fake::state(&store, image, StartReason::Run),
            image,
        }
        .reach_hint();
        assert!(hint.contains(expected), "{hint}");
    }
    // The image with no session is the one that must not be offered a
    // desktop, and the desktop images are the ones whose text explains what
    // is missing when nothing was staged into one.
    let linux = lifecycle_explainer(Image::Linux, bare(ProviderKind::Qemu, Staging::Skipped));
    assert!(linux.contains("no app in"), "{linux}");
    assert!(
        lifecycle_explainer(
            Image::WindowsBuilder,
            bare(ProviderKind::HyperV, Staging::Skipped)
        )
        .contains("desktop: cargo xtask vm view windows-builder"),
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

/// A store in a directory of its own and a provider that answers the two
/// questions a teardown asks, for the cases that write files and read them
/// back.
mod fake {
    use super::*;
    use crate::provider::target::ProviderKind;

    /// A store whose directory goes when it does.
    pub struct ScratchStore {
        store: Store,
        _dir: Scratch,
    }

    impl std::ops::Deref for ScratchStore {
        type Target = Store;

        fn deref(&self) -> &Store {
            &self.store
        }
    }

    pub fn store(name: &str) -> ScratchStore {
        let dir = Scratch::new(&format!("vm_{name}"));
        let store = Store::new(&dir);
        for image in Image::ALL {
            std::fs::create_dir_all(store.run_dir(image)).expect("the run directory");
        }
        ScratchStore { store, _dir: dir }
    }

    pub fn state(store: &Store, image: Image, reason: StartReason) -> RunState {
        RunState::new(image, ProviderKind::Qemu, store.overlay(image), reason, 0)
    }

    /// Everything a teardown consults is real; everything else is
    /// unreachable, because nothing in these cases boots anything.
    pub struct Fake;

    impl crate::provider::Provider for Fake {
        fn kind(&self) -> ProviderKind {
            ProviderKind::Qemu
        }
        fn create_from_golden(&self, _: Image, _: StartReason) -> Result<RunState, String> {
            unreachable!("these cases create nothing")
        }
        fn start(&self, _: &mut RunState) -> Result<(), String> {
            unreachable!("these cases start nothing")
        }
        fn destroy(&self, _: &RunState) -> Result<crate::provider::Stopped, String> {
            Ok(crate::provider::Stopped::WasNotRunning)
        }
        fn stop(&self, _: &RunState) -> Result<crate::provider::Stopped, String> {
            unreachable!("these cases stop nothing")
        }
        fn is_running(&self, _: &RunState) -> bool {
            false
        }
        fn defunct(&self, _: &RunState) -> Option<String> {
            None
        }
        fn view(&self, _: &RunState) -> Result<String, String> {
            unreachable!("these cases open no console")
        }
        fn ssh_target(&self, state: &RunState) -> crate::guest::ssh::SshTarget {
            crate::guest::ssh::SshTarget::from_state(state, std::path::Path::new("id_ed25519"))
        }
        fn runner(&self) -> &dyn crate::runner::Runner {
            unreachable!("these cases run nothing")
        }
    }

    /// A guest that says whether it is up and refuses to be destroyed, for
    /// the cases whose whole point is that a failure kept the overlay: if
    /// the path under test ever tears one down, the case dies here rather
    /// than passing on a message that says otherwise.
    pub struct Undestroyable(pub bool);

    impl crate::provider::Provider for Undestroyable {
        fn kind(&self) -> ProviderKind {
            Fake.kind()
        }
        fn create_from_golden(&self, _: Image, _: StartReason) -> Result<RunState, String> {
            unreachable!("these cases create nothing")
        }
        fn start(&self, _: &mut RunState) -> Result<(), String> {
            unreachable!("these cases start nothing")
        }
        fn destroy(&self, _: &RunState) -> Result<crate::provider::Stopped, String> {
            unreachable!("a failed resume destroys nothing")
        }
        fn stop(&self, _: &RunState) -> Result<crate::provider::Stopped, String> {
            unreachable!("these cases stop nothing")
        }
        fn is_running(&self, _: &RunState) -> bool {
            self.0
        }
        fn defunct(&self, _: &RunState) -> Option<String> {
            None
        }
        fn view(&self, _: &RunState) -> Result<String, String> {
            unreachable!("these cases open no console")
        }
        fn ssh_target(&self, state: &RunState) -> crate::guest::ssh::SshTarget {
            Fake.ssh_target(state)
        }
        fn runner(&self) -> &dyn crate::runner::Runner {
            unreachable!("these cases run nothing")
        }
    }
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

/// Criterion 7. A builder needs less said about it than a desktop guest,
/// not more: the parts of that text about shortcuts, sessions and clipboards
/// are about a guest somebody was handed, and a builder is a compiler.
#[test]
fn a_builders_closing_text_drops_every_part_of_a_desktop_guests_that_is_not_true_of_it() {
    for image in Image::ALL.into_iter().filter(|image| image.is_builder()) {
        let text = lifecycle_explainer(image, bare(ProviderKind::HyperV, Staging::Skipped));
        // Nothing is staged in a builder, so there is nothing to click.
        assert!(!text.contains(crate::guest::handover::ENTRY_NAME), "{text}");
        assert!(
            !text.contains(crate::guest::handover::APP_SHORTCUT.trim_end_matches(".lnk")),
            "{text}"
        );
        assert!(!text.contains("SLINT_BACKEND"), "{text}");
        // No choice of console session, and nothing to paste into one.
        assert!(!text.contains("enhanced session"), "{text}");
        assert!(!text.contains("basic session"), "{text}");
        assert!(!text.contains("clipboard"), "{text}");
        assert!(
            !text.contains(crate::provider::hyperv::CREDENTIAL_DIALOG_CAVEAT),
            "{text}"
        );
        // And no run in it to be told not to click during.
        assert!(!text.contains("Watching a run"), "{text}");
        // What it does have is a lifetime, which is the one thing the
        // desktop guests' text denies exists.
        assert!(!text.contains("no way to do is save or pause"), "{text}");
        assert!(
            text.contains(&format!("cargo xtask vm stop {image}")),
            "{text}"
        );
        assert!(
            text.contains(&format!("cargo xtask vm start {image}")),
            "{text}"
        );
        assert!(
            text.contains(&format!("cargo xtask vm down {image}")),
            "{text}"
        );

        // Shorter than the desktop guest's of the same target, which is the
        // direction decision 9 asks for.
        let desktop = lifecycle_explainer(
            Image::desktop(image.target()),
            prepared(ProviderKind::HyperV, Staging::Done, true),
        );
        assert!(
            text.len() < desktop.len(),
            "the {image} text is longer than the desktop guest's: {text}"
        );
    }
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
