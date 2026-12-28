use super::*;
use crate::provider::target::Image;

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
