use super::*;

const PROBE_JSON: &str = r#"{
        "caption": "Microsoft Windows 11 Pro",
        "version": "10.0.26200",
        "sku": 48,
        "hypervisor_present": true,
        "virtualization_firmware_enabled": null,
        "features": "Microsoft-Hyper-V-All=1;HypervisorPlatform=2",
        "vmms_state": "Running",
        "in_hyperv_admins": true,
        "elevated": false,
        "wsl_raw": "  NAME            STATE           VERSION\r\n* Ubuntu-22.04    Stopped         2\r\n  docker-desktop  Running         2\r\n",
        "free_bytes": 274877906944,
        "machine_path": "C:\\Windows\\system32;C:\\Program Files\\qemu\\",
        "switch_dhcp": "silent",
        "switch_dhcp_address": "172.22.48.1"
    }"#;

#[test]
fn the_probe_output_parses_into_facts() {
    let (facts, free) = parse_windows_facts(PROBE_JSON).expect("valid probe output");
    assert_eq!(facts.caption, "Microsoft Windows 11 Pro");
    assert_eq!(facts.sku, 48);
    assert!(facts.hypervisor_present);
    assert_eq!(facts.virtualization_firmware_enabled, None);
    assert_eq!(facts.feature(FEATURE_HYPERV), FeatureState::Enabled);
    assert_eq!(facts.feature(FEATURE_WHPX), FeatureState::Disabled);
    assert_eq!(facts.vmms_state.as_deref(), Some("Running"));
    assert!(facts.in_hyperv_admins);
    assert!(!facts.elevated);
    assert_eq!(free, Some(274_877_906_944));
    assert_eq!(facts.distro(WSL_DISTRO).map(|d| d.version), Some(2));
    assert_eq!(
        facts.switch_dhcp,
        SwitchDhcp::Silent {
            address: "172.22.48.1".to_owned()
        }
    );
}

/// A probe from before the DHCP question, or one whose answer was lost,
/// is no evidence about the switch either way.
#[test]
fn a_probe_without_the_dhcp_answer_reads_as_unknown() {
    let json = r#"{"caption": "Microsoft Windows 11 Pro", "sku": 48}"#;
    let (facts, _) = parse_windows_facts(json).expect("valid probe output");
    assert_eq!(facts.switch_dhcp, SwitchDhcp::Unknown);
}

#[test]
fn path_membership_ignores_case_and_a_trailing_separator() {
    let (facts, _) = parse_windows_facts(PROBE_JSON).expect("valid probe output");
    assert!(facts.path_contains(r"C:\Program Files\qemu"));
    assert!(facts.path_contains(r"c:\program files\qemu\"));
    assert!(!facts.path_contains(r"C:\Program Files\packer"));
    assert!(!WindowsFacts::default().path_contains(r"C:\Program Files\qemu"));
}

#[test]
fn an_unasked_feature_reads_as_unknown_rather_than_absent() {
    let (facts, _) = parse_windows_facts(PROBE_JSON).expect("valid");
    assert_eq!(facts.feature("Containers"), FeatureState::Unknown);
}

#[test]
fn a_probe_that_returned_nothing_useful_is_an_error_not_a_default() {
    assert!(parse_windows_facts("").is_err());
    assert!(parse_windows_facts("Get-CimInstance : Access denied").is_err());
}

#[test]
fn a_probe_missing_fields_still_parses_with_defaults() {
    let (facts, free) = parse_windows_facts(r#"{"caption":"Windows"}"#).expect("defaults");
    assert_eq!(facts.caption, "Windows");
    assert!(!facts.hypervisor_present);
    assert_eq!(free, None);
    assert_eq!(facts.wsl_distros, [] as [WslDistro; 0]);
}

#[test]
fn a_feature_query_that_failed_is_unknown_rather_than_absent() {
    // "absent" reads as "this edition of Windows cannot do it", which
    // sends someone to buy a different one. A query that did not answer
    // says only that.
    let (facts, _) =
        parse_windows_facts(r#"{"features": "Microsoft-Hyper-V-All=4;HypervisorPlatform=1"}"#)
            .expect("valid");
    assert_eq!(facts.feature(FEATURE_HYPERV), FeatureState::Unknown);
    assert_eq!(FeatureState::Unknown.label(), "could not be determined");
    assert!(!FeatureState::Unknown.label().contains("edition"));
}

#[test]
fn feature_codes_map_to_states() {
    assert_eq!(FeatureState::from_code(1), FeatureState::Enabled);
    assert_eq!(FeatureState::from_code(2), FeatureState::Disabled);
    assert_eq!(FeatureState::from_code(3), FeatureState::Absent);
    assert_eq!(FeatureState::from_code(4), FeatureState::Unknown);
    assert_eq!(FeatureState::from_code(-1), FeatureState::Unknown);
}

#[test]
fn home_editions_are_recognized_by_sku_and_by_name() {
    let mut facts = WindowsFacts {
        sku: 48,
        caption: "Microsoft Windows 11 Pro".to_owned(),
        ..WindowsFacts::default()
    };
    assert!(facts.edition_supports_hyperv());

    facts.sku = 101;
    assert!(!facts.edition_supports_hyperv());

    facts.sku = 48;
    facts.caption = "Microsoft Windows 11 Home".to_owned();
    assert!(!facts.edition_supports_hyperv());
}

#[test]
fn pairs_survive_blanks_and_stray_separators() {
    assert_eq!(parse_pairs(""), Vec::new());
    assert_eq!(
        parse_pairs("a=1;;b=2;"),
        vec![
            ("a".to_owned(), "1".to_owned()),
            ("b".to_owned(), "2".to_owned())
        ]
    );
    assert_eq!(parse_pairs("novalue"), Vec::new());
}

#[test]
fn the_wsl_table_parses_and_drops_the_header_and_marker() {
    let distros = parse_wsl_list(
        "  NAME            STATE           VERSION\n\
         * Ubuntu-22.04    Running         2\n\
           legacy          Stopped         1\n",
    );
    assert_eq!(distros.len(), 2);
    assert_eq!(distros[0].name, "Ubuntu-22.04");
    assert_eq!(distros[0].state, "Running");
    assert_eq!(distros[0].version, 2);
    assert_eq!(distros[1].version, 1);
}

#[test]
fn a_utf16_wsl_table_still_parses() {
    let raw = "\u{0}N\u{0}A\u{0}M\u{0}E\u{0}\n\u{0}*\u{0} \u{0}U\u{0}b\u{0}u\u{0}n\u{0}t\u{0}u\u{0}-\u{0}2\u{0}2\u{0}.\u{0}0\u{0}4\u{0} \u{0} \u{0}R\u{0}u\u{0}n\u{0}n\u{0}i\u{0}n\u{0}g\u{0} \u{0} \u{0}2\u{0}\n";
    let distros = parse_wsl_list(raw);
    assert_eq!(distros.len(), 1);
    assert_eq!(distros[0].name, "Ubuntu-22.04");
}

#[test]
fn a_wsl_error_message_is_not_mistaken_for_a_distro() {
    let distros = parse_wsl_list(
        "Windows Subsystem for Linux has no installed distributions.\n\
         Error: 0x8004032d\n",
    );
    assert!(distros.is_empty(), "{distros:?}");
    assert_eq!(parse_wsl_list(""), [] as [WslDistro; 0]);
}

#[test]
fn os_release_yields_the_pretty_name() {
    let text = "NAME=\"Ubuntu\"\nPRETTY_NAME=\"Ubuntu 22.04.4 LTS\"\nID=ubuntu\n";
    assert_eq!(
        parse_os_release_pretty_name(text).as_deref(),
        Some("Ubuntu 22.04.4 LTS")
    );
    assert_eq!(parse_os_release_pretty_name("ID=ubuntu"), None);
}

#[test]
fn df_output_is_read_from_the_available_column() {
    let text = "Filesystem     1024-blocks      Used Available Capacity Mounted on\n\
                /dev/sda1        263174212 100000000 149000000      41% /\n";
    assert_eq!(parse_df_available_bytes(text), Some(149_000_000 * 1024));
    assert_eq!(parse_df_available_bytes("header only\n"), None);
    assert_eq!(parse_df_available_bytes(""), None);
}

#[test]
fn kvm_group_membership_is_read_from_the_group_list() {
    let facts = LinuxFacts {
        groups: vec!["dev".to_owned(), "kvm".to_owned()],
        ..LinuxFacts::default()
    };
    assert!(facts.in_kvm_group());
    assert!(!LinuxFacts::default().in_kvm_group());
}

#[test]
fn packer_picks_the_first_of_its_own_order_that_is_present() {
    // Packer tries its list in its order, not the host's preference, so
    // "which one will run" is not "which one was found first".
    assert_eq!(packer_iso_tool(&["oscdimg", "xorriso"]), Some("xorriso"));
    assert_eq!(packer_iso_tool(&["mkisofs", "oscdimg"]), Some("mkisofs"));
    assert_eq!(packer_iso_tool(&["oscdimg"]), Some("oscdimg"));
    assert_eq!(packer_iso_tool(&[]), None);
    assert_eq!(packer_iso_tool(&["genisoimage"]), None);
}

#[test]
fn the_iso_tool_list_is_the_one_packer_looks_for() {
    // From packer-plugin-sdk's step_create_cdrom.go. Order matters: it is
    // what decides which tool runs on a host that has several.
    assert_eq!(
        PACKER_ISO_TOOLS,
        ["xorriso", "mkisofs", "hdiutil", "oscdimg"]
    );
}

// Windows path semantics: off Windows, `Path` treats a drive-qualified
// path as a single component, and this code only ever runs on a
// Windows host anyway.
#[cfg(windows)]
#[test]
fn windows_tool_fallbacks_cover_the_winget_qemu_install_location() {
    let candidates = fallback_candidates("qemu-system-x86_64", HostOs::Windows);
    assert!(
        candidates
            .iter()
            .any(|p| p == Path::new(r"C:\Program Files\qemu\qemu-system-x86_64.exe")),
        "{candidates:?}"
    );
    assert_eq!(
        fallback_candidates("qemu-img", HostOs::Linux),
        [] as [PathBuf; 0]
    );
    assert!(
        fallback_candidates("vmconnect", HostOs::Windows)
            .iter()
            .any(|p| p.ends_with("vmconnect.exe"))
    );
}

#[cfg(windows)]
#[test]
fn a_winget_installed_tool_is_found_through_its_links_directory() {
    let candidate = winget_link_candidate("packer", Some(Path::new(r"C:\Users\me\AppData\Local")))
        .expect("a local app data directory yields a candidate");
    assert_eq!(
        candidate,
        Path::new(r"C:\Users\me\AppData\Local\Microsoft\WinGet\Links\packer.exe")
    );
    assert!(winget_link_candidate("packer", None).is_none());
    assert!(
        fallback_candidates("packer", HostOs::Windows)
            .iter()
            .any(|p| p.ends_with(r"Microsoft\WinGet\Links\packer.exe")),
        "a winget package that declares a command lands there"
    );
}

/// Every name here has to be one a `PATH` lookup could return, which is the
/// mistake `TightVNC.Viewer` was: a package identifier in a list of
/// commands, so the one viewer it was meant to cover was never found.
#[test]
fn every_vnc_viewer_is_named_the_way_a_command_is() {
    for viewer in VNC_VIEWERS {
        assert!(
            viewer
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
            "{viewer} is not a plain command name"
        );
    }
    assert!(VNC_VIEWERS.contains(&"tvnviewer"), "TightVNC's viewer");
}

/// A viewer handed an address it cannot parse is a viewer that opens an
/// error dialog instead of the guest's console.
#[test]
fn krdc_is_handed_a_url_and_the_others_the_bare_address() {
    assert_eq!(
        vnc_viewer_argument("krdc", "127.0.0.1:5919"),
        "vnc://127.0.0.1:5919"
    );
    for viewer in VNC_VIEWERS.iter().filter(|name| **name != "krdc") {
        assert_eq!(
            vnc_viewer_argument(viewer, "127.0.0.1:5919"),
            "127.0.0.1:5919",
            "{viewer}"
        );
    }
}

#[cfg(windows)]
#[test]
fn a_scoop_installed_tool_is_found_through_its_shims_directory() {
    // Both roots named, which is the machine that has each kind of install.
    assert_eq!(
        scoop_shim_candidates(
            "tvnviewer",
            Some(Path::new(r"D:\scoop")),
            None,
            Some(Path::new(r"C:\scoop-global")),
            None
        ),
        vec![
            PathBuf::from(r"D:\scoop\shims\tvnviewer.exe"),
            PathBuf::from(r"C:\scoop-global\shims\tvnviewer.exe"),
        ]
    );
    // Neither named, which is the ordinary install: scoop sets no variable
    // and lives under the profile.
    assert_eq!(
        scoop_shim_candidates(
            "tvnviewer",
            None,
            Some(Path::new(r"C:\Users\me")),
            None,
            Some(Path::new(r"C:\ProgramData"))
        ),
        vec![
            PathBuf::from(r"C:\Users\me\scoop\shims\tvnviewer.exe"),
            PathBuf::from(r"C:\ProgramData\scoop\shims\tvnviewer.exe"),
        ]
    );
    // Nothing to go on is no candidates rather than a relative path, which
    // would be resolved against whatever directory the xtask was run from.
    assert_eq!(
        scoop_shim_candidates("tvnviewer", None, None, None, None),
        [] as [PathBuf; 0]
    );
}

#[cfg(windows)]
#[test]
fn the_tightvnc_viewer_is_looked_for_where_both_of_its_installers_put_it() {
    let candidates = fallback_candidates("tvnviewer", HostOs::Windows);
    assert!(
        candidates
            .iter()
            .any(|p| p == Path::new(r"C:\Program Files\TightVNC\tvnviewer.exe")),
        "the MSI's own location: {candidates:?}"
    );
    assert!(
        candidates
            .iter()
            .any(|p| p.ends_with(r"scoop\shims\tvnviewer.exe")),
        "a scoop install: {candidates:?}"
    );
    // The real installation directory is the better answer, so it is tried
    // before the shim that only stands in for one.
    let program_files = candidates
        .iter()
        .position(|p| p.ends_with(r"TightVNC\tvnviewer.exe"));
    let shim = candidates
        .iter()
        .position(|p| p.ends_with(r"scoop\shims\tvnviewer.exe"));
    assert!(program_files < shim, "{candidates:?}");
}

#[test]
fn the_user_half_of_the_path_counts_as_being_on_path() {
    // winget appends its links directory to the user PATH, and the question
    // every caller is asking is whether a new shell would find the tool.
    let facts = WindowsFacts {
        machine_path: r"C:\Windows\System32".to_owned(),
        user_path: r"C:\Users\me\AppData\Local\Microsoft\WinGet\Links;".to_owned(),
        ..WindowsFacts::default()
    };
    assert!(facts.path_contains(r"C:\Users\me\AppData\Local\Microsoft\WinGet\Links"));
    assert!(facts.path_contains(r"c:\windows\system32\"));
    assert!(!facts.path_contains(r"C:\Program Files\qemu"));
}

#[test]
fn an_iso_builder_off_path_is_installed_but_not_what_packer_sees() {
    let facts = HostFacts {
        iso_tools_off_path: vec!["oscdimg".to_owned()],
        ..HostFacts::default()
    };
    assert_eq!(facts.iso_tool(), None, "Packer only looks on PATH");
    assert_eq!(facts.iso_tool_installed(), Some("oscdimg"));

    let both = HostFacts {
        iso_tools: vec!["xorriso".to_owned()],
        iso_tools_off_path: vec!["oscdimg".to_owned()],
        ..HostFacts::default()
    };
    assert_eq!(both.iso_tool(), Some("xorriso"));
    assert_eq!(both.iso_tool_installed(), Some("xorriso"));
}

#[test]
fn the_probe_script_carries_the_store_path_and_the_group_sid() {
    let script = windows_probe_script(Path::new(r"C:\vm"));
    assert!(script.contains(r"'C:\vm'"));
    assert!(script.contains(HYPERV_ADMINS_SID));
    assert!(!script.contains("__STORE__"));
    assert!(script.contains(SWITCH_DHCP_PROBE));
    assert!(!script.contains("__SWITCH_DHCP__"));
    // Nothing in the probe may change the machine.
    for forbidden in ["Enable-Windows", "Set-", "New-Item", "Add-LocalGroupMember"] {
        assert!(
            !script.contains(forbidden),
            "probe must be read-only: {forbidden}"
        );
    }
}
