use super::*;

fn paths(textures: bool) -> GuestPaths {
    crate::guest::artifacts::guest_paths(
        Target::Windows,
        "sunlit-earth.exe",
        "e2e-1a2b.exe",
        textures,
    )
}

/// A Windows guest on a Linux host is reached over VNC, and running the
/// enhanced-session script in it would blank an account's password and
/// start Remote Desktop Services for a console that host cannot open.
#[test]
fn only_a_hyper_v_windows_guest_offers_an_enhanced_session() {
    assert!(offers_enhanced_session(
        ProviderKind::HyperV,
        Target::Windows
    ));
    assert!(!offers_enhanced_session(
        ProviderKind::Qemu,
        Target::Windows
    ));
    assert!(!offers_enhanced_session(
        ProviderKind::HyperV,
        Target::Linux
    ));
    assert!(!offers_enhanced_session(ProviderKind::Qemu, Target::Linux));
}

/// The launcher exists for this one line, and it has to be the same line the
/// generated job sets: a guest where the harness works and a hand-started
/// app does not is a guest that cannot be debugged in.
#[test]
fn the_launcher_sets_the_backend_the_job_sets() {
    let script = launcher_script(&paths(true));
    assert!(
        script.contains(&format!("set SLINT_BACKEND={WINDOWS_SLINT_BACKEND}")),
        "{script}"
    );
    assert!(
        script.contains(r"C:\sunlit-e2e\bin\sunlit-earth.exe"),
        "{script}"
    );
}

/// Same rule as the job script: name the textures directory when there is
/// one, and say nothing when there is not, rather than pointing the app at
/// a directory the guest does not have.
#[test]
fn the_launcher_names_the_textures_only_when_they_were_staged() {
    assert!(
        launcher_script(&paths(true)).contains(r"set SUNLIT_EARTH_TEXTURES=C:\sunlit-e2e\textures"),
        "with textures"
    );
    assert!(
        !launcher_script(&paths(false)).contains("SUNLIT_EARTH_TEXTURES"),
        "without textures"
    );
}

/// `cmd.exe` wants CRLF, and a batch file with bare newlines fails in ways
/// that read as a broken command rather than a broken file.
#[test]
fn the_launcher_is_a_crlf_batch_file() {
    let script = launcher_script(&paths(true));
    assert!(script.starts_with("@echo off\r\n"), "{script}");
    assert!(!script.replace("\r\n", "").contains('\n'), "{script}");
}

/// The exit code is read into a variable before anything else runs, because
/// every later statement would overwrite `%ERRORLEVEL%`.
#[test]
fn the_launcher_keeps_the_exit_code() {
    let script = launcher_script(&paths(true));
    let run = script.find("\" %*\r\n").expect("the app is started");
    let capture = script
        .find("set code=%ERRORLEVEL%")
        .expect("the code is captured");
    assert!(capture > run, "{script}");
    assert!(script.contains("exit /b %code%"), "{script}");
}

/// The app shortcut points at the launcher, since the binary on its own is
/// exactly what does not work in here.
#[test]
fn the_app_shortcut_points_at_the_launcher_and_the_folder_at_the_root() {
    let script = shortcut_script(&paths(true));
    assert!(
        script.contains(&format!("$app.TargetPath = '{}'", launcher_path())),
        "{script}"
    );
    assert!(
        script.contains(&format!(
            "$folder.TargetPath = '{}'",
            crate::provider::GUEST_ROOT_WINDOWS
        )),
        "{script}"
    );
    assert!(script.contains(APP_SHORTCUT), "{script}");
    assert!(script.contains(FOLDER_SHORTCUT), "{script}");
}

/// One token, so nothing in the script has to survive `cmd.exe` twice.
#[test]
fn the_guest_command_carries_the_script_as_one_argument() {
    let command = powershell_command(&shortcut_script(&paths(true)));
    assert!(command.contains("-EncodedCommand "), "{command}");
    let encoded = command.rsplit(' ').next().unwrap_or_default();
    assert_ne!(encoded, "");
    assert!(
        encoded
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/' || c == '='),
        "{encoded}"
    );
}

/// The three things that turn the enhanced session's credential dialog into
/// something to dismiss rather than fill in.
#[test]
fn the_enhanced_session_script_removes_the_password_the_dialog_would_want() {
    let script = enhanced_session_script("tester");
    // An account with nothing to type.
    assert!(
        script.contains("Set-LocalUser -Name 'tester' -Password"),
        "{script}"
    );
    assert!(script.contains("SecureString"), "{script}");
    // The policy that otherwise confines a blank password to the console.
    assert!(script.contains("LimitBlankPasswordUse"), "{script}");
    assert!(script.contains("-Value 0"), "{script}");
    // And the service that answers the connection.
    assert!(
        script.contains("Start-Service -Name 'TermService'"),
        "{script}"
    );
    assert!(script.contains(ENHANCED_READY), "{script}");
}

/// The account is the one the image creates, from the constant that creates
/// it: a guest whose account was renamed would otherwise be left with a
/// password nobody can type and no way in.
#[test]
fn the_enhanced_session_script_names_the_guest_account() {
    let script = enhanced_session_script(crate::provider::hyperv::GUEST_USER);
    assert!(
        script.contains(crate::provider::hyperv::GUEST_USER),
        "{script}"
    );
}

fn linux_paths(textures: bool) -> GuestPaths {
    crate::guest::artifacts::guest_paths(Target::Linux, "sunlit-earth", "e2e-1a2b", textures)
}

/// The Linux launcher exists for the opposite reason to the Windows one:
/// there is no backend to set, because Mesa answers GL in the guest, and
/// setting one anyway would be the app running differently there than it
/// does under the suite.
#[test]
fn the_linux_launcher_sets_no_backend_and_execs_the_staged_binary() {
    let script = linux_launcher_script(&linux_paths(true));
    assert!(!script.contains("SLINT_BACKEND"), "{script}");
    assert!(
        script.contains("exec \"${app}\" \"$@\""),
        "the app is what it ends in: {script}"
    );
    assert!(
        script.contains("app='/var/lib/sunlit-e2e/bin/sunlit-earth'"),
        "{script}"
    );
    assert!(script.starts_with("#!/usr/bin/env bash\n"), "{script}");
    // LF, because a shell script with CRLF fails on its shebang.
    assert!(!script.contains('\r'), "{script}");
}

/// Same rule as the job script and the Windows launcher: name the textures
/// directory when this boot staged one, and say nothing when it did not.
#[test]
fn the_linux_launcher_names_the_textures_only_when_they_were_staged() {
    assert!(
        linux_launcher_script(&linux_paths(true))
            .contains("export SUNLIT_EARTH_TEXTURES='/var/lib/sunlit-e2e/textures'"),
        "with textures"
    );
    assert!(
        !linux_launcher_script(&linux_paths(false)).contains("SUNLIT_EARTH_TEXTURES"),
        "without textures"
    );
}

/// Clicked from an icon there is no terminal, so a failure would be
/// invisible; run from a shell a log file would hide what the terminal was
/// about to show. The launcher decides which of the two it is in.
#[test]
fn the_linux_launcher_keeps_its_output_where_whoever_started_it_can_read_it() {
    let script = linux_launcher_script(&linux_paths(true));
    assert!(script.contains("if [ ! -t 1 ]; then"), "{script}");
    assert!(
        script.contains("exec >>'/var/lib/sunlit-e2e/run-app.log' 2>&1"),
        "{script}"
    );
    // And the redirect is decided before anything that could fail runs.
    let redirect = script.find("-t 1").expect("the terminal test");
    let missing = script.find("is not here").expect("the missing-app branch");
    assert!(redirect < missing, "{script}");
}

/// A desktop entry is run with whatever working directory the session had,
/// so every path in one has to be absolute, and the app is reached through
/// the launcher rather than directly for the same reason it is on Windows.
#[test]
fn both_desktop_entries_are_absolute_and_declare_themselves() {
    for entry in [app_entry(), folder_entry()] {
        assert!(entry.starts_with("[Desktop Entry]\n"), "{entry}");
        assert!(entry.contains("Type=Application"), "{entry}");
        assert!(entry.contains("Terminal=false"), "{entry}");
        let exec = entry
            .lines()
            .find_map(|line| line.strip_prefix("Exec="))
            .expect("an Exec line");
        assert!(
            exec.split_whitespace()
                .last()
                .is_some_and(|arg| arg.starts_with('/')),
            "{exec}"
        );
    }
    assert!(app_entry().contains(&format!("Exec={}", linux_launcher_path())));
    assert!(app_entry().contains(&format!("Name={ENTRY_NAME}")));
    // The same offer in both guests is the same name in both guests: what a
    // Windows desktop shows and what a Linux menu shows come from one
    // constant and one directory name, so a rename on either side is this
    // assertion rather than two guests that disagree.
    assert!(APP_SHORTCUT.starts_with(ENTRY_NAME), "{APP_SHORTCUT}");
    assert_eq!(
        FOLDER_SHORTCUT.trim_end_matches(".lnk"),
        FOLDER_ENTRY.trim_end_matches(".desktop")
    );
    // The folder entry is an application entry running `xdg-open` rather
    // than a `Type=Link`: a menu shows nothing but application entries, and
    // GNOME's menu is the whole hand-over there.
    assert!(
        folder_entry().contains(&format!(
            "Exec=xdg-open {}",
            crate::provider::GUEST_ROOT_LINUX
        )),
        "{}",
        folder_entry()
    );
}

/// Every one of the three files the script writes ends up somewhere the
/// desktop looks, under a name that is the same in both places.
#[test]
fn the_install_script_writes_the_launcher_and_both_entries_where_each_is_found() {
    let script = linux_install_script(&linux_paths(true));
    assert!(script.contains("cat > \"${launcher}\""), "{script}");
    assert!(
        script.contains("apps=\"${HOME}/.local/share/applications\""),
        "{script}"
    );
    for entry in [APP_ENTRY, FOLDER_ENTRY] {
        assert!(
            script.contains(&format!("cat > \"${{apps}}/{entry}\"")),
            "{entry}"
        );
    }
    // Both names go through the one loop that copies onto the desktop, so
    // the menu copy and the desktop copy cannot end up named differently.
    assert!(
        script.contains(&format!("for entry in {APP_ENTRY} {FOLDER_ENTRY}; do")),
        "{script}"
    );
    assert!(
        script.contains("cp -f \"${apps}/${entry}\" \"${desktop}/${entry}\""),
        "{script}"
    );
    // The desktop directory is asked for, and the answer that means "no
    // user-dirs at all" is not treated as a desktop.
    assert!(script.contains("xdg-user-dir DESKTOP"), "{script}");
    assert!(
        script.contains("[ \"${desktop}\" = \"${HOME}\" ]"),
        "{script}"
    );
    // Nothing in it needs root: the account it runs as owns both the home
    // directory and the guest root.
    assert!(!script.contains("sudo"), "{script}");
}

/// Both blessings, and the fact that neither may fail the hand-over: a
/// desktop that ignores one is the normal case rather than an error. The
/// executable bit is what Plasma and Nemo ask for, and
/// Both entries run the launcher as their `Exec`, so a launcher written
/// and never made executable fails every activation with a permission
/// error, and nothing else in the suite would notice: the harness never
/// clicks an icon.
#[test]
fn the_install_script_makes_the_launcher_executable() {
    let script = linux_install_script(&linux_paths(true));
    assert!(script.contains("chmod 0755 \"${launcher}\""), "{script}");
    // After the write, not before it: `cat >` creates the file whose mode
    // is being set.
    let written = script.find("cat > \"${launcher}\"").expect("the write");
    let blessed = script
        .find("chmod 0755 \"${launcher}\"")
        .expect("the chmod");
    assert!(written < blessed, "{script}");
}

/// `metadata::xfce-exe-checksum`, the file's own sha256, is what xfdesktop
/// asks for on top of it.
///
/// The gio half needs the session bus, which a process started over SSH does
/// not have: measured in the guest, `gio set` without one answers "Setting
/// attribute ... not supported" and with one writes the attribute. So the
/// script sources the environment the session wrote out at logon, and that
/// file's name is pinned against the script that writes it, since nothing
/// else connects the two.
#[test]
fn the_desktop_entries_are_blessed_the_way_each_desktop_asks_for() {
    let script = linux_install_script(&linux_paths(true));
    assert!(
        script.contains("chmod 0755 \"${desktop}/${entry}\""),
        "{script}"
    );
    // xfdesktop compares the mark against the file it is on, so the value
    // has to be computed from that file rather than written as a constant.
    assert!(
        script.contains("metadata::xfce-exe-checksum")
            && script.contains("sha256sum \"${desktop}/${entry}\""),
        "{script}"
    );
    let blessings: Vec<&str> = script
        .lines()
        .filter(|line| line.contains("gio set"))
        .collect();
    assert_eq!(blessings.len(), 1, "{blessings:?}");
    for line in blessings {
        assert!(
            line.trim_end().ends_with("|| true"),
            "a blessing that can fail the hand-over: {line}"
        );
    }

    let session_env = format!("{}/session.env", crate::provider::GUEST_ROOT_LINUX);
    assert!(script.contains(&format!(". '{session_env}'")), "{script}");
    let sourced = script.find(". '").expect("the source line");
    let blessing = script.find("gio set").expect("the gio line");
    assert!(sourced < blessing, "{script}");

    let contract = std::fs::read_to_string(
        crate::store::repo_root().join("vm/linux/scripts/guest-contract.sh"),
    )
    .expect("the Linux guest contract script");
    assert!(
        contract.contains("${root}/session.env"),
        "the guest no longer writes the environment this sources"
    );
    assert!(
        contract.contains("DBUS_SESSION_BUS_ADDRESS"),
        "the environment it writes no longer carries the session bus"
    );
}

/// One token again, and for the same reason the Windows side has one: the
/// script has quotes, newlines and heredocs in it, and it has to survive
/// both a local command line and the guest's login shell.
#[test]
fn the_linux_guest_command_carries_the_script_base64_encoded() {
    let command = bash_command(&linux_install_script(&linux_paths(true)));
    assert!(command.contains("base64 -d | bash -s"), "{command}");
    let encoded = command
        .split('\'')
        .nth(1)
        .expect("the payload is the quoted part");
    assert_ne!(encoded, "");
    assert!(
        encoded
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/' || c == '='),
        "{encoded}"
    );
}

/// A Linux guest is asked exactly once, and the answer is the marker rather
/// than the exit code: the shell that runs this is the guest's login shell,
/// and what a failed heredoc leaves behind is a zero exit and no files.
#[test]
fn a_linux_guest_is_asked_for_the_launcher_and_the_entries() {
    let store = Store::new(r"C:\vm store");
    let runner = crate::runner::fake::FakeRunner::default().on(
        "base64 -d",
        crate::runner::CommandOutput {
            code: Some(0),
            stdout: format!("{LINUX_HANDOVER_READY}\n"),
            stderr: String::new(),
        },
    );
    let provider = crate::provider::qemu::QemuProvider::new(
        &runner,
        &store,
        crate::provider::target::HostOs::Windows,
    );
    let state = crate::store::state::RunState::new(
        Image::Linux,
        crate::provider::target::ProviderKind::Qemu,
        std::path::PathBuf::from("/tmp/overlay.qcow2"),
        crate::store::state::StartReason::Up,
        0,
    );
    assert_eq!(
        prepare(&provider, &state, &store, Image::Linux, &linux_paths(true)),
        Ok(())
    );
    assert_eq!(runner.calls().len(), 1, "{:?}", runner.calls());

    // And a guest that answered without the marker is a failure to report,
    // not a hand-over to claim.
    let silent = crate::runner::fake::FakeRunner::default().on(
        "base64 -d",
        crate::runner::CommandOutput {
            code: Some(0),
            stdout: String::new(),
            stderr: "bash: xdg-user-dir: not found".to_owned(),
        },
    );
    let provider = crate::provider::qemu::QemuProvider::new(
        &silent,
        &store,
        crate::provider::target::HostOs::Windows,
    );
    let err = prepare(&provider, &state, &store, Image::Linux, &linux_paths(true))
        .expect_err("no marker is no hand-over");
    assert!(err.contains("xdg-user-dir"), "{err}");
}

/// A Linux guest is looked at through VNC, so there is no enhanced session
/// to turn on and nothing to report as turned on. The answer is what
/// `RunState::handed_over` records, and a guest recorded as handed over is
/// promised a blank password for an account it does not have: under
/// `SUNLIT_EARTH_VM_PROVIDER=hyperv` that promise reaches a reader.
///
/// The fake runner has no response registered, so it also proves the guest
/// was not asked: any command at all would come back as an error here.
#[test]
fn a_linux_guest_is_not_recorded_as_offering_a_session_it_has_no_way_to_offer() {
    let store = Store::new(r"C:\vm store");
    let runner = crate::runner::fake::FakeRunner::default();
    let provider = crate::provider::qemu::QemuProvider::new(
        &runner,
        &store,
        crate::provider::target::HostOs::Windows,
    );
    let state = crate::store::state::RunState::new(
        Image::Linux,
        crate::provider::target::ProviderKind::Qemu,
        std::path::PathBuf::from("/tmp/overlay.qcow2"),
        crate::store::state::StartReason::Up,
        0,
    );
    assert_eq!(
        enable_enhanced_session(&provider, &state, Target::Linux),
        Ok(false)
    );
    assert!(runner.calls().is_empty(), "{:?}", runner.calls());
}
