use super::*;
use crate::host::facts::{LinuxFacts, WindowsFacts, WslDistro};
use std::collections::BTreeMap;
use std::path::PathBuf;

fn store() -> Store {
    Store::new("/srv/vm")
}

fn fresh_windows() -> SetupInputs {
    SetupInputs {
        facts: HostFacts {
            os: Some(HostOs::Windows),
            windows: Some(WindowsFacts {
                caption: "Microsoft Windows 11 Pro".to_owned(),
                sku: 48,
                ..WindowsFacts::default()
            }),
            tools: BTreeMap::new(),
            ..HostFacts::default()
        },
        wsl_ready: false,
        ssh_key_present: false,
    }
}

fn done_windows() -> SetupInputs {
    let mut inputs = fresh_windows();
    let windows = inputs.facts.windows.as_mut().unwrap();
    windows
        .features
        .insert(FEATURE_HYPERV.to_owned(), FeatureState::Enabled);
    windows
        .features
        .insert(FEATURE_WHPX.to_owned(), FeatureState::Enabled);
    windows.in_hyperv_admins = true;
    windows.machine_path = format!(r"C:\Windows\system32;{}", WINDOWS_QEMU_DIRS[0]);
    windows.wsl_distros = vec![WslDistro {
        name: WSL_DISTRO.to_owned(),
        state: "Stopped".to_owned(),
        version: 2,
    }];
    for tool in ["qemu-system-x86_64", "qemu-img", "packer"] {
        inputs
            .facts
            .tools
            .insert(tool.to_owned(), Some(PathBuf::from("C:/bin")));
    }
    inputs.facts.iso_tools = vec!["oscdimg".to_owned()];
    inputs.wsl_ready = true;
    inputs.ssh_key_present = true;
    inputs
}

#[test]
fn a_fresh_windows_host_needs_every_step() {
    let steps = windows_plan(&fresh_windows(), &store());
    assert!(steps.iter().all(|s| s.needed), "{steps:#?}");
    let names: Vec<&str> = steps.iter().map(|s| s.name).collect();
    assert_eq!(
        names,
        vec![
            "hyper-v feature",
            "hypervisor platform",
            "qemu",
            "qemu on PATH",
            "iso builder",
            "packer",
            "hyper-v administrators",
            "wsl distro",
            "wsl build dependencies",
            "guest ssh key",
        ]
    );
}

#[test]
fn running_setup_twice_is_a_no_op_the_second_time() {
    let steps = windows_plan(&done_windows(), &store());
    assert!(
        steps.iter().all(|s| !s.needed),
        "{:#?}",
        steps.iter().filter(|s| s.needed).collect::<Vec<_>>()
    );
}

#[test]
fn a_second_run_in_the_same_shell_plans_nothing_for_the_winget_tools() {
    // The regression: winget appends its links directory to the user PATH,
    // so the shell that ran setup still cannot see `packer` or `oscdimg`.
    // Detection finds them anyway, through the link.
    let mut inputs = done_windows();
    inputs.facts.iso_tools.clear();
    inputs.facts.iso_tools_off_path = vec!["oscdimg".to_owned()];
    let steps = windows_plan(&inputs, &store());
    for name in ["iso builder", "packer", "qemu"] {
        let step = steps.iter().find(|s| s.name == name).unwrap();
        assert!(!step.needed, "{name} would be installed twice: {step:?}");
        assert_eq!(step.note, "already installed");
    }
}

#[test]
fn a_winget_step_asks_before_it_installs_and_tolerates_a_package_that_is_there() {
    let script = winget_install_script(WINGET_PACKER);
    let list = script
        .find("winget list")
        .expect("it asks whether the package is installed");
    let install = script
        .find("winget install")
        .expect("and installs it if not");
    assert!(list < install, "the query comes first: {script}");
    // Both exits from the "already there" branches are successes, and the
    // real failure still exits non-zero.
    assert_eq!(script.matches("exit 0").count(), 2, "{script}");
    assert_eq!(script.matches("exit 1").count(), 1, "{script}");
    assert!(script.contains("$LASTEXITCODE"), "{script}");
    // A broken line continuation in one of these scripts is invisible in
    // review and reaches the user as a double space.
    assert!(!script.contains("  --"), "{script}");
}

#[test]
fn a_finished_linux_host_needs_nothing_either() {
    let mut inputs = SetupInputs {
        facts: HostFacts {
            os: Some(HostOs::Linux),
            linux: Some(LinuxFacts {
                groups: vec!["kvm".to_owned()],
                ..LinuxFacts::default()
            }),
            ..HostFacts::default()
        },
        wsl_ready: true,
        ssh_key_present: true,
    };
    for tool in ["qemu-system-x86_64", "qemu-img", "packer"] {
        inputs
            .facts
            .tools
            .insert(tool.to_owned(), Some(PathBuf::from("/usr/bin")));
    }
    inputs.facts.iso_tools = vec!["xorriso".to_owned()];
    inputs.facts.uefi_firmware = Some(crate::provider::firmware::Firmware {
        code: PathBuf::from("/usr/share/OVMF/OVMF_CODE_4M.fd"),
        vars: PathBuf::from("/usr/share/OVMF/OVMF_VARS_4M.fd"),
    });
    let steps = linux_plan(&inputs, &store());
    assert!(steps.iter().all(|s| !s.needed), "{steps:#?}");
}

#[test]
fn the_qemu_path_step_is_separate_from_installing_qemu() {
    // An installed QEMU that is not on PATH is the state the winget package
    // leaves behind, and it has to be detected as such.
    let mut inputs = done_windows();
    inputs.facts.windows.as_mut().unwrap().machine_path = r"C:\Windows\system32".to_owned();
    let steps = windows_plan(&inputs, &store());
    let install = steps.iter().find(|s| s.name == "qemu").unwrap();
    let path = steps.iter().find(|s| s.name == "qemu on PATH").unwrap();
    assert!(!install.needed);
    assert!(path.needed);
    assert!(path.needs_relogin);
    assert!(path.script.contains("SetEnvironmentVariable"));
}

#[test]
fn the_feature_steps_never_restart_and_report_whether_one_is_pending() {
    let steps = windows_plan(&fresh_windows(), &store());
    for name in ["hyper-v feature", "hypervisor platform"] {
        let step = steps.iter().find(|s| s.name == name).unwrap();
        assert!(step.script.contains("-NoRestart"), "{}", step.script);
        assert!(step.script.contains("RESTART_NEEDED"), "{}", step.script);
        assert!(step.may_need_restart);
        assert!(
            !step.script.contains("Restart-Computer"),
            "setup must never reboot"
        );
    }
}

#[test]
fn no_step_on_either_host_reboots_or_logs_anyone_out() {
    let mut all = windows_plan(&fresh_windows(), &store());
    all.extend(linux_plan(&SetupInputs::default(), &store()));
    for step in &all {
        for forbidden in ["Restart-Computer", "shutdown", "logoff", "reboot"] {
            assert!(
                !step.script.contains(forbidden),
                "{} runs {forbidden}",
                step.name
            );
        }
    }
}

#[test]
fn the_winget_ids_are_the_verified_ones() {
    let steps = windows_plan(&fresh_windows(), &store());
    let qemu = steps.iter().find(|s| s.name == "qemu").unwrap();
    let packer = steps.iter().find(|s| s.name == "packer").unwrap();
    assert!(qemu.script.contains("SoftwareFreedomConservancy.QEMU"));
    assert!(packer.script.contains("Hashicorp.Packer"));
    for step in [qemu, packer] {
        assert!(step.script.contains("--accept-source-agreements"));
        assert!(step.script.contains("--silent"));
    }
}

#[test]
fn the_wsl_step_uses_the_launcher_because_no_launch_leaves_it_unregistered() {
    let steps = windows_plan(&fresh_windows(), &store());
    let step = steps.iter().find(|s| s.name == "wsl distro").unwrap();
    assert!(step.script.contains("--no-launch"), "{}", step.script);
    assert!(
        step.script.contains("ubuntu2204.exe install --root"),
        "{}",
        step.script
    );
}

#[test]
fn the_wsl_provisioning_script_installs_the_documented_dependencies() {
    let script = wsl_provision_script();
    for package in ["clang", "libclang-dev", "mesa-vulkan-drivers", "xvfb"] {
        assert!(script.contains(package), "missing {package}");
    }
    assert!(
        script.contains("rustup"),
        "the guest binaries need a toolchain"
    );
    assert!(script.contains("DEBIAN_FRONTEND=noninteractive"));
}

#[test]
fn provisioning_installs_the_toolchain_for_the_account_that_builds() {
    // Three places have to agree on which WSL account matters: this one
    // installs the toolchain, `wsl_ready` probes for it, and
    // `artifacts::wsl_build_command` uses it. Only apt needs root.
    let script = wsl_provision_script();
    assert!(script.contains("getent passwd 1000"), "{script}");
    assert!(script.contains("su - \"$build_user\""), "{script}");
    assert!(script.contains("rustup.rs"), "{script}");
    // The build command names no user, so it runs as the default one.
    let build = crate::guest::artifacts::wsl_build_command(WSL_DISTRO, "/mnt/c/x");
    assert!(
        !build.args.iter().any(|a| a == "--user"),
        "{:?}",
        build.args
    );
}

#[test]
fn the_restart_flag_is_read_from_the_step_output() {
    assert_eq!(parse_restart_needed("RESTART_NEEDED=True"), Some(true));
    assert_eq!(
        parse_restart_needed("noise\nRESTART_NEEDED=False\n"),
        Some(false)
    );
    assert_eq!(parse_restart_needed("nothing here"), None);
}

#[test]
fn a_step_whose_output_is_unreadable_assumes_a_restart_is_pending() {
    use crate::runner::CommandOutput;
    use crate::runner::fake::FakeRunner;
    let steps = windows_plan(&fresh_windows(), &store());
    let runner = FakeRunner::new()
        .on("Enable-WindowsOptionalFeature", CommandOutput::ok(""))
        .on("winget", CommandOutput::ok(""))
        .on("SetEnvironmentVariable", CommandOutput::ok(""))
        .on("Get-LocalGroup", CommandOutput::ok(""))
        .on("wsl.exe --install", CommandOutput::ok(""))
        .on("wsl.exe -d", CommandOutput::ok(""))
        .on("ssh-keygen", CommandOutput::ok(""));
    let outcome = execute(&runner, &steps, HostOs::Windows);
    assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
    assert_eq!(outcome.ran.len(), steps.len());
    assert!(outcome.restart_needed);
    assert!(outcome.relogin_needed);
}

#[test]
fn a_failing_step_does_not_stop_the_others() {
    use crate::runner::CommandOutput;
    use crate::runner::fake::FakeRunner;
    let steps = windows_plan(&fresh_windows(), &store());
    let runner = FakeRunner::new()
        .on(
            "Enable-WindowsOptionalFeature",
            CommandOutput::failed(1, "access denied"),
        )
        .on("winget", CommandOutput::ok(""))
        .on("SetEnvironmentVariable", CommandOutput::ok(""))
        .on("Get-LocalGroup", CommandOutput::ok(""))
        .on("wsl.exe --install", CommandOutput::ok(""))
        .on("wsl.exe -d", CommandOutput::ok(""))
        .on("ssh-keygen", CommandOutput::ok(""));
    let outcome = execute(&runner, &steps, HostOs::Windows);
    assert_eq!(outcome.failed.len(), 2, "{outcome:?}");
    assert!(outcome.failed[0].1.contains("access denied"));
    assert_eq!(outcome.ran.len(), steps.len() - 2);
    let text = render_outcome(&outcome);
    assert!(text.contains("failed: hyper-v feature"), "{text}");
    assert!(text.contains("vm doctor"), "{text}");
}

#[test]
fn skipped_steps_are_reported_as_already_in_place() {
    use crate::runner::fake::FakeRunner;
    let steps = windows_plan(&done_windows(), &store());
    let runner = FakeRunner::new();
    let outcome = execute(&runner, &steps, HostOs::Windows);
    assert_eq!(outcome.ran, [] as [&str; 0]);
    assert_eq!(outcome.skipped.len(), steps.len());
    assert!(!outcome.restart_needed);
    assert!(!outcome.relogin_needed);
    assert!(render_outcome(&outcome).contains("0 run,"));
}

#[test]
fn the_elevation_refusal_says_how_to_get_an_elevated_shell() {
    let message = elevation_message();
    assert!(message.contains("RunAs"));
    assert!(message.contains("vm doctor"));
}
