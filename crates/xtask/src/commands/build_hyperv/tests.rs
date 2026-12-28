use super::*;
use crate::runner::CommandOutput;
use crate::runner::fake::FakeRunner;
use crate::test_support::Scratch;

const NAME: &str = "sunlit-e2e-windows";

fn create() -> String {
    create_script(
        NAME,
        Path::new(r"C:\vm\run\windows\build.vhdx"),
        Path::new(r"C:\vm\iso\noprompt.iso"),
        Path::new(r"C:\vm\build\windows\unattend.iso"),
        (1920, 1080),
        crate::provider::resources_for(Image::Windows),
    )
}

#[test]
fn the_build_vm_is_the_shape_the_amendment_specifies() {
    let script = create();
    assert!(script.contains("-Generation 2"), "{script}");
    assert!(script.contains("-ProcessorCount 4"), "{script}");
    assert!(
        script.contains(&format!(
            "-MemoryStartupBytes {}",
            6_u64 * 1024 * 1024 * 1024
        )),
        "{script}"
    );
    assert!(script.contains("-DynamicMemoryEnabled $false"), "{script}");
    assert!(script.contains("-SwitchName 'Default Switch'"), "{script}");
    assert!(script.contains("-EnableSecureBoot Off"), "{script}");
    assert!(
        script.contains("-AutomaticCheckpointsEnabled $false"),
        "{script}"
    );
    assert!(script.contains("-AutomaticStartAction Nothing"), "{script}");
    // A fresh disk, not a differencing child of anything: there is no
    // golden image yet, and this is what becomes one.
    assert!(script.contains("-Dynamic"), "{script}");
    assert!(!script.contains("-Differencing"), "{script}");
    assert!(
        script.contains(&format!("-SizeBytes {BUILD_DISK_BYTES}")),
        "{script}"
    );
}

#[test]
fn both_dvds_are_attached_and_the_installer_boots_first() {
    let script = create();
    assert_eq!(script.matches("Add-VMDvdDrive").count(), 2, "{script}");
    assert!(script.contains(r"'C:\vm\iso\noprompt.iso'"), "{script}");
    assert!(
        script.contains(r"'C:\vm\build\windows\unattend.iso'"),
        "{script}"
    );
    // The first boot device is the install medium, found by its path rather
    // than by position: two DVD drives come back in whatever order the
    // cmdlet feels like.
    assert!(script.contains("-FirstBootDevice $dvd"), "{script}");
    assert!(script.contains("Select-Object -First 1"), "{script}");
    // And a build that could not attach it fails now rather than booting
    // into an empty firmware and waiting out the install deadline.
    assert!(script.contains("throw"), "{script}");
}

#[test]
fn every_build_script_names_a_vm_of_ours() {
    for script in [
        create(),
        probe_script(NAME),
        remove_keeping_disk_script(NAME),
    ] {
        assert!(script.contains(NAME), "{script}");
        // Never a blanket query or removal.
        assert!(!script.contains("Get-VM |"), "{script}");
    }
    assert_eq!(NAME, Image::Windows.vm_name());
}

#[test]
fn a_name_with_an_apostrophe_cannot_break_out_of_a_build_script() {
    let script = remove_keeping_disk_script("sunlit-e2e-o'brien");
    assert!(script.contains("'sunlit-e2e-o''brien'"), "{script}");
}

#[test]
fn removing_the_vm_keeps_the_disk_and_refuses_a_running_guest() {
    let script = remove_keeping_disk_script(NAME);
    assert!(script.contains("Remove-VM"), "{script}");
    // Remove-VM never deletes a VHDX, and nothing here may either: that
    // disk is the product.
    assert!(!script.contains("Remove-Item"), "{script}");
    assert!(!script.contains("Remove-VHD"), "{script}");
    assert!(script.contains("-ne 'Off'"), "{script}");
    assert!(script.contains("throw"), "{script}");
}

#[test]
fn the_probe_reads_state_boot_entry_and_address_in_one_go() {
    let script = probe_script(NAME);
    for marker in ["STATE=", "BOOT=", "IP=", scripts::QUERY_OK] {
        assert!(script.contains(marker), "{script}");
    }
    assert!(script.contains("Get-VMFirmware"), "{script}");
    assert!(script.contains("Get-VMNetworkAdapter"), "{script}");
    // `-f` is a string operator, not a parameter of Write-Output.
    assert!(!script.contains("\" -f "), "{script}");
    // Nothing is looked up by name, because a name that is not there is an
    // error record, and a suppressed error record still decides the exit
    // code.
    assert!(!script.contains("-VMName"), "{script}");
    assert!(
        !script.contains("-ErrorAction SilentlyContinue"),
        "{script}"
    );
}

#[test]
fn a_probe_is_read_from_its_marker_lines() {
    let probe = Probe::parse(
        "STATE=Running\nBOOT=Drive DVD Drive\nIP=fe80::1%5\nIP=169.254.3.4\nIP=172.28.144.5\nQUERY=ok\n",
    );
    assert!(probe.answered);
    assert!(probe.running());
    assert_eq!(probe.boot.as_deref(), Some("Drive DVD Drive"));
    assert_eq!(
        scripts::first_usable_ipv4(&probe.addresses),
        Some("172.28.144.5".to_owned())
    );
    assert_eq!(probe.guest(), Guest::Running);
}

#[test]
fn a_guest_that_is_not_running_is_reported_rather_than_resumed() {
    // A Hyper-V guest stays Running through the reboots an install
    // performs, so Off mid-install is the install having ended. The
    // heartbeat's resume and give-up arms answer a stopped QEMU machine,
    // which this path never has.
    let off = Probe::parse("STATE=Off\nQUERY=ok\n");
    assert!(off.answered);
    assert!(!off.running());
    assert_eq!(
        off.guest(),
        Guest::Off {
            state: "Off".to_owned()
        }
    );

    // A VM that is gone: the query ran and found nothing.
    let gone = Probe::parse("QUERY=ok\n");
    assert!(gone.answered);
    assert_eq!(gone.state, None);
    assert!(!gone.running());

    // A query that never ran, which looks the same in every way except the
    // marker. The build treats this as a failed probe rather than as a VM
    // that vanished, because only one of the two ends the install.
    let unanswered = Probe::parse("");
    assert!(!unanswered.answered);
    assert_eq!(unanswered.state, None);

    let mut trend = Trend::new();
    let action = trend.observe(&Sample {
        elapsed: Duration::from_secs(5),
        disk: 12 * 1024 * 1024 * 1024,
        guest: off.guest(),
        screen: None,
    });
    assert!(matches!(action, Action::Say(_)), "{action:?}");
}

#[test]
fn the_installer_needs_no_keypress_on_this_path() {
    // The whole of deviation 22's machinery is absent here, because the
    // media it boots has no prompt to answer.
    let script = create();
    assert!(!script.contains("send-key"), "{script}");
    assert!(!script.contains("qmp"), "{script}");
}

#[test]
fn the_unattend_cd_carries_the_shipped_files_and_the_two_generated_ones() {
    let dir = Scratch::new("unattend_cd");
    let template = dir.join("template");
    for relative in CD_FILES {
        let path = template.join(relative);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("temp tree");
        std::fs::write(&path, b"contents").expect("write");
    }
    let staging = dir.join("staging");
    stage_unattend_cd(&template, &staging, "ssh-ed25519 AAAA test\n").expect("staged");

    // Flat, because Windows Setup searches the root of the drive and the
    // bootstrap reads everything from beside itself.
    for name in [
        "Autounattend.xml",
        "bootstrap.ps1",
        "run-job.cmd",
        "session-ready.cmd",
        CD_AUTHORIZED_KEYS,
        CD_MARKER,
    ] {
        assert!(staging.join(name).is_file(), "{name} is not on the CD");
    }
    let key = std::fs::read_to_string(staging.join(CD_AUTHORIZED_KEYS)).expect("read");
    assert_eq!(key, "ssh-ed25519 AAAA test\n");
    assert_eq!(
        std::fs::read_to_string(staging.join(CD_MARKER)).expect("read"),
        CD_MARKER_CONTENT
    );

    // Staged again over the top: a rebuild must not leave a previous
    // build's key on the disc.
    stage_unattend_cd(&template, &staging, "ssh-ed25519 BBBB test").expect("staged again");
    let key = std::fs::read_to_string(staging.join(CD_AUTHORIZED_KEYS)).expect("read");
    assert_eq!(key, "ssh-ed25519 BBBB test\n");
}

/// The Rust list and the HCL template's `cd_files` block have to name the
/// same files: the Linux host builds this image from the template and the
/// Windows host from the constant, and a guest missing one of these files
/// fails an hour into an install for a reason nothing connects to a list.
///
/// This is the technique that caught the e1000 and virtio-net divergence in
/// the second validation round: where two artifacts must agree and only a
/// convention connects them, a test reads both.
#[test]
fn the_cd_carries_what_the_template_carries() {
    let hcl =
        std::fs::read_to_string(crate::store::repo_root().join("vm/windows/windows11.pkr.hcl"))
            .expect("the Windows template");

    let mut from_template = hcl_list(&hcl, "cd_files")
        .into_iter()
        .map(|entry| entry.replace("${path.root}/", ""))
        .collect::<Vec<_>>();
    let mut from_constant: Vec<String> = CD_FILES.iter().map(|f| (*f).to_owned()).collect();
    from_template.sort();
    from_constant.sort();
    assert_eq!(
        from_template, from_constant,
        "the template and CD_FILES name different files"
    );

    // And the two generated entries, which are `cd_content` there.
    let mut keys = hcl_content_keys(&hcl);
    let mut expected = vec![CD_AUTHORIZED_KEYS.to_owned(), CD_MARKER.to_owned()];
    keys.sort();
    expected.sort();
    assert_eq!(
        keys, expected,
        "the template generates different CD entries"
    );
    assert!(
        hcl.contains(CD_MARKER_CONTENT),
        "the marker's content differs"
    );
}

/// The two generated CD entries have four copies of their names between
/// them: this crate's constants, the HCL template's `cd_content` block, the
/// unattend file's first-logon command, and the bootstrap script that reads
/// them inside the guest. `the_cd_carries_what_the_template_carries` pins
/// the first two against each other; these are the other two, and nothing
/// but a convention connects any of them. A name that drifts fails an hour
/// into an install, and the failure names a missing file rather than a list.
#[test]
fn the_guest_looks_for_the_cd_entries_this_crate_writes() {
    let repo = crate::store::repo_root();
    let unattend = std::fs::read_to_string(repo.join("vm/windows/autounattend/Autounattend.xml"))
        .expect("the unattend file");
    let bootstrap = std::fs::read_to_string(repo.join("vm/windows/scripts/bootstrap.ps1"))
        .expect("the bootstrap script");

    // The first-logon command finds the disc by the marker file, because it
    // cannot know which drive letter Windows gave it.
    assert!(
        unattend.contains(CD_MARKER),
        "the unattend file looks for a marker this build does not write"
    );
    // And it runs the bootstrap off that disc under the flat name the CD
    // carries it under, not the path it has in the repo.
    for relative in CD_FILES {
        let flat = Path::new(relative)
            .file_name()
            .expect("a file name")
            .to_string_lossy()
            .into_owned();
        if flat == "Autounattend.xml" {
            // Setup finds this one itself, by searching the drive.
            continue;
        }
        assert!(
            unattend.contains(&flat) || bootstrap.contains(&flat),
            "nothing in the guest reads {flat}, so it is either dead weight \
             on the CD or read under another name"
        );
    }
    // The bootstrap copies the public key out of the disc by name.
    assert!(
        bootstrap.contains(CD_AUTHORIZED_KEYS),
        "the bootstrap reads a different key file than this build writes"
    );
}

/// The bootstrap probe means "the bootstrap has finished" only for as long
/// as this task is the last thing the bootstrap registers.
#[test]
fn the_bootstrap_probe_waits_for_the_last_thing_bootstrap_does() {
    let bootstrap =
        std::fs::read_to_string(crate::store::repo_root().join("vm/windows/scripts/bootstrap.ps1"))
            .expect("the bootstrap script");
    let last = bootstrap
        .rfind("Register-ScheduledTask")
        .expect("the bootstrap registers scheduled tasks");
    assert!(
        bootstrap[last..].contains(SESSION_READY_TASK),
        "the last task the bootstrap registers is not {SESSION_READY_TASK}, \
         so waiting for it no longer means the bootstrap has finished"
    );
    let command = bootstrap_done_command();
    assert!(command.contains(SESSION_READY_TASK), "{command}");
    assert!(command.contains(BOOTSTRAP_DONE_MARKER), "{command}");
    // cmd.exe is the guest's SSH shell, so this is batch and not
    // PowerShell.
    assert!(command.starts_with("schtasks "), "{command}");
}

#[test]
fn the_finalize_step_copies_the_script_in_and_runs_it_as_a_file() {
    // Encoded onto the command line it is about twelve kilobytes, and
    // cmd.exe truncates a command line at eight.
    let destination = finalize_destination();
    assert_eq!(destination, r"C:\sunlit-e2e\finalize.ps1");
    let command = finalize_command(&destination);
    assert!(
        command.contains("-File C:\\sunlit-e2e\\finalize.ps1"),
        "{command}"
    );
    assert!(command.contains("-ExecutionPolicy Bypass"), "{command}");
    assert!(!command.contains("-EncodedCommand"), "{command}");
    // The script it runs is the one the repo ships and the Packer path
    // provisions.
    assert!(
        crate::store::repo_root()
            .join("vm/windows")
            .join(FINALIZE_SCRIPT)
            .is_file()
    );
}

#[test]
fn the_shutdown_is_the_one_the_template_used() {
    let hcl =
        std::fs::read_to_string(crate::store::repo_root().join("vm/windows/windows11.pkr.hcl"))
            .expect("the Windows template");
    assert!(
        hcl.contains(SHUTDOWN_COMMAND),
        "the template shuts the guest down differently than this path does"
    );
}

#[test]
fn the_build_record_marks_a_build_and_owns_the_disk_a_teardown_deletes() {
    let store = Store::new("/srv/vm");
    let state = build_state(&store, Image::Windows);
    assert_eq!(state.reason, StartReason::Build);
    assert!(
        state.reason.label().contains("build"),
        "{}",
        state.reason.label()
    );
    assert!(state.is_ours());
    assert_eq!(state.provider_kind(), Some(ProviderKind::HyperV));
    // The disk the install writes into is the one `vm down` deletes: a
    // half-built image is worth nothing.
    assert_eq!(state.overlay, store.build_disk(Image::Windows));
    assert_ne!(state.overlay, store.overlay(Image::Windows));
    assert_eq!(state.ssh_user, hyperv::GUEST_USER);
    assert_eq!(state.ssh_port, 22);
    // Nothing of a QEMU guest applies.
    assert_eq!(state.pid, None);
    assert_eq!(state.qmp_port, None);
}

#[test]
fn the_manifest_records_the_mechanism_rather_than_a_packer_version() {
    let label = builder_label();
    assert!(label.contains("hyper-v"), "{label}");
    assert!(!label.contains("packer"), "{label}");
}

#[test]
fn what_is_still_running_is_named_along_with_how_to_reach_it() {
    let state = build_state(&Store::new("/srv/vm"), Image::Windows);
    let text = aftermath(&Presence::Registered, Image::Windows, &state);
    assert!(text.contains("sunlit-e2e-windows is still there"), "{text}");
    for hint in [
        "cargo xtask vm view windows",
        "cargo xtask vm ssh windows",
        "cargo xtask vm down windows",
    ] {
        assert!(text.contains(hint), "{text}");
    }
    // The word in front of the view line comes from the image, so this text
    // cannot be the one that calls a guest something the rest of the run
    // does not.
    for image in Image::ALL {
        let text = aftermath(&Presence::Registered, image, &state);
        let expected = format!("{}: cargo xtask vm view {image}", image.console_label());
        assert!(text.contains(&expected), "{text}");
    }

    // A VM that is not registered is not described as running, because a
    // hint to go and look at one is worse than none. And it is not
    // described as never created either: a VM that vanished mid-install
    // answers the same query the same way, and this text is on both paths.
    let gone = aftermath(&Presence::Gone, Image::Windows, &state);
    assert!(
        gone.contains("no VM called sunlit-e2e-windows is registered"),
        "{gone}"
    );
    assert!(!gone.contains("was not created"), "{gone}");
    assert!(!gone.contains("still there"), "{gone}");
    assert!(!gone.contains("vm view windows"), "{gone}");
    assert!(gone.contains("cargo xtask vm down windows"), "{gone}");

    // And a hypervisor that would not say says so, rather than picking one
    // of the two answers it does not have.
    let unknown = aftermath(
        &Presence::Unknown {
            why: "the Hyper-V script exited Some(1): access denied".to_owned(),
        },
        Image::Windows,
        &state,
    );
    assert!(unknown.contains("cannot be read from Hyper-V"), "{unknown}");
    assert!(unknown.contains("access denied"), "{unknown}");
    assert!(unknown.contains("cargo xtask vm status"), "{unknown}");
}

#[test]
fn a_state_query_says_which_of_the_three_answers_it_gave() {
    // The marker is the whole distinction: a query that found nothing and
    // one that never ran have the same missing STATE line.
    assert_eq!(
        presence_of(&Ok("STATE=Off\nQUERY=ok\n".to_owned())),
        Presence::Registered
    );
    assert_eq!(presence_of(&Ok("QUERY=ok\n".to_owned())), Presence::Gone);
    assert!(matches!(
        presence_of(&Ok(String::new())),
        Presence::Unknown { .. }
    ));
    assert!(matches!(
        presence_of(&Err("the Hyper-V script exited Some(1): nope".to_owned())),
        Presence::Unknown { .. }
    ));
}

/// The create script is one `powershell.exe` invocation with
/// `$ErrorActionPreference = 'Stop'` in front of it, so it ends at its first
/// failure and every statement after `New-VM` leaves a registered VM behind.
/// Its own `throw` for media that would not attach is one of those, and a
/// failure there used to return with the VM unnamed.
#[test]
fn a_create_that_failed_after_new_vm_names_the_vm_it_left_behind() {
    let runner = FakeRunner::new()
        .on(
            "New-VHD",
            CommandOutput::failed(1, "the installation media is not attached to the VM"),
        )
        .on("STATE=", CommandOutput::ok("STATE=Off\nQUERY=ok\n"));
    let store = Store::new("/srv/vm");
    let mut state = build_state(&store, Image::Windows);
    let error = create_and_install(
        &runner,
        &store,
        Image::Windows,
        &mut state,
        Path::new("vm/windows"),
        Path::new(r"C:\vm\iso\noprompt.iso"),
        Path::new(r"C:\vm\build\windows\unattend.iso"),
    )
    .expect_err("the create script failed");
    assert!(error.contains("is not attached to the VM"), "{error}");
    assert!(
        error.contains("sunlit-e2e-windows is still there"),
        "{error}"
    );
    assert!(error.contains("cargo xtask vm down windows"), "{error}");
    // The script's own `throw` is not Hyper-V refusing anything, and saying
    // so sent the reader looking at the hypervisor.
    assert!(!error.contains("Hyper-V refused"), "{error}");
}

#[test]
fn a_create_that_failed_before_new_vm_says_there_is_nothing_running() {
    let runner = FakeRunner::new()
        .on(
            "New-VHD",
            CommandOutput::failed(1, "there is not enough space on the disk"),
        )
        .on("STATE=", CommandOutput::ok("QUERY=ok\n"));
    let store = Store::new("/srv/vm");
    let mut state = build_state(&store, Image::Windows);
    let error = create_and_install(
        &runner,
        &store,
        Image::Windows,
        &mut state,
        Path::new("vm/windows"),
        Path::new("i.iso"),
        Path::new("u.iso"),
    )
    .expect_err("the create script failed");
    assert!(error.contains("not enough space"), "{error}");
    assert!(
        error.contains("no VM called sunlit-e2e-windows is registered"),
        "{error}"
    );
    assert!(!error.contains("still there"), "{error}");
}

#[test]
fn a_guest_that_is_starting_does_not_end_the_install_on_its_first_reading() {
    // `Start-VM` returns before the guest is Running, so one non-Running
    // reading is a machine on its way up. Two are an install that ended.
    let runner = FakeRunner::new().on("STATE=", CommandOutput::ok("STATE=Starting\nQUERY=ok\n"));
    let store = Store::new("/srv/vm");
    let mut state = build_state(&store, Image::Windows);
    let error = watch_install(&runner, &store, Image::Windows, &mut state, Duration::ZERO)
        .expect_err("a guest that never runs ends the install");
    assert!(error.contains("Starting"), "{error}");
    assert!(error.contains("2 readings in a row"), "{error}");
    assert!(
        runner.calls().len() >= NOT_RUNNING_SAMPLES as usize,
        "the first reading has to have been tolerated: {:?}",
        runner.calls()
    );
}

#[test]
fn a_vm_that_vanished_mid_install_is_not_reported_as_one_that_was_never_created() {
    // Both ends of a build reach `Presence::Gone` through the one map_err
    // in `create_and_install`: a create that registered nothing, and an
    // install whose VM disappeared under it. The text is composed here the
    // way that map_err composes it, and it may not assert a history no
    // query can read.
    let runner = FakeRunner::new().on("STATE=", CommandOutput::ok("QUERY=ok\n"));
    let store = Store::new("/srv/vm");
    let mut state = build_state(&store, Image::Windows);
    let error = watch_install(&runner, &store, Image::Windows, &mut state, Duration::ZERO)
        .expect_err("a VM that is not registered ends the install");
    assert!(error.contains("is no longer registered"), "{error}");

    let whole = format!(
        "{error}\n{}",
        aftermath(&presence(&runner, &state.vm_name), Image::Windows, &state)
    );
    assert!(!whole.contains("was not created"), "{whole}");
    assert!(
        whole.contains("no VM called sunlit-e2e-windows is registered"),
        "{whole}"
    );
}

#[test]
fn a_shutdown_reading_that_never_ran_is_not_a_vm_that_vanished() {
    // The one query site that was not making departure 35's distinction. A
    // VM that vanished mid-shutdown means the install's disk is gone; a
    // query that did not run means nothing at all, and treating the second
    // as the first would report a lost build for a hiccup.
    assert_eq!(shutting("STATE=Off\nQUERY=ok\n"), Shutting::Off);
    assert_eq!(
        shutting("STATE=Running\nQUERY=ok\n"),
        Shutting::Waiting("Running".to_owned())
    );
    assert_eq!(shutting("QUERY=ok\n"), Shutting::Gone);
    assert_eq!(shutting(""), Shutting::Unreadable);
    assert_eq!(shutting("STATE=Off\n"), Shutting::Unreadable);
}

#[test]
fn a_build_that_worked_leaves_no_leftovers_behind_it() {
    let dir = Scratch::new("build_leftovers");
    std::fs::create_dir_all(dir.join(UNATTEND_STAGING)).expect("temp tree");
    std::fs::write(dir.join(UNATTEND_STAGING).join("Autounattend.xml"), b"x").expect("write");
    std::fs::write(dir.join(UNATTEND_ISO), b"iso").expect("write");
    // Anything else in there is somebody's diagnostics and is left alone.
    std::fs::write(dir.join("packer.log"), b"log").expect("write");

    clean_up_build_dir(&dir);
    assert!(!dir.join(UNATTEND_STAGING).exists());
    assert!(!dir.join(UNATTEND_ISO).exists());
    assert!(dir.join("packer.log").is_file());
}

/// The entries of an HCL list assignment, as written.
fn hcl_list(hcl: &str, key: &str) -> Vec<String> {
    let start = hcl
        .find(&format!("{key} = ["))
        .unwrap_or_else(|| panic!("the template has no {key} block"));
    let open = hcl[start..].find('[').expect("an opening bracket") + start;
    let close = hcl[open..].find(']').expect("a closing bracket") + open;
    hcl[open + 1..close]
        .split(',')
        .map(|entry| entry.trim().trim_matches('"').to_owned())
        .filter(|entry| !entry.is_empty())
        .collect()
}

/// The keys of an HCL map assignment.
fn hcl_content_keys(hcl: &str) -> Vec<String> {
    let start = hcl
        .find("cd_content = {")
        .expect("the template has no cd_content block");
    let open = hcl[start..].find('{').expect("an opening brace") + start;
    let close = hcl[open..].find('}').expect("a closing brace") + open;
    hcl[open + 1..close]
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let (key, _) = line.split_once('=')?;
            Some(key.trim().trim_matches('"').to_owned())
        })
        .filter(|key| !key.is_empty())
        .collect()
}
