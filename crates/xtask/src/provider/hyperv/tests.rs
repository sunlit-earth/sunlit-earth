use super::*;
use crate::provider::Provider as _;
use crate::provider::target::ProviderKind;
use crate::test_support::Scratch;

/// The create script for the Windows desktop guest, which is what most of
/// the cases below are about.
fn windows_create_script(console: (u32, u32)) -> String {
    create_script(
        "sunlit-e2e-windows",
        "g.vhdx",
        "o.vhdx",
        console,
        crate::provider::resources_for(Image::Windows),
    )
}
use crate::runner::CommandOutput;
use crate::runner::fake::FakeRunner;
use crate::store::state::{RunState, StartReason};

/// What the state query answers decides whether a wait keeps going, and
/// only a verdict may end one: `Off` and "not registered" are verdicts,
/// while `Starting` is a guest on its way and a failed query is an
/// unknown, not a death.
#[test]
fn only_a_guest_that_is_off_or_gone_is_defunct() {
    let store = Store::new(r"C:\vm");
    let state = || {
        RunState::new(
            Image::Windows,
            ProviderKind::HyperV,
            PathBuf::from(r"C:\vm\run\windows\overlay.vhdx"),
            StartReason::Run,
            0,
        )
    };
    let verdict = |answer: &str| {
        let runner = FakeRunner::new().on(
            "STATE=$($vm.State)",
            CommandOutput::ok(format!("{answer}\n{QUERY_OK}\n")),
        );
        HypervProvider::new(&runner, &store, HostOs::Windows).defunct(&state())
    };

    let off = verdict("STATE=Off").expect("Off is a verdict");
    assert!(off.contains("stopped rather than booted"), "{off}");
    let gone = verdict("").expect("an unregistered VM is a verdict");
    assert!(gone.contains("no longer registered"), "{gone}");
    assert_eq!(verdict("STATE=Starting"), None);
    assert_eq!(verdict("STATE=Running"), None);

    // A query that failed is an unknown: the wait keeps going, bounded by
    // its own timeout, rather than being ended on a guess.
    let runner = FakeRunner::new();
    assert_eq!(
        HypervProvider::new(&runner, &store, HostOs::Windows).defunct(&state()),
        None
    );
}

#[test]
fn the_vm_is_a_differencing_child_of_the_golden_image() {
    let script = create_script(
        "sunlit-e2e-windows",
        r"C:\vm\images\windows\golden.vhdx",
        r"C:\vm\run\windows\overlay.vhdx",
        (1920, 1080),
        crate::provider::resources_for(Image::Windows),
    );
    assert!(script.contains("-Differencing"), "{script}");
    assert!(
        script.contains(r"-ParentPath 'C:\vm\images\windows\golden.vhdx'"),
        "{script}"
    );
    // Nothing in here may write to the golden image.
    assert!(!script.contains("Set-VHD"), "{script}");
}

/// The two settings that close the connection dialog, and the shape the file
/// has to have for `vmconnect` to read it at all.
#[test]
fn the_saved_connection_settings_answer_the_dialog() {
    let text = vmconnect_settings("sunlit-e2e-windows", (1920, 1080));
    assert!(text.starts_with("<?xml version="), "{text}");
    assert!(
        text.contains("<Microsoft.Virtualization.Client.RdpOptions>"),
        "{text}"
    );
    for name in ["SavedConfigExists", "SaveButtonChecked"] {
        let setting = format!("<setting name=\"{name}\" type=\"System.Boolean\">");
        let at = text.find(&setting).expect("the setting is there");
        assert!(
            text[at..].starts_with(&format!("{setting}\n            <value>True</value>")),
            "{name} is what stops the dialog opening: {text}"
        );
    }
    assert!(text.contains("<value>1920, 1080</value>"), "{text}");
    assert!(text.contains("<value>sunlit-e2e-windows</value>"), "{text}");
    // The server named in the file is the one vmconnect is started against,
    // rather than a second spelling of the same machine.
    assert!(
        text.contains(&format!("<value>{VMCONNECT_SERVER}</value>")),
        "{text}"
    );
    // Nothing of the host's is handed to a guest that will be discarded.
    for shared in [
        "RedirectedDrives",
        "RedirectedUsbDevices",
        "RedirectedPnpDevices",
    ] {
        let setting = format!("<setting name=\"{shared}\" type=\"System.String\">");
        let at = text.find(&setting).expect("the setting is there");
        assert!(
            text[at..].starts_with(&format!("{setting}\n            <value></value>")),
            "{shared} should be empty: {text}"
        );
    }
}

/// The name is the VM's identifier in upper case, in the roaming profile:
/// all three are what `vmconnect` itself looks for.
///
/// Compared as components rather than as one string. Only a Windows host
/// ever writes this file, but the suite is compiled and run on Linux too,
/// and the separator `Path::join` puts between these five directories is the
/// host's own.
#[test]
fn the_settings_file_is_named_after_the_vm_identifier() {
    let app_data = Path::new(r"C:\Users\me\AppData\Roaming");
    let path = vmconnect_settings_path(app_data, "2333c8fa-26e0-41a5-9023-f95fffcc1c53");
    let expected = ["Microsoft", "Windows", "Hyper-V", "Client", "1.0"]
        .iter()
        .fold(PathBuf::new(), |acc, part| acc.join(part))
        .join("vmconnect.rdp.2333C8FA-26E0-41A5-9023-F95FFFCC1C53.config");
    assert_eq!(path.strip_prefix(app_data), Ok(expected.as_path()));
}

#[test]
fn the_vm_identifier_comes_out_of_the_query() {
    assert!(
        id_script("sunlit-e2e-windows").contains("$vm.Id"),
        "the query asks for it"
    );
    assert_eq!(
        parse_id(&format!(
            "ID=2333c8fa-26e0-41a5-9023-f95fffcc1c53\n{QUERY_OK}\n"
        )),
        Some("2333c8fa-26e0-41a5-9023-f95fffcc1c53".to_owned())
    );
    // A guest that has gone away prints the marker and nothing else.
    assert_eq!(parse_id(&format!("{QUERY_OK}\n")), None);
    assert_eq!(parse_id("ID=\n"), None);
}

#[test]
fn the_vm_is_generation_two_because_windows_11_needs_uefi() {
    let script = windows_create_script((1920, 1080));
    assert!(script.contains("-Generation 2"), "{script}");
    assert!(script.contains("-EnableSecureBoot Off"), "{script}");
    assert!(script.contains("FirstBootDevice"), "{script}");
}

#[test]
fn the_vm_uses_the_switch_every_client_windows_has() {
    let script = windows_create_script((1920, 1080));
    assert!(script.contains("-SwitchName 'Default Switch'"), "{script}");
    assert!(!script.contains("New-VMSwitch"), "{script}");
}

#[test]
fn the_vm_never_starts_itself_or_takes_checkpoints() {
    let script = windows_create_script((1920, 1080));
    assert!(
        script.contains("-AutomaticCheckpointsEnabled $false"),
        "{script}"
    );
    assert!(script.contains("-AutomaticStartAction Nothing"), "{script}");
}

/// The two kinds of guest get opposite advice, and each has to get its own.
#[test]
fn what_the_console_offers_depends_on_whether_the_guest_was_handed_over() {
    let handed_over = view_note(Target::Windows, true);
    assert!(handed_over.contains("resized"), "{handed_over}");
    assert!(handed_over.contains("tester"), "{handed_over}");
    assert!(handed_over.contains("no password"), "{handed_over}");

    let not = view_note(Target::Windows, false);
    assert!(not.contains("no enhanced session"), "{not}");
    assert!(not.contains("asks for nothing"), "{not}");
    // Not a word about leaving the password blank: there is none to leave
    // blank in a guest that was never handed over.
    assert!(!not.contains("leave that field empty"), "{not}");
    // And the case where the sentence above is wrong is covered, from the
    // shared constant rather than in words of its own.
    assert!(not.contains(CREDENTIAL_DIALOG_CAVEAT), "{not}");
}

/// The override can put the Linux guest on this hypervisor, and every
/// sentence about accounts, blank passwords and Remote Desktop Services is
/// about the Windows guest's hand-over, which that guest never gets.
#[test]
fn a_linux_guest_on_this_hypervisor_is_not_described_as_a_windows_one() {
    for handed_over in [false, true] {
        let text = view_note(Target::Linux, handed_over);
        assert!(text.contains("linux"), "{text}");
        assert!(text.contains("basic console session"), "{text}");
        assert!(!text.contains("tester"), "{text}");
        assert!(!text.contains("leave that field empty"), "{text}");
        assert!(!text.contains(CREDENTIAL_DIALOG_CAVEAT), "{text}");
        assert!(!text.contains("Remote Desktop Services"), "{text}");
    }
}

/// The advice is safe whichever guest is reading it; the explanation is a
/// guess, so it may not read as a diagnosis. Three guests reach this text
/// and only one of them has a stale golden image behind it.
#[test]
fn the_credential_dialog_caveat_advises_before_it_explains_and_names_every_cause() {
    let text = CREDENTIAL_DIALOG_CAVEAT;
    let advice = text.find("cancel it rather than signing in").expect(text);
    let cause = text.find("more than one cause").expect(text);
    assert!(advice < cause, "{text}");
    // The common one, with the command that ends it.
    assert!(
        text.contains("cargo xtask vm build-image windows"),
        "{text}"
    );
    // And the two it would misdiagnose: a hand-over that got as far as the
    // service, and a build guest, whose reader is running that command
    // already and has no image to rebuild.
    assert!(text.contains("failed before the guest confirmed"), "{text}");
    assert!(text.contains("still being installed"), "{text}");
}

/// The predicate that decides what gets deleted out of the user's roaming
/// profile, against the neighbours it has to leave alone.
#[test]
fn only_a_settings_document_naming_our_vm_is_ours_to_delete() {
    let ours = vmconnect_settings("sunlit-e2e-windows", (1920, 1080));
    assert!(is_our_settings(
        "vmconnect.rdp.2333C8FA-26E0-41A5-9023-F95FFFCC1C53.config",
        &ours,
        "sunlit-e2e-windows"
    ));
    // The same file, asked about the other target's VM.
    assert!(!is_our_settings(
        "vmconnect.rdp.2333C8FA-26E0-41A5-9023-F95FFFCC1C53.config",
        &ours,
        "sunlit-e2e-linux"
    ));
    // Somebody else's guest, with its own settings in the same directory.
    let theirs = vmconnect_settings("dev-box", (1024, 768));
    assert!(!is_our_settings(
        "vmconnect.rdp.9E1B0A77-0000-0000-0000-000000000001.config",
        &theirs,
        "sunlit-e2e-windows"
    ));
    // vmconnect's own settings, which are not per VM and not ours.
    assert!(!looks_like_settings("vmconnect.config"));
    assert!(!is_our_settings(
        "vmconnect.config",
        &ours,
        "sunlit-e2e-windows"
    ));
    // A truncated file that never got as far as naming a VM.
    assert!(!is_our_settings(
        "vmconnect.rdp.2333C8FA-26E0-41A5-9023-F95FFFCC1C53.config",
        "<?xml version=\"1.0\"?>",
        "sunlit-e2e-windows"
    ));
}

/// What the sweep does to a real directory, on both of its call paths.
#[test]
fn the_sweep_takes_our_stale_files_and_leaves_everything_else() {
    let app_data = Scratch::new("vmconnect_settings");
    let dir = vmconnect_settings_dir(&app_data);
    std::fs::create_dir_all(&dir).expect("temp tree");

    let current = vmconnect_settings_path(&app_data, "2333c8fa-0000-0000-0000-000000000001");
    let stale = vmconnect_settings_path(&app_data, "2333c8fa-0000-0000-0000-000000000002");
    let ours = vmconnect_settings("sunlit-e2e-windows", (1920, 1080));
    std::fs::write(&current, &ours).expect("write");
    std::fs::write(&stale, &ours).expect("write");

    let foreign = vmconnect_settings_path(&app_data, "aaaaaaaa-0000-0000-0000-000000000003");
    std::fs::write(&foreign, vmconnect_settings("dev-box", (1024, 768))).expect("write");
    let unrelated = dir.join("vmconnect.config");
    std::fs::write(&unrelated, "<configuration/>").expect("write");

    // Before a console opens: the file about to be used stays.
    forget_settings(&app_data, "sunlit-e2e-windows", Some(&current));
    assert!(current.is_file(), "the file this boot wrote");
    assert!(!stale.exists(), "the file an earlier boot left");
    assert!(foreign.is_file(), "another VM's settings");
    assert!(unrelated.is_file(), "vmconnect's own settings");

    // The name is what identifies the file to keep, on a file system where
    // two spellings of it are one file.
    let lower = dir.join(
        current
            .file_name()
            .and_then(|name| name.to_str())
            .expect("a name")
            .to_lowercase(),
    );
    forget_settings(&app_data, "sunlit-e2e-windows", Some(&lower));
    assert!(current.is_file(), "the same file under another spelling");

    // And when the VM goes, there is nothing left to keep it for.
    forget_settings(&app_data, "sunlit-e2e-windows", None);
    assert!(
        !current.exists(),
        "the VM is gone, so its settings are litter"
    );
    assert!(foreign.is_file(), "another VM's settings");
    assert!(unrelated.is_file(), "vmconnect's own settings");
}

/// The console has to be sized before the VM starts, because the cmdlet
/// refuses to run against one that is on.
#[test]
fn the_console_is_sized_in_the_create_script() {
    let script = windows_create_script((1920, 1080));
    assert!(
        script.contains(
            "Set-VMVideo -VMName 'sunlit-e2e-windows' -ResolutionType Single \
             -HorizontalResolution 1920 -VerticalResolution 1080"
        ),
        "{script}"
    );
    let video = script.find("Set-VMVideo").expect("the video line is there");
    let start = script.find("New-VM").expect("the VM is created");
    assert!(video > start, "{script}");
    // `Maximum` leaves the guest to pick, and what it picks is 1024x768.
    assert!(!script.contains("-ResolutionType Maximum"), "{script}");
}

/// The largest mode that fits, and no larger than the screen it will be
/// shown on.
#[test]
fn the_console_grows_to_the_host_screen_and_no_further() {
    // The 3440x1440 ultrawide this was written on, where the largest mode
    // fits with room to spare.
    assert_eq!(console_resolution(None, Some((3440, 1400))), (1920, 1080));
    // A 1080p screen, where it does not: 1080 plus the window's own
    // furniture is taller than the screen, and 1600x900 is the next one
    // down that fits.
    assert_eq!(console_resolution(None, Some((1920, 1040))), (1600, 900));
    // A 1366x768 panel has room for none of the larger modes, so it keeps
    // what a guest would have picked for itself.
    assert_eq!(console_resolution(None, Some((1366, 728))), (1024, 768));
    // A screen size nobody could read is not a licence to guess.
    assert_eq!(console_resolution(None, None), CONSOLE_MODES[0]);
    // An explicit request wins, including one bigger than any mode here.
    assert_eq!(
        console_resolution(Some((2560, 1440)), Some((1366, 728))),
        (2560, 1440)
    );
}

/// The query and its parser are two halves of one thing, and the half that
/// can be checked here is that the parser reads what the script prints.
#[test]
fn the_work_area_query_and_its_parser_agree() {
    let script = work_area_script();
    assert!(script.contains(WORK_AREA_MARK), "{script}");
    assert_eq!(
        parse_work_area(&format!("noise\n{WORK_AREA_MARK}3440x1400\n")),
        Some((3440, 1400))
    );
    // A host with no screen prints no marker, which is not a failure.
    assert_eq!(parse_work_area("nothing here"), None);
    assert_eq!(parse_work_area(&format!("{WORK_AREA_MARK}wide")), None);
}

#[test]
fn every_script_names_a_vm_of_ours() {
    let name = Image::Windows.vm_name();
    for script in [
        create_script(
            &name,
            "g",
            "o",
            (1920, 1080),
            crate::provider::resources_for(Image::Windows),
        ),
        state_script(&name),
        address_script(&name),
        destroy_script(&name),
    ] {
        assert!(script.contains("sunlit-e2e-windows"), "{script}");
    }
}

/// Decision 2 bounds a stop at sixty seconds, and on this side the bound has
/// to be in the script: `Stop-VM` without `-AsJob` blocks for as long as
/// Hyper-V feels like, and a grace that only starts after that is not a
/// grace. The turn-off keeps the VM, which is the difference from `destroy`.
#[test]
fn the_shutdown_request_carries_its_own_grace_and_the_turn_off_keeps_the_vm() {
    let script = shutdown_script(
        "sunlit-e2e-windows-builder",
        crate::provider::SHUTDOWN_GRACE,
    );
    assert!(script.contains("-AsJob"), "{script}");
    assert!(
        script.contains(&format!(
            "Wait-Job -Timeout {}",
            crate::provider::SHUTDOWN_GRACE.as_secs()
        )),
        "{script}"
    );
    assert!(!script.contains("-TurnOff"), "{script}");
    assert!(!script.contains("Remove-VM"), "{script}");

    let cut = turn_off_script("sunlit-e2e-windows-builder");
    assert!(cut.contains("-TurnOff"), "{cut}");
    assert!(!cut.contains("Remove-VM"), "{cut}");
}

#[test]
fn a_name_with_an_apostrophe_cannot_break_out_of_the_script() {
    let script = destroy_script("sunlit-e2e-o'brien");
    assert!(script.contains("'sunlit-e2e-o''brien'"), "{script}");
}

#[test]
fn destroying_stops_first_and_removes_only_what_exists() {
    let script = destroy_script("sunlit-e2e-windows");
    assert!(
        script.contains("$_.Name -eq 'sunlit-e2e-windows'"),
        "{script}"
    );
    assert!(script.contains("if ($vm)"), "{script}");
    assert!(script.contains("-TurnOff -Force"), "{script}");
    // Never a blanket removal: both cmdlets that change anything name the
    // VM, so no pipeline can widen what they act on.
    assert!(
        script.contains("Stop-VM -Name 'sunlit-e2e-windows'"),
        "{script}"
    );
    assert!(
        script.contains("Remove-VM -Name 'sunlit-e2e-windows'"),
        "{script}"
    );
}

/// `Get-VM -Name X` for a VM that does not exist writes an error record,
/// and `-ErrorAction SilentlyContinue` hides the record while leaving
/// `powershell.exe` exiting 1. Measured on 2026-08-20: it is what ended the
/// first live Windows image build one step from success, after the guest had
/// installed, finalized, and shut down. So no query names a VM to the
/// cmdlet any more, and every one of them says whether it ran.
#[test]
fn no_query_asks_for_a_vm_by_name_or_hides_an_error_behind_an_exit_code() {
    for script in [
        state_script("sunlit-e2e-windows"),
        address_script("sunlit-e2e-windows"),
        destroy_script("sunlit-e2e-windows"),
    ] {
        assert!(
            !script.contains("Get-VM -Name"),
            "a by-name lookup makes a missing VM an error: {script}"
        );
        assert!(
            !script.contains("-ErrorAction SilentlyContinue"),
            "a suppressed error still decides the exit code: {script}"
        );
        assert!(
            script.contains(QUERY_OK),
            "a query has to say it ran: {script}"
        );
    }
    // And a by-name lookup of the network adapter would do the same, so the
    // VM object is handed over instead.
    assert!(!address_script("vm").contains("Get-VMNetworkAdapter -VMName"));
}

#[test]
fn a_query_that_did_not_run_is_told_from_one_that_found_nothing() {
    // Both come back with no STATE line. Only the marker separates "there
    // is no such VM" from "the cmdlets never got that far", and a teardown
    // may not confuse the two: one means the disk is safe to delete and the
    // other means nothing is known about the guest holding it.
    assert!(answered("QUERY=ok\n"));
    assert!(answered("STATE=Running\nQUERY=ok"));
    assert!(!answered(""));
    assert!(!answered("STATE=Running\n"));
    assert!(!answered("Get-VM : access denied\n"));
}

#[test]
fn the_scripts_interpolate_rather_than_format() {
    // `Write-Output "..." -f $x` is not PowerShell: -f is a string
    // operator, not a parameter, and Write-Output rejects it.
    for script in [state_script("vm"), address_script("vm")] {
        assert!(!script.contains("\" -f "), "{script}");
    }
    assert!(state_script("vm").contains("$($vm.State)"));
}

#[test]
fn the_state_is_read_from_the_marker_line() {
    assert_eq!(parse_state("STATE=Running\n"), Some("Running".to_owned()));
    assert_eq!(parse_state("noise\nSTATE=Off"), Some("Off".to_owned()));
    assert_eq!(parse_state(""), None);
    assert_eq!(parse_state("Get-VM : not found"), None);
}

#[test]
fn addresses_are_read_from_the_marker_lines() {
    let out = "IP=fe80::1%5\nIP=192.168.1.20\nIP=\n";
    assert_eq!(
        parse_addresses(out),
        vec!["fe80::1%5".to_owned(), "192.168.1.20".to_owned()]
    );
    assert_eq!(parse_addresses(""), [] as [String; 0]);
}

#[test]
fn only_a_real_ipv4_address_counts_as_reachable() {
    let boot = vec![
        "fe80::215:5dff:fe00:1%12".to_owned(),
        "169.254.10.2".to_owned(),
    ];
    assert_eq!(first_usable_ipv4(&boot), None);

    let ready = vec![
        "fe80::215:5dff:fe00:1%12".to_owned(),
        "169.254.10.2".to_owned(),
        "172.28.144.5".to_owned(),
    ];
    assert_eq!(first_usable_ipv4(&ready), Some("172.28.144.5".to_owned()));
    assert_eq!(first_usable_ipv4(&[]), None);
}

fn dhcp_answer(state: &str, address: &str) -> CommandOutput {
    CommandOutput::ok(format!("DHCP={state}\nDHCP_ADDRESS={address}\n"))
}

fn run_state() -> RunState {
    RunState::new(
        Image::Windows,
        ProviderKind::HyperV,
        PathBuf::from(r"C:\vm\run\windows\overlay.vhdx"),
        StartReason::Run,
        0,
    )
}

#[test]
fn the_switch_dhcp_answer_is_read_from_the_marker_lines() {
    let listening = "172.22.48.1".to_owned();
    assert_eq!(
        parse_switch_dhcp("DHCP=listening\nDHCP_ADDRESS=172.22.48.1\n"),
        SwitchDhcp::Listening { address: listening }
    );
    assert_eq!(
        parse_switch_dhcp("DHCP=silent\r\nDHCP_ADDRESS=172.22.48.1\r\n"),
        SwitchDhcp::Silent {
            address: "172.22.48.1".to_owned()
        }
    );
    // Without an address there is no switch to have an opinion about.
    assert_eq!(
        parse_switch_dhcp("DHCP=silent\nDHCP_ADDRESS=\n"),
        SwitchDhcp::Unknown
    );
    assert_eq!(parse_switch_dhcp("DHCP=unknown\n"), SwitchDhcp::Unknown);
    assert_eq!(parse_switch_dhcp(""), SwitchDhcp::Unknown);
}

#[test]
fn the_switch_dhcp_probe_asks_the_switch_the_guest_is_on_and_changes_nothing() {
    assert!(SWITCH_DHCP_PROBE.contains(&format!("'vEthernet ({SWITCH})'")));
    assert!(SWITCH_DHCP_PROBE.contains("LocalPort -eq 67"));
    for forbidden in ["Set-", "Restart-", "Stop-", "Start-", "New-", "Remove-"] {
        assert!(
            !SWITCH_DHCP_PROBE.contains(forbidden),
            "the probe must be read-only: {forbidden}"
        );
    }
    let script = switch_dhcp_script();
    assert!(script.contains("DHCP=$dhcpState"), "{script}");
    assert!(script.contains("DHCP_ADDRESS=$dhcpAddress"), "{script}");
}

/// A start on a host whose switch serves no DHCP would wait five minutes
/// for an address that cannot come, so it is refused before the guest is
/// started.
#[test]
fn a_start_is_refused_while_the_switch_serves_no_dhcp() {
    let store = Store::new(r"C:\vm");
    let runner = FakeRunner::new()
        .on("DHCP=$dhcpState", dhcp_answer("silent", "172.22.48.1"))
        .on("Start-VM", CommandOutput::ok(""));
    let error = HypervProvider::new(&runner, &store, HostOs::Windows)
        .start(&mut run_state())
        .expect_err("refused");
    assert!(error.contains("172.22.48.1:67"), "{error}");
    assert!(error.contains("Restart-Service hns"), "{error}");
    assert!(
        !runner.calls().iter().any(|call| call.contains("Start-VM")),
        "the guest was started anyway"
    );
}

/// Only a definite answer refuses a start: a query that failed, or a host
/// with no address on the switch, is no evidence of a fault.
#[test]
fn a_start_goes_ahead_when_dhcp_listens_or_the_question_has_no_answer() {
    let store = Store::new(r"C:\vm");
    let address = CommandOutput::ok(format!("IP=172.22.48.7\n{QUERY_OK}\n"));
    for dhcp in [
        Some(dhcp_answer("listening", "172.22.48.1")),
        Some(dhcp_answer("unknown", "")),
        None,
    ] {
        let mut runner = FakeRunner::new()
            .on("Start-VM", CommandOutput::ok(""))
            .on("Get-VMNetworkAdapter", address.clone());
        if let Some(dhcp) = dhcp {
            runner = runner.on("DHCP=$dhcpState", dhcp);
        }
        let mut state = run_state();
        HypervProvider::new(&runner, &store, HostOs::Windows)
            .start(&mut state)
            .expect("started");
        assert_eq!(state.ssh_host, "172.22.48.7");
    }
}

#[test]
fn a_guest_left_with_a_self_assigned_address_is_told_apart_from_a_slow_one() {
    let store = Store::new(r"C:\vm");
    let self_assigned = CommandOutput::ok(format!(
        "IP=169.254.131.218\nIP=fe80::f108:adae:32da:9df0\n{QUERY_OK}\n"
    ));
    let wait = |runner: &FakeRunner| {
        HypervProvider::new(runner, &store, HostOs::Windows)
            .wait_for_address("sunlit-e2e-windows", Duration::ZERO)
            .expect_err("no usable address")
    };

    let runner = FakeRunner::new()
        .on("Get-VMNetworkAdapter", self_assigned.clone())
        .on("DHCP=$dhcpState", dhcp_answer("silent", "172.22.48.1"));
    let error = wait(&runner);
    assert!(error.contains("169.254.131.218"), "{error}");
    assert!(error.contains("Restart-Service hns"), "{error}");

    let runner = FakeRunner::new()
        .on("Get-VMNetworkAdapter", self_assigned)
        .on("DHCP=$dhcpState", dhcp_answer("listening", "172.22.48.1"));
    let error = wait(&runner);
    assert!(error.contains("169.254.131.218"), "{error}");
    assert!(error.contains("ipconfig /all"), "{error}");
    assert!(!error.contains("Restart-Service"), "{error}");

    let runner = FakeRunner::new().on(
        "Get-VMNetworkAdapter",
        CommandOutput::ok(format!("{QUERY_OK}\n")),
    );
    let error = wait(&runner);
    assert!(error.contains("not reachable"), "{error}");
    assert!(!error.contains("DHCP"), "{error}");
}
