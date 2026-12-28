//! `cargo xtask vm doctor`: the single verification path.
//!
//! Unelevated, read-only, and the one place that answers "can this host run the
//! VM suite". It prints a line per check and exits nonzero if any of them
//! failed. Warnings are for things that block one target or one convenience,
//! failures for things that block everything.
//!
//! [`evaluate`] is a pure function from facts to a report, so every branch in
//! here is tested against a fabricated host rather than against the machine the
//! tests happen to run on.

use std::fmt::Write as _;

use crate::host::facts::{
    FEATURE_HYPERV, FEATURE_WHPX, FeatureState, HostFacts, REQUIRED_TOOLS, WSL_DISTRO,
};
use crate::provider::firmware;
use crate::provider::hyperv::dhcp::SwitchDhcp;
use crate::provider::target::{HostOs, Image, ProviderKind, Target, provider_for};
use crate::runner::Runner;
use crate::store::inventory::{ImageCondition, Inventory};
use crate::util::{self, format_bytes};

/// Below this, nothing will fit and the doctor says so.
pub const MIN_FREE_BYTES: u64 = 20 * 1024 * 1024 * 1024;

/// Below this, one of the two images fits but not both plus their overlays.
pub const RECOMMENDED_FREE_BYTES: u64 = 80 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Pass,
    Warn,
    Fail,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Warn => "WARN",
            Self::Fail => "FAIL",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub status: Status,
    pub detail: String,
    /// What to do about it, printed under the line.
    pub hint: Option<String>,
}

impl Check {
    fn new(name: impl Into<String>, status: Status, detail: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            status,
            detail: detail.into(),
            hint: None,
        }
    }

    #[must_use]
    fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub checks: Vec<Check>,
}

impl Report {
    pub fn worst(&self) -> Status {
        self.checks
            .iter()
            .map(|c| c.status)
            .max()
            .unwrap_or(Status::Pass)
    }

    pub fn count(&self, status: Status) -> usize {
        self.checks.iter().filter(|c| c.status == status).count()
    }

    pub fn failed(&self) -> bool {
        self.worst() == Status::Fail
    }

    /// Find a check by name, which is how the tests assert on one line without
    /// depending on the order of the rest.
    #[cfg(test)]
    pub fn get(&self, name: &str) -> Option<&Check> {
        self.checks.iter().find(|c| c.name == name)
    }

    pub fn render(&self) -> String {
        let width = self
            .checks
            .iter()
            .map(|c| c.name.len())
            .max()
            .unwrap_or(0)
            .min(34);
        let mut out = String::new();
        for check in &self.checks {
            let _ = writeln!(
                out,
                "{}  {:width$}  {}",
                check.status.label(),
                check.name,
                check.detail
            );
            if let Some(hint) = &check.hint {
                let _ = writeln!(out, "      {:width$}  -> {hint}", "");
            }
        }
        let _ = writeln!(
            out,
            "\n{} passed, {} warnings, {} failed",
            self.count(Status::Pass),
            self.count(Status::Warn),
            self.count(Status::Fail)
        );
        let _ = writeln!(
            out,
            "{}",
            match self.worst() {
                Status::Fail =>
                    "This host cannot run the VM suite yet. Fix the failures above, \
                                 starting with `cargo xtask vm setup` in an elevated shell.",
                Status::Warn => "This host can run what the warnings above do not exclude.",
                Status::Pass => "This host is ready.",
            }
        );
        out
    }
}

/// Turn facts into a verdict.
pub fn evaluate(facts: &HostFacts, inventory: &Inventory, now_unix: u64) -> Report {
    let mut checks = Vec::new();

    if let Some(error) = &facts.probe_error {
        checks.push(
            Check::new("host probe", Status::Fail, error.clone())
                .hint("without it the host checks below cannot be answered"),
        );
    }

    match facts.os() {
        HostOs::Windows => {
            checks.push(Check::new(
                "host",
                Status::Pass,
                format!("{} (Windows host)", facts.description),
            ));
            windows_checks(facts, &mut checks);
        }
        HostOs::Linux => {
            checks.push(Check::new(
                "host",
                Status::Pass,
                format!("{} (Linux host)", facts.description),
            ));
            linux_checks(facts, &mut checks);
        }
        HostOs::Other => {
            checks.push(
                Check::new(
                    "host",
                    Status::Fail,
                    format!("{} is not a supported VM host", facts.description),
                )
                .hint(
                    "macOS coverage runs on hosted CI runners; \
                     `cargo xtask e2e --target host` still works here",
                ),
            );
        }
    }

    tool_checks(facts, &mut checks);
    firmware_check(facts, &mut checks);
    disk_check(facts, &mut checks);
    image_checks(inventory, now_unix, &mut checks);

    Report { checks }
}

fn windows_checks(facts: &HostFacts, checks: &mut Vec<Check>) {
    let Some(windows) = &facts.windows else {
        return;
    };
    windows_hypervisor_checks(windows, checks);
    windows_access_checks(windows, checks);
    switch_dhcp_check(windows, checks);
}

/// Is the Default Switch's DHCP server there to give the Windows guest an
/// address?
///
/// A warning rather than a failure, because only the Windows guest is on that
/// switch: the Linux guest runs under QEMU with its own network. Not asked
/// without the Hyper-V feature, since there is no switch to ask about.
fn switch_dhcp_check(windows: &crate::host::facts::WindowsFacts, checks: &mut Vec<Check>) {
    if windows.feature(FEATURE_HYPERV) != FeatureState::Enabled {
        return;
    }
    checks.push(match &windows.switch_dhcp {
        SwitchDhcp::Listening { address } => Check::new(
            "default switch dhcp",
            Status::Pass,
            format!("listening on {address}:67"),
        ),
        SwitchDhcp::Silent { address } => Check::new(
            "default switch dhcp",
            Status::Warn,
            format!(
                "nothing listens on {address}:67, so the Windows guest would never get an \
                 address"
            ),
        )
        .hint(
            "with no guest running, in an elevated PowerShell: \
             `wsl --shutdown; Restart-Service hns -Force`, or restart the host. It has been \
             seen to stop after the host resumed from sleep",
        ),
        SwitchDhcp::Unknown => Check::new(
            "default switch dhcp",
            Status::Warn,
            "could not be determined: no IPv4 address on the Default Switch was found",
        )
        .hint("only the Windows guest needs it; `vm up windows` asks again before it boots"),
    });
}

/// Can this host run a hypervisor at all, and is one running?
fn windows_hypervisor_checks(windows: &crate::host::facts::WindowsFacts, checks: &mut Vec<Check>) {
    checks.push(if windows.edition_supports_hyperv() {
        Check::new("windows edition", Status::Pass, "supports Hyper-V")
    } else {
        Check::new(
            "windows edition",
            Status::Fail,
            format!("{} has no Hyper-V", windows.caption),
        )
        .hint("the Windows guest needs Pro, Enterprise, or Education")
    });

    let hyperv = windows.feature(FEATURE_HYPERV);
    checks.push(match hyperv {
        FeatureState::Enabled => Check::new("hyper-v feature", Status::Pass, "enabled"),
        state => Check::new("hyper-v feature", Status::Fail, state.label())
            .hint("`cargo xtask vm setup` enables it; it needs a restart afterwards"),
    });

    let whpx = windows.feature(FEATURE_WHPX);
    checks.push(match whpx {
        FeatureState::Enabled => Check::new("hypervisor platform", Status::Pass, "enabled"),
        state => Check::new("hypervisor platform", Status::Fail, state.label()).hint(
            "QEMU's WHPX acceleration needs it; `cargo xtask vm setup` enables it \
             alongside Hyper-V",
        ),
    });

    // Decision 2: the firmware flag is consulted whenever no hypervisor is
    // running, and only then, because it can read false while Hyper-V owns
    // VT-x. Ordering it after the feature check made a host with the feature
    // enabled and virtualization off in the BIOS wait forever for a restart
    // that could not help, with the doctor exiting 0 the whole time.
    checks.push(if windows.hypervisor_present {
        Check::new(
            "hypervisor running",
            Status::Pass,
            "a hypervisor is running",
        )
    } else if windows.virtualization_firmware_enabled == Some(false) {
        Check::new(
            "hypervisor running",
            Status::Fail,
            "no hypervisor is running, and the firmware reports hardware \
             virtualization disabled",
        )
        .hint(
            "enable VT-x (Intel) or SVM / AMD-V (AMD) in the firmware setup; \
             no amount of restarting will start a hypervisor without it",
        )
    } else if hyperv == FeatureState::Enabled {
        Check::new(
            "hypervisor running",
            Status::Warn,
            "the features are enabled but no hypervisor is running",
        )
        .hint("this is what a pending restart looks like; restart, then run the doctor again")
    } else {
        Check::new(
            "hypervisor running",
            Status::Warn,
            "no hypervisor is running yet",
        )
        .hint("expected until the Hyper-V feature is enabled and the host restarted")
    });
}

/// Is the management service there, can this session drive it, and is the WSL
/// distribution that builds the Linux guest's binaries in place?
fn windows_access_checks(windows: &crate::host::facts::WindowsFacts, checks: &mut Vec<Check>) {
    checks.push(
        match (
            windows.feature(FEATURE_HYPERV),
            windows.vmms_state.as_deref(),
        ) {
            (FeatureState::Enabled, Some("Running")) => {
                Check::new("vmms service", Status::Pass, "running")
            }
            (FeatureState::Enabled, Some(state)) => {
                Check::new("vmms service", Status::Warn, format!("state is {state}")).hint(
                    "the Hyper-V management service is installed but not running; it is \
                     trigger-started, so this only matters if starting a VM then fails",
                )
            }
            (FeatureState::Enabled, None) => Check::new(
                "vmms service",
                Status::Fail,
                "the Hyper-V management service is not installed",
            ),
            (_, _) => Check::new(
                "vmms service",
                Status::Warn,
                "not present, which follows from the Hyper-V feature above",
            ),
        },
    );

    checks.push(if windows.in_hyperv_admins {
        Check::new(
            "hyper-v administrators",
            Status::Pass,
            "the current session is a member",
        )
    } else {
        Check::new(
            "hyper-v administrators",
            Status::Fail,
            "the current session is not a member",
        )
        .hint(
            "`cargo xtask vm setup` adds you; the membership only reaches your token \
             after signing out and back in",
        )
    });

    checks.push(match windows.distro(WSL_DISTRO) {
        Some(distro) if distro.version >= 2 => Check::new(
            "wsl distro",
            Status::Pass,
            format!("{} is registered (WSL {})", distro.name, distro.version),
        ),
        Some(distro) => Check::new(
            "wsl distro",
            Status::Fail,
            format!("{} is on WSL {}", distro.name, distro.version),
        )
        .hint(format!("`wsl --set-version {WSL_DISTRO} 2`")),
        None => Check::new(
            "wsl distro",
            Status::Warn,
            format!("{WSL_DISTRO} is not registered"),
        )
        .hint("only `cargo xtask e2e --target linux` needs it; `cargo xtask vm setup` installs it"),
    });
}

fn linux_checks(facts: &HostFacts, checks: &mut Vec<Check>) {
    let Some(linux) = &facts.linux else {
        return;
    };

    checks.push(if !linux.kvm_present {
        Check::new("kvm", Status::Fail, "/dev/kvm does not exist")
            .hint("enable virtualization in the firmware and load the kvm_intel or kvm_amd module")
    } else if linux.kvm_writable {
        Check::new("kvm", Status::Pass, "/dev/kvm is writable")
    } else if linux.in_kvm_group() {
        Check::new(
            "kvm",
            Status::Fail,
            "/dev/kvm exists and you are in the kvm group, but it is not writable",
        )
        .hint("check the device permissions: udev usually grants the kvm group write access")
    } else {
        Check::new("kvm", Status::Fail, "/dev/kvm is not writable")
            .hint("`cargo xtask vm setup` adds you to the kvm group; log out and back in after")
    });
}

fn tool_checks(facts: &HostFacts, checks: &mut Vec<Check>) {
    for tool in REQUIRED_TOOLS {
        checks.push(match facts.tool(tool) {
            Some(path) => Check::new(tool, Status::Pass, path.display().to_string()),
            None => Check::new(tool, Status::Fail, "not found").hint(hint_for_tool(tool)),
        });
    }

    // Packer shells out for this and fails at once without it, and it is
    // needed for both images: each template hands its guest a small CD, the
    // Linux one its cloud-init seed and the Windows one its unattend file.
    checks.push(match (facts.iso_tool(), facts.iso_tool_installed()) {
        (Some(tool), _) => Check::new(
            "iso builder",
            Status::Pass,
            format!("{tool}, which is the one Packer will use"),
        ),
        // Installed, but this shell started before winget put it on PATH. Not a
        // failure: a new shell finds it, and the build passes the directory to
        // Packer regardless.
        (None, Some(tool)) => Check::new(
            "iso builder",
            Status::Warn,
            format!("{tool} is installed but not on this shell's PATH yet"),
        )
        .hint(
            "open a new shell to pick it up; `cargo xtask vm build-image` hands \
             Packer the directory either way",
        ),
        (None, None) => Check::new(
            "iso builder",
            Status::Fail,
            format!(
                "none of {} is on PATH",
                crate::host::facts::PACKER_ISO_TOOLS.join(", ")
            ),
        )
        .hint(iso_builder_hint(facts.os())),
    });

    checks.push(match &facts.vnc_viewer {
        Some(path) => Check::new("vnc viewer", Status::Pass, path.display().to_string()),
        None => Check::new("vnc viewer", Status::Warn, "none found").hint(vnc_viewer_hint(
            facts.os(),
            &crate::host::facts::VNC_VIEWERS,
        )),
    });

    if facts.os() == HostOs::Windows {
        checks.push(match facts.tool("vmconnect") {
            Some(path) => Check::new("vmconnect", Status::Pass, path.display().to_string()),
            None => Check::new("vmconnect", Status::Warn, "not found").hint(
                "`cargo xtask vm view windows` uses it; it ships with the Hyper-V \
                 management tools",
            ),
        });
    }
}

/// What to install when no VNC viewer was found, and what was looked for.
///
/// The names are listed because that is the actionable half: a host may well
/// have a viewer under a name nothing here knows, and there is no way to tell
/// that from "none found" alone. `vm setup` does not install one, because a
/// missing viewer costs a printed address rather than a run.
fn vnc_viewer_hint(host: HostOs, looked_for: &[&str]) -> String {
    let install = match host {
        HostOs::Windows => "`scoop install tightvnc` is one",
        HostOs::Linux => "`apt install tigervnc-viewer` is one",
        HostOs::Other => "TigerVNC is one",
    };
    format!(
        "only `cargo xtask vm view` of a QEMU guest needs one; without it the \
         VNC address is printed instead. {install}. Looked for: {}.",
        looked_for.join(", ")
    )
}

/// Where an ISO builder comes from on this host.
fn iso_builder_hint(host: HostOs) -> String {
    match host {
        HostOs::Windows => format!(
            "`cargo xtask vm setup` installs it (winget package {})",
            crate::commands::setup::WINGET_OSCDIMG
        ),
        _ => "`cargo xtask vm setup` installs xorriso".to_owned(),
    }
}

fn hint_for_tool(tool: &str) -> String {
    match tool {
        "packer" => {
            "`cargo xtask vm setup` installs it (winget package Hashicorp.Packer)".to_owned()
        }
        _ if tool.starts_with("qemu") => format!(
            "`cargo xtask vm setup` installs QEMU (winget package \
             SoftwareFreedomConservancy.QEMU) and puts {tool} on PATH; \
             the installer itself does neither"
        ),
        _ => format!("{tool} ships with the OpenSSH client; install it and put it on PATH"),
    }
}

/// The UEFI firmware the Windows guest boots on, where the host has to supply
/// it.
///
/// Asked only on a host that runs that guest under QEMU, which is a Linux one:
/// a Windows host runs it on Hyper-V, whose generation 2 VM brings its own
/// firmware. A warning rather than a failure, because it blocks the Windows
/// image and nothing else.
///
/// It exists because its absence used to surface twelve minutes into
/// `build-image windows`, after the 6.6 GiB ISO download, in a message that
/// pointed at this command for the list of places it looked. This is that list.
fn firmware_check(facts: &HostFacts, checks: &mut Vec<Check>) {
    if provider_for(facts.os(), Target::Windows) != Some(ProviderKind::Qemu) {
        return;
    }
    checks.push(match &facts.uefi_firmware {
        Some(found) => Check::new(
            "uefi firmware",
            Status::Pass,
            found.code.display().to_string(),
        ),
        None => Check::new("uefi firmware", Status::Warn, "none found").hint(format!(
            "only the Windows image needs it, and only under QEMU; \
             `cargo xtask vm setup` installs the ovmf package. Looked for: {}.",
            firmware::searched(facts.os(), facts.tool("qemu-system-x86_64"))
        )),
    });
}

fn disk_check(facts: &HostFacts, checks: &mut Vec<Check>) {
    checks.push(match facts.free_bytes {
        None => Check::new("disk space", Status::Warn, "could not be determined"),
        Some(free) if free < MIN_FREE_BYTES => Check::new(
            "disk space",
            Status::Fail,
            format!(
                "{} free, less than the {} minimum",
                format_bytes(free),
                format_bytes(MIN_FREE_BYTES)
            ),
        )
        .hint("`cargo xtask vm status` shows what the image store is using"),
        Some(free) if free < RECOMMENDED_FREE_BYTES => Check::new(
            "disk space",
            Status::Warn,
            format!(
                "{} free; both images plus overlays want about {}",
                format_bytes(free),
                format_bytes(RECOMMENDED_FREE_BYTES)
            ),
        ),
        Some(free) => Check::new(
            "disk space",
            Status::Pass,
            format!("{} free", format_bytes(free)),
        ),
    });
}

fn image_checks(inventory: &Inventory, now_unix: u64, checks: &mut Vec<Check>) {
    for image in Image::ALL {
        let name = format!("{image} image");
        let Some(entry) = inventory.for_image(image) else {
            checks.push(Check::new(name, Status::Warn, "not inspected"));
            continue;
        };
        let condition = entry.condition(now_unix);
        let detail = format!("{}: {}", condition.label(), condition.detail());
        // A missing image is the ordinary state before the first build, so it
        // warns even though it stops a boot. Everything else that stops a boot
        // fails here too: the doctor's severity and the boot gate are the same
        // judgement, so they are made by the same function rather than by two
        // lists that can drift apart.
        let status = match condition {
            ImageCondition::Ok => Status::Pass,
            ImageCondition::Missing => Status::Warn,
            ref other if other.blocks_boot() => Status::Fail,
            _ => Status::Warn,
        };
        let check = if status == Status::Pass {
            Check::new(name, status, detail)
        } else {
            Check::new(name, status, detail).hint(format!("`cargo xtask vm build-image {image}`"))
        };
        checks.push(check);
    }
}

/// Collect, evaluate, print. Returns the process exit code.
pub fn run(runner: &dyn Runner) -> Result<u8, String> {
    let store = crate::store::store()?;
    let facts = crate::host::facts::collect(runner, HostOs::current(), store.root());
    let inventory = crate::store::inventory::scan(&store);
    let report = evaluate(&facts, &inventory, util::now_unix());

    println!("host checks for the sunlit-earth VM suite");
    println!("image store: {}", store.root().display());
    println!();
    print!("{}", report.render());

    Ok(u8::from(report.failed()))
}

#[cfg(test)]
mod tests;
