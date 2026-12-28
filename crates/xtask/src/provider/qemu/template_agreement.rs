//! The runtime command line and the image build have to choose the same
//! virtual hardware.
//!
//! A guest installed with one network card and booted with another has no
//! driver for what it finds, and the symptom is an SSH wait that times out
//! ten minutes later with nothing on the host to point at. Nothing but a
//! convention connected the two sides, so this reads the templates.

use super::{disk_device_for, display_args, nic_device_for};
use crate::provider::target::{Image, Target};
use crate::store::template_dir;

/// The Packer template of one image. A layer has none: it is provisioned
/// over its parent rather than installed, and `build_layer` is its builder.
fn template(image: Image) -> String {
    let dir = template_dir(image);
    let name = match image {
        Image::Windows => "windows11.pkr.hcl",
        Image::Linux => "debian-13.pkr.hcl",
        Image::LinuxBuilder => "ubuntu-2204.pkr.hcl",
        Image::WindowsBuilder => unreachable!("a layer has no Packer template"),
    };
    std::fs::read_to_string(dir.join(name))
        .unwrap_or_else(|e| panic!("cannot read the {image} template: {e}"))
}

/// Every image Packer builds, which is every one but the layer.
fn packer_images() -> impl Iterator<Item = Image> {
    Image::ALL.into_iter().filter(|image| !image.is_layer())
}

/// The default of one `variable "name" {}` block, since a template has many
/// `default =` lines and only one of them belongs to the variable in hand.
fn variable_default(text: &str, name: &str) -> String {
    let after = text
        .split_once(&format!("variable \"{name}\" {{"))
        .unwrap_or_else(|| panic!("no variable {name} in the template"))
        .1;
    let block = after
        .split_once('}')
        .unwrap_or_else(|| panic!("variable {name} has no closing brace"))
        .0;
    setting(block, "default")
}

/// The value of a `key = "value"` line in an HCL template.
fn setting(text: &str, key: &str) -> String {
    text.lines()
        .find_map(|line| {
            let (found, value) = line.split_once('=')?;
            (found.trim() == key).then(|| value.trim().trim_matches('"').to_owned())
        })
        .unwrap_or_else(|| panic!("no {key} in the template"))
}

#[test]
fn the_windows_template_installs_on_at_least_two_cores() {
    // Windows 11 Setup refuses a single-core processor outright, and the
    // unattend file's BypassCPUCheck does not cover that check, so this is a
    // floor rather than a preference. It is pinned because one vCPU is the
    // workaround for the WHPX reset fault and would otherwise look like a
    // free choice to make here.
    let cores: u32 = variable_default(&template(Image::Windows), "cpus")
        .parse()
        .expect("the cpus default is a number");
    assert!(cores >= 2, "Windows 11 Setup refuses {cores} core(s)");
}

#[test]
fn the_windows_template_does_not_leave_the_guest_cpu_at_qemus_default() {
    // QEMU's default `qemu64` is what makes WHPX abort a Windows guest the
    // moment its boot manager runs, and the symptom is an image build that
    // sits at the firmware logo until Packer's SSH timeout. The runtime
    // side of this is asserted next to the other launch arguments, and it
    // covers both guests; only the Windows *install* has been seen to need
    // it, and asking for it in the Linux template too would invalidate
    // every Linux image already built for no behaviour anyone has observed.
    assert!(
        template(Image::Windows).contains(r#"["-cpu", "max"]"#),
        "the Windows template leaves the guest CPU at QEMU's default"
    );
}

#[test]
fn the_boot_key_is_pressed_over_qmp_rather_than_typed_by_packer() {
    // Packer logs every keystroke it sends over VNC and the guest receives
    // none of them on this host, so the template asks Packer to type
    // nothing and opens a monitor for the xtask to press the key on. The
    // port has to be the one the xtask presses.
    let text = template(Image::Windows);
    assert!(text.contains("boot_command = []"), "{text}");
    assert!(
        text.contains(r#"["-qmp", "tcp:127.0.0.1:${var.qmp_port}"#),
        "{text}"
    );
    let port = crate::commands::build_image::BUILD_QMP_PORT.to_string();
    assert!(
        text.contains(&format!("default = \"{port}\"")),
        "the template's qmp_port default is not {port}"
    );
    assert_ne!(
        crate::commands::build_image::BUILD_QMP_PORT,
        super::QMP_PORT,
        "a build and a running guest would fight over the monitor"
    );
}

#[test]
fn the_windows_template_boots_its_installation_media_first() {
    // Without this the "Press any key to boot from CD or DVD" prompt never
    // appears, and no keypress can rescue the build.
    let text = template(Image::Windows);
    assert!(text.contains(r#"["-boot", "order=d"]"#), "{text}");
}

#[test]
fn the_runtime_devices_match_the_templates() {
    for image in packer_images() {
        let text = template(image);

        // Packer spells the network device the way QEMU's -device does.
        assert_eq!(
            setting(&text, "net_device"),
            nic_device_for(image.target()),
            "{image}: the image is installed with a different NIC than it boots with"
        );

        // The disk is spelled as an interface in Packer and as a device at
        // runtime, so the pairing is stated rather than compared.
        let expected_interface = match disk_device_for(image.target()) {
            "ide-hd" => "ide",
            "virtio-blk-pci" => "virtio",
            other => panic!("unmapped disk device {other}"),
        };
        assert_eq!(
            setting(&text, "disk_interface"),
            expected_interface,
            "{image}: the image is installed on a different disk controller than it boots from"
        );

        // Both machines are q35, which is what makes an ide-hd device land
        // on a SATA controller rather than a legacy IDE one.
        assert_eq!(setting(&text, "machine_type"), "q35", "{image}");

        // The display is runtime-only: Packer never sees it, so this only
        // checks the device is one QEMU knows, in the form it takes it.
        let display = display_args(image.target(), (1920, 1080), 1).join(" ");
        assert!(
            ["-vga std", "-device virtio-vga,"]
                .iter()
                .any(|known| display.starts_with(known)),
            "{image}: unknown display arguments {display}"
        );
    }
}

#[test]
fn the_windows_guest_boots_devices_a_stock_install_has_drivers_for() {
    // The whole reason for the split: no virtio drivers are injected, so
    // both of these have to be things Windows ships a driver for.
    assert_eq!(nic_device_for(Target::Windows), "e1000");
    assert_eq!(disk_device_for(Target::Windows), "ide-hd");
    assert_ne!(
        nic_device_for(Target::Windows),
        nic_device_for(Target::Linux)
    );
}
