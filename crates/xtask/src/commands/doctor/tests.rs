use super::*;
use crate::host::facts::{LinuxFacts, WindowsFacts, WslDistro};
use crate::store::inventory::fixtures::{BUILT, empty, healthy, inventory};
use crate::util::SECS_PER_DAY;
use std::collections::BTreeMap;
use std::path::PathBuf;

fn features(hyperv: i32, whpx: i32) -> BTreeMap<String, FeatureState> {
    let mut map = BTreeMap::new();
    map.insert(FEATURE_HYPERV.to_owned(), FeatureState::from_code(hyperv));
    map.insert(FEATURE_WHPX.to_owned(), FeatureState::from_code(whpx));
    map
}

/// A Windows host with everything in place.
fn good_windows() -> HostFacts {
    let mut tools = BTreeMap::new();
    for tool in REQUIRED_TOOLS {
        tools.insert(
            tool.to_owned(),
            Some(PathBuf::from(format!("C:/bin/{tool}.exe"))),
        );
    }
    tools.insert(
        "vmconnect".to_owned(),
        Some(PathBuf::from("C:/Windows/System32/vmconnect.exe")),
    );
    HostFacts {
        os: Some(HostOs::Windows),
        description: "Microsoft Windows 11 Pro 10.0.26200".to_owned(),
        windows: Some(WindowsFacts {
            caption: "Microsoft Windows 11 Pro".to_owned(),
            version: "10.0.26200".to_owned(),
            sku: 48,
            hypervisor_present: true,
            virtualization_firmware_enabled: None,
            features: features(1, 1),
            vmms_state: Some("Running".to_owned()),
            in_hyperv_admins: true,
            elevated: false,
            wsl_distros: vec![WslDistro {
                name: WSL_DISTRO.to_owned(),
                state: "Stopped".to_owned(),
                version: 2,
            }],
            machine_path: r"C:\Windows\system32;C:\Program Files\qemu".to_owned(),
            user_path: String::new(),
            switch_dhcp: SwitchDhcp::Listening {
                address: "172.22.48.1".to_owned(),
            },
        }),
        tools,
        vnc_viewer: Some(PathBuf::from("C:/bin/vncviewer.exe")),
        iso_tools: vec!["oscdimg".to_owned()],
        free_bytes: Some(500 * 1024 * 1024 * 1024),
        ..HostFacts::default()
    }
}

fn good_linux() -> HostFacts {
    let mut tools = BTreeMap::new();
    for tool in REQUIRED_TOOLS {
        tools.insert(
            tool.to_owned(),
            Some(PathBuf::from(format!("/usr/bin/{tool}"))),
        );
    }
    HostFacts {
        os: Some(HostOs::Linux),
        description: "Ubuntu 22.04.4 LTS".to_owned(),
        linux: Some(LinuxFacts {
            pretty_name: "Ubuntu 22.04.4 LTS".to_owned(),
            kvm_present: true,
            kvm_writable: true,
            groups: vec!["kvm".to_owned()],
        }),
        tools,
        vnc_viewer: Some(PathBuf::from("/usr/bin/vncviewer")),
        uefi_firmware: Some(firmware::Firmware {
            code: PathBuf::from("/usr/share/OVMF/OVMF_CODE_4M.fd"),
            vars: PathBuf::from("/usr/share/OVMF/OVMF_VARS_4M.fd"),
        }),
        iso_tools: vec!["xorriso".to_owned()],
        free_bytes: Some(500 * 1024 * 1024 * 1024),
        ..HostFacts::default()
    }
}

/// Every image built and current, which is what a ready host has: the
/// doctor reports one check per image, so a fixture with two of the four in
/// it is a host that warns about the other two.
fn built_images() -> Inventory {
    inventory(Image::ALL.into_iter().map(built).collect())
}

/// One image, healthy, with a layer's parent record filled in where the
/// image is a layer.
fn built(image: Image) -> crate::store::inventory::ImageInventory {
    if image.is_layer() {
        crate::store::inventory::fixtures::attached_layer()
    } else {
        healthy(image)
    }
}

fn now() -> u64 {
    BUILT + SECS_PER_DAY
}

#[test]
fn a_ready_windows_host_with_images_passes_everything() {
    let report = evaluate(&good_windows(), &built_images(), now());
    assert_eq!(report.worst(), Status::Pass, "{}", report.render());
    assert!(!report.failed());
    assert!(report.render().contains("This host is ready."));
}

#[test]
fn a_ready_linux_host_passes_everything() {
    let report = evaluate(&good_linux(), &built_images(), now());
    assert_eq!(report.worst(), Status::Pass, "{}", report.render());
}

#[test]
fn the_linux_host_is_not_asked_about_hyper_v_or_wsl() {
    let report = evaluate(&good_linux(), &built_images(), now());
    assert!(report.get("hyper-v feature").is_none());
    assert!(report.get("wsl distro").is_none());
    assert!(report.get("kvm").is_some());
}

#[test]
fn a_disabled_hypervisor_platform_feature_fails_and_names_the_fix() {
    let mut facts = good_windows();
    facts.windows.as_mut().unwrap().features = features(1, 2);
    let report = evaluate(&facts, &built_images(), now());
    let check = report.get("hypervisor platform").expect("checked");
    assert_eq!(check.status, Status::Fail);
    assert!(check.hint.as_ref().unwrap().contains("vm setup"));
    assert!(report.failed());
}

#[test]
fn features_enabled_without_a_running_hypervisor_reads_as_a_pending_restart() {
    let mut facts = good_windows();
    let windows = facts.windows.as_mut().unwrap();
    windows.hypervisor_present = false;
    let report = evaluate(&facts, &built_images(), now());
    let check = report.get("hypervisor running").expect("checked");
    assert_eq!(check.status, Status::Warn);
    assert!(check.hint.as_ref().unwrap().contains("restart"));
}

#[test]
fn disabled_firmware_virtualization_fails_even_with_the_feature_enabled() {
    // The combination that used to report a pending restart forever: the
    // feature is on, nothing is running, and no restart can change that
    // because the hardware support is switched off in the BIOS.
    let mut facts = good_windows();
    let windows = facts.windows.as_mut().unwrap();
    windows.hypervisor_present = false;
    windows.virtualization_firmware_enabled = Some(false);
    assert_eq!(windows.feature(FEATURE_HYPERV), FeatureState::Enabled);

    let report = evaluate(&facts, &built_images(), now());
    let check = report.get("hypervisor running").expect("checked");
    assert_eq!(check.status, Status::Fail);
    assert!(check.detail.contains("firmware"), "{check:?}");
    assert!(check.hint.as_ref().unwrap().contains("VT-x"), "{check:?}");
    assert!(report.failed());
}

#[test]
fn firmware_virtualization_is_only_consulted_when_no_hypervisor_runs() {
    // With a hypervisor present, a false firmware flag is meaningless:
    // Hyper-V owns VT-x and the flag reads false on plenty of hosts.
    let mut facts = good_windows();
    facts
        .windows
        .as_mut()
        .unwrap()
        .virtualization_firmware_enabled = Some(false);
    let report = evaluate(&facts, &built_images(), now());
    assert_eq!(
        report.get("hypervisor running").unwrap().status,
        Status::Pass
    );

    // With nothing running and nothing enabled, it is the diagnosis.
    let windows = facts.windows.as_mut().unwrap();
    windows.hypervisor_present = false;
    windows.features = features(2, 2);
    let report = evaluate(&facts, &built_images(), now());
    let check = report.get("hypervisor running").unwrap();
    assert_eq!(check.status, Status::Fail);
    assert!(check.detail.contains("firmware"));
}

#[test]
fn the_management_service_warns_when_idle_and_fails_when_absent() {
    let mut facts = good_windows();
    let windows = facts.windows.as_mut().unwrap();
    windows.vmms_state = Some("Stopped".to_owned());
    let report = evaluate(&facts, &built_images(), now());
    assert_eq!(report.get("vmms service").unwrap().status, Status::Warn);

    facts.windows.as_mut().unwrap().vmms_state = None;
    let report = evaluate(&facts, &built_images(), now());
    assert_eq!(report.get("vmms service").unwrap().status, Status::Fail);

    // With the feature off, its absence follows and is not reported twice.
    let windows = facts.windows.as_mut().unwrap();
    windows.features = features(2, 2);
    let report = evaluate(&facts, &built_images(), now());
    assert_eq!(report.get("vmms service").unwrap().status, Status::Warn);
}

#[test]
fn a_home_edition_fails_the_edition_check() {
    let mut facts = good_windows();
    let windows = facts.windows.as_mut().unwrap();
    windows.caption = "Microsoft Windows 11 Home".to_owned();
    windows.sku = 101;
    windows.features = features(3, 3);
    let report = evaluate(&facts, &built_images(), now());
    assert_eq!(report.get("windows edition").unwrap().status, Status::Fail);
    assert!(
        report
            .get("hyper-v feature")
            .unwrap()
            .detail
            .contains("edition")
    );
}

#[test]
fn missing_group_membership_fails_and_explains_the_relogin() {
    let mut facts = good_windows();
    facts.windows.as_mut().unwrap().in_hyperv_admins = false;
    let report = evaluate(&facts, &built_images(), now());
    let check = report.get("hyper-v administrators").expect("checked");
    assert_eq!(check.status, Status::Fail);
    assert!(check.hint.as_ref().unwrap().contains("signing out"));
}

#[test]
fn a_missing_wsl_distro_warns_because_it_only_blocks_the_linux_target() {
    let mut facts = good_windows();
    facts.windows.as_mut().unwrap().wsl_distros.clear();
    let report = evaluate(&facts, &built_images(), now());
    let check = report.get("wsl distro").expect("checked");
    assert_eq!(check.status, Status::Warn);
    assert!(!report.failed());
}

/// The state a resume from sleep left the development host in: the switch
/// has its address and nothing serves DHCP on it, so the Windows guest
/// boots and is never reachable.
#[test]
fn a_silent_switch_dhcp_warns_and_names_the_restart() {
    let mut facts = good_windows();
    facts.windows.as_mut().unwrap().switch_dhcp = SwitchDhcp::Silent {
        address: "172.22.48.1".to_owned(),
    };
    let report = evaluate(&facts, &built_images(), now());
    let check = report.get("default switch dhcp").expect("checked");
    assert_eq!(check.status, Status::Warn);
    assert!(check.detail.contains("172.22.48.1:67"), "{check:?}");
    assert!(
        check.hint.as_ref().unwrap().contains("Restart-Service hns"),
        "{check:?}"
    );
    assert!(!report.failed(), "it only blocks the Windows guest");
}

#[test]
fn an_unanswered_switch_dhcp_question_warns_and_a_host_without_hyper_v_is_not_asked() {
    let mut facts = good_windows();
    facts.windows.as_mut().unwrap().switch_dhcp = SwitchDhcp::Unknown;
    let report = evaluate(&facts, &built_images(), now());
    assert_eq!(
        report.get("default switch dhcp").unwrap().status,
        Status::Warn
    );

    facts.windows.as_mut().unwrap().features = features(2, 2);
    let report = evaluate(&facts, &built_images(), now());
    assert!(report.get("default switch dhcp").is_none());
}

#[test]
fn a_wsl1_distro_fails_because_the_binaries_would_not_match_the_guest() {
    let mut facts = good_windows();
    facts.windows.as_mut().unwrap().wsl_distros = vec![WslDistro {
        name: WSL_DISTRO.to_owned(),
        state: "Stopped".to_owned(),
        version: 1,
    }];
    let report = evaluate(&facts, &built_images(), now());
    assert_eq!(report.get("wsl distro").unwrap().status, Status::Fail);
}

#[test]
fn a_missing_tool_fails_and_the_qemu_hint_mentions_the_path_problem() {
    let mut facts = good_windows();
    facts.tools.insert("qemu-img".to_owned(), None);
    let report = evaluate(&facts, &built_images(), now());
    let check = report.get("qemu-img").expect("checked");
    assert_eq!(check.status, Status::Fail);
    assert!(check.hint.as_ref().unwrap().contains("PATH"));
}

#[test]
fn a_host_with_no_iso_builder_fails_because_no_image_can_be_built() {
    // Packer shells out for the CD each template hands its guest and fails
    // at once without a tool for it, so this stops both builds, not one.
    let mut facts = good_windows();
    facts.iso_tools.clear();
    let report = evaluate(&facts, &built_images(), now());
    let check = report.get("iso builder").expect("checked");
    assert_eq!(check.status, Status::Fail);
    assert!(check.detail.contains("xorriso"), "{check:?}");
    assert!(
        check.hint.as_ref().unwrap().contains("Microsoft.OSCDIMG"),
        "{check:?}"
    );
    assert!(report.failed());
}

#[test]
fn an_iso_builder_winget_just_installed_warns_rather_than_fails() {
    // The shell that ran `vm setup` cannot see winget's links directory,
    // and calling that "missing" sent people to install it a second time.
    let mut facts = good_windows();
    facts.iso_tools.clear();
    facts.iso_tools_off_path = vec!["oscdimg".to_owned()];
    let report = evaluate(&facts, &built_images(), now());
    let check = report.get("iso builder").expect("checked");
    assert_eq!(check.status, Status::Warn);
    assert!(check.detail.contains("oscdimg"), "{check:?}");
    assert!(
        check.hint.as_ref().unwrap().contains("new shell"),
        "{check:?}"
    );
    assert!(!report.failed());
}

#[test]
fn the_iso_builder_check_names_the_one_packer_will_pick() {
    // Packer tries its own order, not the host's, so a machine with two
    // installed has to be told which one is going to run.
    let mut facts = good_linux();
    facts.iso_tools = vec!["mkisofs".to_owned(), "xorriso".to_owned()];
    let report = evaluate(&facts, &built_images(), now());
    let check = report.get("iso builder").expect("checked");
    assert_eq!(check.status, Status::Pass);
    assert!(check.detail.starts_with("xorriso"), "{check:?}");
}

#[test]
fn a_missing_vnc_viewer_is_only_a_warning() {
    let mut facts = good_linux();
    facts.vnc_viewer = None;
    let report = evaluate(&facts, &built_images(), now());
    assert_eq!(report.get("vnc viewer").unwrap().status, Status::Warn);
    assert!(!report.failed());
}

/// "none found" on its own cannot be acted on: a host may have a viewer
/// under a name this list has never heard of, and the way to find that out
/// is to be told what was looked for.
#[test]
fn a_missing_vnc_viewer_names_what_was_looked_for_and_one_to_install() {
    let mut facts = good_windows();
    facts.vnc_viewer = None;
    let hint = evaluate(&facts, &built_images(), now())
        .get("vnc viewer")
        .and_then(|check| check.hint.clone())
        .expect("a warning carries a hint");
    for viewer in crate::host::facts::VNC_VIEWERS {
        assert!(hint.contains(viewer), "{hint}");
    }
    assert!(hint.contains("scoop install tightvnc"), "{hint}");

    let mut facts = good_linux();
    facts.vnc_viewer = None;
    let hint = evaluate(&facts, &built_images(), now())
        .get("vnc viewer")
        .and_then(|check| check.hint.clone())
        .expect("a warning carries a hint");
    assert!(hint.contains("tigervnc-viewer"), "{hint}");
}

#[test]
fn a_missing_uefi_firmware_warns_rather_than_fails() {
    let mut facts = good_linux();
    facts.uefi_firmware = None;
    let report = evaluate(&facts, &built_images(), now());
    assert_eq!(report.get("uefi firmware").unwrap().status, Status::Warn);
    assert!(!report.failed());
}

/// The build's own message for this case says the doctor lists where it
/// looked, so it has to.
#[test]
fn a_missing_uefi_firmware_names_every_place_it_was_looked_for() {
    let mut facts = good_linux();
    facts.uefi_firmware = None;
    let hint = evaluate(&facts, &built_images(), now())
        .get("uefi firmware")
        .and_then(|check| check.hint.clone())
        .expect("a warning carries a hint");
    for dir in firmware::LINUX_DIRS {
        assert!(hint.contains(dir), "{hint}");
    }
    for (code, _) in firmware::NAMES {
        assert!(hint.contains(code), "{hint}");
    }
    assert!(hint.contains("ovmf"), "{hint}");
}

/// A Windows host boots that guest on Hyper-V, which brings its own
/// firmware, so asking about OVMF there would be a warning nothing can act
/// on.
#[test]
fn the_windows_host_is_not_asked_about_uefi_firmware() {
    let report = evaluate(&good_windows(), &built_images(), now());
    assert!(report.get("uefi firmware").is_none(), "{}", report.render());
}

#[test]
fn disk_space_has_three_bands() {
    let mut facts = good_linux();
    facts.free_bytes = Some(10 * 1024 * 1024 * 1024);
    assert_eq!(
        evaluate(&facts, &built_images(), now())
            .get("disk space")
            .unwrap()
            .status,
        Status::Fail
    );

    facts.free_bytes = Some(40 * 1024 * 1024 * 1024);
    assert_eq!(
        evaluate(&facts, &built_images(), now())
            .get("disk space")
            .unwrap()
            .status,
        Status::Warn
    );

    facts.free_bytes = None;
    assert_eq!(
        evaluate(&facts, &built_images(), now())
            .get("disk space")
            .unwrap()
            .status,
        Status::Warn
    );
}

#[test]
fn a_host_with_no_images_warns_rather_than_failing() {
    let empty_store = inventory(vec![empty(Image::Windows), empty(Image::Linux)]);
    let report = evaluate(&good_windows(), &empty_store, now());
    assert_eq!(report.get("windows image").unwrap().status, Status::Warn);
    assert_eq!(report.get("linux image").unwrap().status, Status::Warn);
    assert!(!report.failed(), "{}", report.render());
    assert!(
        report
            .get("linux image")
            .unwrap()
            .hint
            .as_ref()
            .unwrap()
            .contains("build-image linux")
    );
}

#[test]
fn an_image_that_cannot_be_dated_fails_where_it_matters() {
    // The doctor's severity and the boot gate are the same decision, so
    // they are made by the same function and cannot drift apart.
    let mut windows = healthy(Image::Windows);
    windows.manifest = None;
    let mut linux = healthy(Image::Linux);
    linux.manifest = None;
    let report = evaluate(&good_windows(), &inventory(vec![windows, linux]), now());
    assert_eq!(report.get("windows image").unwrap().status, Status::Fail);
    assert_eq!(report.get("linux image").unwrap().status, Status::Warn);
}

#[test]
fn a_stale_image_warns_and_an_expired_one_fails() {
    let mut stale = healthy(Image::Linux);
    stale.template_hash = Some("crc32:ffffffff".to_owned());
    let report = evaluate(
        &good_windows(),
        &inventory(vec![healthy(Image::Windows), stale]),
        now(),
    );
    assert_eq!(report.get("linux image").unwrap().status, Status::Warn);

    let expired = evaluate(&good_windows(), &built_images(), BUILT + 100 * SECS_PER_DAY);
    let check = expired.get("windows image").expect("checked");
    assert_eq!(check.status, Status::Fail);
    assert!(check.detail.contains("expired"));
    assert!(expired.failed());
}

#[test]
fn a_corrupt_image_fails() {
    let mut corrupt = healthy(Image::Windows);
    corrupt.images[0].bytes = 1;
    let report = evaluate(
        &good_windows(),
        &inventory(vec![corrupt, healthy(Image::Linux)]),
        now(),
    );
    assert_eq!(report.get("windows image").unwrap().status, Status::Fail);
}

#[test]
fn a_failed_host_probe_is_reported_rather_than_read_as_a_clean_host() {
    let facts = HostFacts {
        os: Some(HostOs::Windows),
        probe_error: Some("cannot run powershell.exe".to_owned()),
        ..HostFacts::default()
    };
    let report = evaluate(&facts, &built_images(), now());
    assert_eq!(report.get("host probe").unwrap().status, Status::Fail);
    // Nothing was invented about the host it could not read.
    assert!(report.get("hyper-v feature").is_none());
}

#[test]
fn an_unsupported_host_fails_and_points_at_the_host_target() {
    let facts = HostFacts {
        os: Some(HostOs::Other),
        description: "macos".to_owned(),
        ..HostFacts::default()
    };
    let report = evaluate(&facts, &built_images(), now());
    let check = report.get("host").expect("checked");
    assert_eq!(check.status, Status::Fail);
    assert!(check.hint.as_ref().unwrap().contains("--target host"));
}

#[test]
fn the_rendered_report_lines_up_and_carries_the_hints() {
    let mut facts = good_windows();
    facts.tools.insert("packer".to_owned(), None);
    let text = evaluate(&facts, &built_images(), now()).render();
    assert!(text.contains("FAIL  packer"), "{text}");
    assert!(
        text.contains("-> `cargo xtask vm setup` installs it"),
        "{text}"
    );
    assert!(text.contains("1 failed"), "{text}");
    assert!(text.contains("elevated shell"), "{text}");
}
