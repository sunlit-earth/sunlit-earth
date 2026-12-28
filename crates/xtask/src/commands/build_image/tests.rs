use super::*;
use crate::test_support::Scratch;

fn store() -> Store {
    Store::new("/srv/vm")
}

#[test]
fn the_builder_matrix_mirrors_the_runtime_provider_matrix() {
    // The one cell that is not Packer is the one QEMU cannot install: a
    // WHPX guest does not survive the reset Windows Setup performs.
    assert_eq!(
        builder_for(HostOs::Windows, Image::Windows),
        Builder::HyperV
    );
    assert_eq!(
        builder_for(HostOs::Windows, Image::Linux),
        Builder::PackerQemu
    );
    assert_eq!(
        builder_for(HostOs::Linux, Image::Windows),
        Builder::PackerQemu
    );
    assert_eq!(
        builder_for(HostOs::Linux, Image::Linux),
        Builder::PackerQemu
    );
    // The same builder the runtime provider would be, wherever both exist.
    for image in Image::ALL.into_iter().filter(|i| !i.is_layer()) {
        let native = crate::provider::target::provider_for(HostOs::Windows, image.target());
        let hyperv = native == Some(crate::provider::target::ProviderKind::HyperV);
        assert_eq!(
            builder_for(HostOs::Windows, image) == Builder::HyperV,
            hyperv,
            "{image} builds on a different hypervisor than it runs on"
        );
    }

    // A layer is provisioned rather than installed, on either host, and it
    // is the only cell that does not depend on the host at all.
    for host in [HostOs::Windows, HostOs::Linux] {
        assert_eq!(
            builder_for(host, Image::WindowsBuilder),
            Builder::Layer,
            "{}",
            host.name()
        );
    }
    // And the Linux builder is a base like any other Packer one.
    assert_eq!(
        builder_for(HostOs::Windows, Image::LinuxBuilder),
        Builder::PackerQemu
    );
}

#[test]
fn the_native_path_needs_neither_packer_nor_a_qemu_to_run_a_guest_in() {
    let native = required_tools(Builder::HyperV);
    assert!(!native.contains(&"packer"), "{native:?}");
    assert!(!native.contains(&"qemu-system-x86_64"), "{native:?}");
    // It still needs the ISO builder, for both the media repack and the
    // unattend CD, and qemu-img for the qcow2 the override cell boots.
    assert!(native.contains(&"oscdimg"), "{native:?}");
    assert!(native.contains(&"qemu-img"), "{native:?}");
    // And the SSH client family, which is how the guest is reached.
    for tool in ["ssh", "scp", "ssh-keygen"] {
        assert!(native.contains(&tool), "{native:?}");
    }

    let packer = required_tools(Builder::PackerQemu);
    assert!(packer.contains(&"packer"), "{packer:?}");
    assert!(packer.contains(&"qemu-system-x86_64"), "{packer:?}");
    assert!(packer.contains(&"qemu-img"), "{packer:?}");
}

#[test]
fn the_conversion_command_is_pinned_in_both_directions() {
    // One canonical install, two formats. Which one is derived depends on
    // where the install happened, and the command is otherwise the same.
    let to_vhdx = convert_command(
        Path::new("/srv/vm/images/windows/golden.qcow2"),
        Path::new("/srv/vm/images/windows/golden.vhdx"),
        "vhdx",
    );
    assert_eq!(to_vhdx.program, "qemu-img");
    assert_eq!(
        to_vhdx.args,
        [
            "convert",
            "-p",
            "-O",
            "vhdx",
            "-o",
            "subformat=dynamic",
            "/srv/vm/images/windows/golden.qcow2",
            "/srv/vm/images/windows/golden.vhdx",
        ]
    );

    let to_qcow2 = convert_command(
        Path::new("/srv/vm/images/windows/golden.vhdx"),
        Path::new("/srv/vm/images/windows/golden.qcow2"),
        "qcow2",
    );
    assert_eq!(
        to_qcow2.args,
        [
            "convert",
            "-p",
            "-O",
            "qcow2",
            "/srv/vm/images/windows/golden.vhdx",
            "/srv/vm/images/windows/golden.qcow2",
        ]
    );
    // `subformat=dynamic` is a VHDX option, and qcow2 rejects it.
    assert!(!to_qcow2.args.contains(&"-o".to_owned()));
}

#[test]
fn a_failing_init_is_retried_and_then_explained() {
    use crate::runner::CommandOutput;
    use crate::runner::fake::FakeRunner;

    let plan = plan(&store(), Image::Linux, "kvm", None);
    let runner = FakeRunner::new().on("packer init", CommandOutput::failed(1, "dial tcp"));
    let error =
        init_plugins(&runner, &plan, None, 3, Duration::ZERO).expect_err("every attempt failed");
    assert_eq!(
        runner
            .calls()
            .iter()
            .filter(|call| call.contains("packer init"))
            .count(),
        3,
        "{:?}",
        runner.calls()
    );
    // The bare exit code is what sent someone hunting for a Packer bug.
    assert!(error.contains("firewall"), "{error}");
    assert!(error.contains("HTTP_PROXY"), "{error}");
    assert!(error.contains("3 attempts"), "{error}");
    assert!(error.contains("safe"), "{error}");

    let good = FakeRunner::new().on("packer init", CommandOutput::ok(""));
    assert!(init_plugins(&good, &plan, None, 3, Duration::ZERO).is_ok());
    assert_eq!(
        good.calls()
            .iter()
            .filter(|call| call.contains("packer init"))
            .count(),
        1,
        "a working init is not retried"
    );
}

#[test]
fn a_tool_off_path_is_handed_to_packer_through_path() {
    let dir = Path::new("/opt/oscdimg");
    let separator = if cfg!(windows) { ';' } else { ':' };
    assert_eq!(
        path_with(dir, Some("/usr/bin")),
        format!("{}{separator}/usr/bin", dir.display())
    );
    // An empty or absent PATH must not produce a leading separator, which
    // some shells read as "the current directory".
    assert_eq!(path_with(dir, Some("")), dir.display().to_string());
    assert_eq!(path_with(dir, None), dir.display().to_string());
}

#[test]
fn the_accelerator_follows_the_host() {
    assert_eq!(accelerator_for(HostOs::Windows), "whpx");
    assert_eq!(accelerator_for(HostOs::Linux), "kvm");
    assert_eq!(accelerator_for(HostOs::Other), "none");
}

#[test]
fn the_plan_points_packer_at_the_store_and_the_repo() {
    let plan = plan(&store(), Image::Linux, "whpx", None);
    assert!(plan.template_dir.ends_with("vm/linux") || plan.template_dir.ends_with(r"vm\linux"));
    assert_eq!(plan.image_dir, store().image_dir(Image::Linux));
    assert!(plan.output_dir.starts_with(store().build_dir(Image::Linux)));
    assert!(plan.cache_dir.starts_with(store().build_dir(Image::Linux)));
}

#[test]
fn only_the_windows_plan_carries_an_iso_path() {
    let firmware = crate::provider::firmware::Firmware {
        code: PathBuf::from("/fw/code.fd"),
        vars: PathBuf::from("/fw/vars.fd"),
    };
    let linux = plan(&store(), Image::Linux, "kvm", Some(&firmware));
    let windows = plan(&store(), Image::Windows, "whpx", Some(&firmware));
    assert!(!linux.vars.iter().any(|(k, _)| k == "iso_path"));
    assert!(windows.vars.iter().any(|(k, _)| k == "iso_path"));
    // The Linux cloud image boots without UEFI, so it is not handed
    // firmware it does not need.
    assert!(!linux.vars.iter().any(|(k, _)| k == "efi_firmware_code"));
    assert!(windows.vars.iter().any(|(k, _)| k == "efi_firmware_code"));
    assert!(windows.vars.iter().any(|(k, _)| k == "efi_firmware_vars"));
}

#[test]
fn the_build_command_passes_every_variable_and_the_template_last() {
    let plan = plan(&store(), Image::Linux, "kvm", None);
    let args = plan.build_args();
    assert_eq!(args[0], "build");
    assert!(args.contains(&"accelerator=kvm".to_owned()));
    assert!(
        args.iter().any(|a| a.starts_with("ssh_private_key_file=")),
        "{args:?}"
    );
    assert_eq!(
        args.last(),
        Some(&plan.template_dir.to_string_lossy().into_owned())
    );
    // One -var flag per variable, and nothing shell-quoted: the arguments
    // reach the process directly, so a path with a space needs no escaping.
    assert_eq!(
        args.iter().filter(|a| *a == "-var").count(),
        plan.vars.len()
    );
}

#[test]
fn the_packer_version_is_read_for_the_manifest() {
    assert_eq!(parse_packer_version("Packer v1.16.0\n"), "packer 1.16.0");
    assert_eq!(parse_packer_version("v1.11.2"), "packer 1.11.2");
    assert_eq!(
        parse_packer_version("something else entirely"),
        "packer (version unknown)"
    );
}

#[test]
fn a_rebuild_forgets_the_host_keys_of_the_image_it_replaced() {
    // The keys live on the golden disk, so they change with the image and
    // every connection afterwards would warn that the host identification
    // changed. Nothing else writes this file, and a missing one is not a
    // problem to report.
    let dir = Scratch::new("forget_host_keys");
    let store = Store::new(&dir);
    let known = crate::guest::ssh::known_hosts(&store.ssh_key());
    std::fs::create_dir_all(known.parent().expect("a parent")).expect("temp tree");
    std::fs::write(&known, b"172.28.144.5 ssh-ed25519 AAAA\n").expect("write");
    // The key pair itself is not touched: it is what the guests trust.
    std::fs::write(store.ssh_key(), b"private").expect("write");

    forget_host_keys(&store);
    assert!(!known.exists());
    assert!(store.ssh_key().is_file());
    forget_host_keys(&store);
}

#[test]
fn a_build_that_failed_forgets_them_too() {
    // The path that needed it. A build fails after its guest has answered
    // on SSH often enough, and the entry that guest left is then wrong for
    // every later connection to the same address: waiting for some later
    // build to succeed is waiting for the noise to be somebody else's
    // problem.
    let dir = Scratch::new("forget_host_keys_failed");
    let store = Store::new(&dir);
    let known = crate::guest::ssh::known_hosts(&store.ssh_key());
    std::fs::create_dir_all(known.parent().expect("a parent")).expect("temp tree");

    for outcome in [Ok(0), Err("the install never reached SSH".to_owned())] {
        std::fs::write(&known, b"172.28.144.5 ssh-ed25519 AAAA\n").expect("write");
        let expected = outcome.clone();
        assert_eq!(with_host_keys_forgotten(&store, || outcome), expected);
        assert!(!known.exists(), "{expected:?}");
    }
}

#[test]
fn the_manifest_records_every_image_the_build_produced() {
    let manifest = manifest_for(
        Image::Windows,
        "crc32:aaaa".to_owned(),
        &[
            ("golden.qcow2".to_owned(), 10, "crc32:1".to_owned()),
            ("golden.vhdx".to_owned(), 20, "crc32:2".to_owned()),
        ],
        1_755_600_000,
        "eval.iso".to_owned(),
        "packer 1.16.0".to_owned(),
    );
    assert_eq!(manifest.images.len(), 2);
    assert_eq!(
        manifest.record_for("golden.vhdx").map(|r| r.bytes),
        Some(20)
    );
    assert_eq!(manifest.built_utc, "2025-08-19T10:40:00Z");
    assert_eq!(manifest.image, "windows");
}
