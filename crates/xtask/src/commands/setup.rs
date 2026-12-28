//! `cargo xtask vm setup`: the one command that changes the host.
//!
//! Plan decision 3. Elevated on Windows, unelevated with targeted `sudo` on
//! Linux, idempotent, and it never reboots: it reports what needs a restart or
//! a relogin and hands back to `vm doctor` for confirmation. Deciding what to
//! do is a pure function of the host facts, so "running it twice is a no-op the
//! second time" is a unit test rather than a claim.

use std::fmt::Write as _;

use crate::host::facts::{
    FEATURE_HYPERV, FEATURE_WHPX, FeatureState, HYPERV_ADMINS_SID, HostFacts, WINDOWS_QEMU_DIRS,
    WSL_DISTRO,
};
use crate::provider::target::HostOs;
use crate::runner::{Cmd, Runner, powershell, ps_quote};
use crate::store::Store;

/// The winget package identifiers, verified against the community repository on
/// 2026-08-19. Note the lowercase `c` in `Hashicorp`: the manifest folder is
/// `manifests/h/Hashicorp/Packer` even though the publisher writes it `HashiCorp`.
pub const WINGET_QEMU: &str = "SoftwareFreedomConservancy.QEMU";
pub const WINGET_PACKER: &str = "Hashicorp.Packer";

/// The ISO builder, for Packer's `cd_content`.
///
/// Verified against the live winget source on 2026-08-20: a portable package,
/// one 140 KB executable pulled hash-pinned from Microsoft's public symbol
/// server, declaring `oscdimg` as its command so winget links it onto `PATH`.
/// That is the tool Packer looks for last but the only one of its four with a
/// one-command install on Windows: there is no winget package for xorriso or
/// mkisofs, `hdiutil` is macOS only, and the other route to `oscdimg` is the
/// Windows ADK, which is several gigabytes for the same binary and does not
/// put it on `PATH` afterwards.
///
/// Two caveats worth knowing rather than discovering. The manifest is a
/// community submission rather than a Microsoft-published package, and the
/// binary is proprietary with no clear standalone redistribution grant, so it
/// is reasonable for a developer to install and not something to vendor. On
/// Linux the equivalent is xorriso, which every distribution packages.
pub const WINGET_OSCDIMG: &str = "Microsoft.OSCDIMG";

/// The script one winget step runs.
///
/// It asks before it installs, for two reasons. Detection reads this process's
/// `PATH`, which cannot see the links directory winget appended during an
/// earlier run in the same shell, so a step can be planned for a package that
/// is already there. And `winget install` on a package it finds installed does
/// not exit zero: it tries an upgrade, finds none, and fails, which a second
/// `vm setup` in the same shell then reported as two broken steps.
///
/// Which code winget used is not recoverable from here, because
/// `powershell.exe -EncodedCommand` collapses a native command's exit code to
/// 1, so the script decides for itself and says which case it was.
pub fn winget_install_script(id: &str) -> String {
    format!(
        "$id = '{id}'\n\
         winget list --id $id --exact --accept-source-agreements 2>$null | Out-Null\n\
         if ($LASTEXITCODE -eq 0) {{\n  \
         Write-Output \"$id is already installed\"\n  \
         exit 0\n\
         }}\n\
         winget install --id $id --exact --silent \
         --accept-package-agreements --accept-source-agreements\n\
         $code = $LASTEXITCODE\n\
         if ($code -ne 0) {{\n  \
         winget list --id $id --exact 2>$null | Out-Null\n  \
         if ($LASTEXITCODE -eq 0) {{\n    \
         Write-Output \"winget exited $code, but $id is installed\"\n    \
         exit 0\n  \
         }}\n  \
         Write-Output \"winget install $id failed with exit code $code\"\n  \
         exit 1\n\
         }}"
    )
}

/// Build dependencies for the Linux guest's binaries, matching the list in
/// README.md. `mesa-vulkan-drivers` supplies lavapipe, which is the adapter the
/// GPU tests use.
pub const LINUX_BUILD_DEPS: &str = "build-essential pkg-config clang libclang-dev \
     libfontconfig-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev \
     mesa-vulkan-drivers xvfb";

/// One thing setup may do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub name: &'static str,
    /// The script to run, in the host's shell.
    pub script: String,
    /// False when the host is already in the desired state.
    pub needed: bool,
    /// Why it is needed, or why it was skipped.
    pub note: String,
    /// Whether finishing this step can leave a restart pending.
    pub may_need_restart: bool,
    /// Whether its effect only reaches a new logon session.
    pub needs_relogin: bool,
}

impl Step {
    fn new(name: &'static str, script: String, needed: bool, note: impl Into<String>) -> Self {
        Self {
            name,
            script,
            needed,
            note: note.into(),
            may_need_restart: false,
            needs_relogin: false,
        }
    }

    #[must_use]
    fn restart(mut self) -> Self {
        self.may_need_restart = true;
        self
    }

    #[must_use]
    fn relogin(mut self) -> Self {
        self.needs_relogin = true;
        self
    }
}

/// What setup knows before it starts.
#[derive(Debug, Clone, Default)]
pub struct SetupInputs {
    pub facts: HostFacts,
    /// Whether the WSL distribution already has the toolchain and the build
    /// dependencies. Probed by the setup command, because asking costs a distro
    /// start and the doctor is not allowed to change anything.
    pub wsl_ready: bool,
    pub ssh_key_present: bool,
}

/// The Windows plan.
pub fn windows_plan(inputs: &SetupInputs, store: &Store) -> Vec<Step> {
    let mut steps = windows_feature_steps(inputs);
    steps.extend(windows_tool_steps(inputs));
    steps.extend(windows_access_steps(inputs));
    steps.push(ssh_key_step(inputs, store, HostOs::Windows));
    steps
}

/// The two optional features, enabled without restarting.
fn windows_feature_steps(inputs: &SetupInputs) -> Vec<Step> {
    let windows = inputs.facts.windows.clone().unwrap_or_default();
    let mut steps = Vec::new();
    for (name, feature, why) in [
        (
            "hyper-v feature",
            FEATURE_HYPERV,
            "the Windows guest runs on Hyper-V",
        ),
        (
            "hypervisor platform",
            FEATURE_WHPX,
            "QEMU's WHPX acceleration runs on top of the Hyper-V hypervisor",
        ),
    ] {
        let state = windows.feature(feature);
        steps.push(
            Step::new(
                name,
                format!(
                    "$result = Enable-WindowsOptionalFeature -Online -FeatureName {feature} \
                     -All -NoRestart\nWrite-Output \"RESTART_NEEDED=$($result.RestartNeeded)\""
                ),
                state != FeatureState::Enabled,
                if state == FeatureState::Enabled {
                    "already enabled".to_owned()
                } else {
                    why.to_owned()
                },
            )
            .restart(),
        );
    }
    steps
}

/// QEMU and Packer, including the `PATH` entry the QEMU installer omits.
fn windows_tool_steps(inputs: &SetupInputs) -> Vec<Step> {
    let facts = &inputs.facts;
    let windows = facts.windows.clone().unwrap_or_default();
    let mut steps = Vec::new();

    let qemu_present = facts.tool("qemu-system-x86_64").is_some();
    steps.push(Step::new(
        "qemu",
        winget_install_script(WINGET_QEMU),
        !qemu_present,
        if qemu_present {
            "already installed".to_owned()
        } else {
            format!("winget package {WINGET_QEMU}")
        },
    ));

    // The QEMU installer writes no environment key at all, so a perfectly good
    // install stays invisible to every tool that looks on PATH.
    let qemu_dir = WINDOWS_QEMU_DIRS[0];
    let path_ok = windows.path_contains(qemu_dir);
    steps.push(
        Step::new(
            "qemu on PATH",
            format!(
                "$dir = {dir}\n\
                 $current = [Environment]::GetEnvironmentVariable('Path','Machine')\n\
                 if ($current -split ';' -notcontains $dir) {{\n  \
                 [Environment]::SetEnvironmentVariable('Path', ($current.TrimEnd(';') + ';' + $dir), 'Machine')\n\
                 }}",
                dir = ps_quote(qemu_dir)
            ),
            !path_ok,
            if path_ok {
                format!("{qemu_dir} is already on PATH")
            } else {
                format!("the QEMU installer does not put {qemu_dir} on PATH")
            },
        )
        .relogin(),
    );

    // Packer shells out to build the small CD each template hands its guest,
    // and fails at once if it cannot find a tool for it.
    // Whether it is installed is the question, not whether this shell can see
    // it yet: a second copy of a tool winget already has is not an improvement.
    let iso_present = inputs.facts.iso_tool_installed().is_some();
    steps.push(Step::new(
        "iso builder",
        winget_install_script(WINGET_OSCDIMG),
        !iso_present,
        if iso_present {
            "already installed".to_owned()
        } else {
            format!("winget package {WINGET_OSCDIMG}, a 140 KB portable oscdimg")
        },
    ));

    let packer_present = facts.tool("packer").is_some();
    steps.push(Step::new(
        "packer",
        winget_install_script(WINGET_PACKER),
        !packer_present,
        if packer_present {
            "already installed".to_owned()
        } else {
            format!("winget package {WINGET_PACKER}, which does land on PATH")
        },
    ));
    steps
}

/// Group membership and the WSL distribution, the two things whose effect
/// arrives in a later session rather than immediately.
fn windows_access_steps(inputs: &SetupInputs) -> Vec<Step> {
    let windows = inputs.facts.windows.clone().unwrap_or_default();
    let mut steps = Vec::new();

    steps.push(
        Step::new(
            "hyper-v administrators",
            format!(
                // Both halves tolerate the state they are trying to reach, and
                // neither hides an error behind an exit code. Enumerating a
                // group with a member whose SID no longer resolves fails, and a
                // suppressed failure would still leave powershell.exe exiting 1,
                // reporting a step that worked as one that did not; and a
                // membership this process cannot see is better answered by
                // trying to add it than by guessing.
                "$group = Get-LocalGroup -SID '{HYPERV_ADMINS_SID}'\n\
                 $user = [Security.Principal.WindowsIdentity]::GetCurrent().Name\n\
                 $members = @()\n\
                 try {{ $members = @(Get-LocalGroupMember -Group $group -ErrorAction Stop) }} \
                 catch {{ }}\n\
                 if (-not ($members | Where-Object {{ $_.Name -eq $user }})) {{\n  \
                 try {{ Add-LocalGroupMember -Group $group -Member $user -ErrorAction Stop }} \
                 catch {{\n    \
                 if ($_.CategoryInfo.Category -ne 'ResourceExists') {{ throw }}\n  \
                 }}\n}}"
            ),
            !windows.in_hyperv_admins,
            if windows.in_hyperv_admins {
                "already a member".to_owned()
            } else {
                "membership is what lets e2e, vm status, and vm down drive Hyper-V \
                 without elevation"
                    .to_owned()
            },
        )
        .relogin(),
    );

    // `--no-launch` registers the application but not the distribution for an
    // Appx-based distro such as Ubuntu-22.04, so the launcher still has to run
    // once; `install --root` is the documented way to do that without the
    // interactive account prompt (microsoft/WSL issues 10646 and 10386,
    // microsoft/WSL-DistroLauncher).
    let distro_present = windows.distro(WSL_DISTRO).is_some();
    steps.push(Step::new(
        "wsl distro",
        format!(
            "wsl.exe --install -d {WSL_DISTRO} --no-launch\n\
             ubuntu2204.exe install --root"
        ),
        !distro_present,
        if distro_present {
            format!("{WSL_DISTRO} is already registered")
        } else {
            format!(
                "{WSL_DISTRO} builds the Linux guest's binaries, against an \
                 older glibc than the guest's"
            )
        },
    ));

    steps.push(Step::new(
        "wsl build dependencies",
        format!(
            "wsl.exe -d {WSL_DISTRO} --user root -- bash -lc {script}",
            script = ps_quote(&wsl_provision_script())
        ),
        !inputs.wsl_ready,
        if inputs.wsl_ready {
            "the toolchain and build dependencies are present".to_owned()
        } else {
            "the Rust toolchain and the build dependencies from README.md".to_owned()
        },
    ));

    steps
}

/// The Linux plan.
pub fn linux_plan(inputs: &SetupInputs, store: &Store) -> Vec<Step> {
    let facts = &inputs.facts;
    let linux = facts.linux.clone().unwrap_or_default();
    let mut steps = Vec::new();

    let qemu_present =
        facts.tool("qemu-system-x86_64").is_some() && facts.tool("qemu-img").is_some();
    let iso_present = inputs.facts.iso_tool_installed().is_some();
    steps.push(Step::new(
        "iso builder",
        "sudo apt-get update && sudo apt-get install -y xorriso".to_owned(),
        !iso_present,
        if iso_present {
            "already installed".to_owned()
        } else {
            "Packer shells out to xorriso to build the CD each template hands its guest".to_owned()
        },
    ));

    steps.push(Step::new(
        "qemu",
        "sudo apt-get update && sudo apt-get install -y qemu-system-x86 qemu-utils".to_owned(),
        !qemu_present,
        if qemu_present {
            "already installed".to_owned()
        } else {
            "qemu-system-x86 and qemu-utils".to_owned()
        },
    ));

    // Only the Windows guest needs it, and only under QEMU, which is what a
    // Linux host runs it on. It is a few megabytes, so it is installed with
    // the rest rather than left for `build-image windows` to discover an hour
    // in.
    let firmware_present = facts.uefi_firmware.is_some();
    steps.push(Step::new(
        "uefi firmware",
        "sudo apt-get update && sudo apt-get install -y ovmf".to_owned(),
        !firmware_present,
        if firmware_present {
            "already installed".to_owned()
        } else {
            "the Windows guest boots under QEMU only with OVMF".to_owned()
        },
    ));

    // Packer is not in the Ubuntu archive; this is HashiCorp's documented apt
    // repository, added explicitly rather than silently.
    let packer_present = facts.tool("packer").is_some();
    steps.push(Step::new(
        "packer",
        "wget -qO- https://apt.releases.hashicorp.com/gpg | \
         sudo gpg --dearmor -o /usr/share/keyrings/hashicorp-archive-keyring.gpg && \
         echo \"deb [signed-by=/usr/share/keyrings/hashicorp-archive-keyring.gpg] \
         https://apt.releases.hashicorp.com $(lsb_release -cs) main\" | \
         sudo tee /etc/apt/sources.list.d/hashicorp.list && \
         sudo apt-get update && sudo apt-get install -y packer"
            .to_owned(),
        !packer_present,
        if packer_present {
            "already installed".to_owned()
        } else {
            "from HashiCorp's apt repository, which this step adds".to_owned()
        },
    ));

    steps.push(
        Step::new(
            "kvm group",
            "sudo usermod -aG kvm \"$USER\"".to_owned(),
            !linux.in_kvm_group(),
            if linux.in_kvm_group() {
                "already a member".to_owned()
            } else {
                "write access to /dev/kvm comes from the kvm group".to_owned()
            },
        )
        .relogin(),
    );

    steps.push(ssh_key_step(inputs, store, HostOs::Linux));
    steps
}

fn ssh_key_step(inputs: &SetupInputs, store: &Store, host: HostOs) -> Step {
    let key = store.ssh_key();
    let script = if host == HostOs::Windows {
        format!(
            "New-Item -ItemType Directory -Force -Path {parent} | Out-Null\n\
             ssh-keygen -t ed25519 -N '\"\"' -C 'sunlit-e2e' -f {key}",
            parent = ps_quote(key.parent().unwrap_or(&key)),
            key = ps_quote(&key)
        )
    } else {
        format!(
            "mkdir -p {parent} && ssh-keygen -t ed25519 -N '' -C sunlit-e2e -f {key}",
            parent = shell_quote(&key.parent().unwrap_or(&key).to_string_lossy()),
            key = shell_quote(&key.to_string_lossy())
        )
    };
    Step::new(
        "guest ssh key",
        script,
        !inputs.ssh_key_present,
        if inputs.ssh_key_present {
            "already generated".to_owned()
        } else {
            "one key pair, baked into both golden images at build time".to_owned()
        },
    )
}

/// The script that provisions the WSL distribution, run as root inside it.
pub fn wsl_provision_script() -> String {
    // Runs as root, because apt needs it. The toolchain does not: the build
    // runs as the distribution's default user, and a rustup installed under
    // /root is unreadable to them, so it would be installed and then not
    // found. The default user is the uid 1000 account WSL creates; asking for
    // it by uid avoids depending on what it was named or on whether sudo
    // prompts for a password.
    format!(
        "set -e\n\
         export DEBIAN_FRONTEND=noninteractive\n\
         apt-get update\n\
         apt-get install -y curl {LINUX_BUILD_DEPS}\n\
         build_user=\"$(getent passwd 1000 | cut -d: -f1)\"\n\
         if [ -z \"$build_user\" ]; then\n  \
         echo 'no uid 1000 account in this distribution' >&2\n  \
         exit 1\n\
         fi\n\
         echo \"installing the toolchain for $build_user\"\n\
         su - \"$build_user\" -c 'command -v cargo >/dev/null 2>&1 || curl \
         --proto \"=https\" --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y'\n"
    )
}

/// Single-quote a value for `sh`.
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

/// Parse the `RESTART_NEEDED=True` line an optional-feature step prints.
pub fn parse_restart_needed(stdout: &str) -> Option<bool> {
    stdout.lines().find_map(|line| {
        let value = line.trim().strip_prefix("RESTART_NEEDED=")?;
        match value.trim().to_ascii_lowercase().as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        }
    })
}

/// What running the plan produced.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SetupOutcome {
    pub ran: Vec<&'static str>,
    pub skipped: Vec<&'static str>,
    pub failed: Vec<(&'static str, String)>,
    pub restart_needed: bool,
    pub relogin_needed: bool,
}

/// Run the steps that are needed, in order, stopping at nothing: a failure is
/// recorded and the rest still run, because most of them are independent and a
/// partial setup plus an accurate report beats an early exit.
pub fn execute(runner: &dyn Runner, steps: &[Step], host: HostOs) -> SetupOutcome {
    let mut outcome = SetupOutcome::default();
    for step in steps {
        if !step.needed {
            outcome.skipped.push(step.name);
            continue;
        }
        println!("== {} ({})", step.name, step.note);
        let cmd = if host == HostOs::Windows {
            powershell(&step.script)
        } else {
            Cmd::new("bash").args(["-lc", &step.script])
        };
        match runner.capture(&cmd) {
            Ok(output) if output.success() => {
                if !output.stdout.trim().is_empty() {
                    println!("{}", output.stdout.trim());
                }
                if step.may_need_restart && parse_restart_needed(&output.stdout).unwrap_or(true) {
                    outcome.restart_needed = true;
                }
                if step.needs_relogin {
                    outcome.relogin_needed = true;
                }
                outcome.ran.push(step.name);
            }
            Ok(output) => {
                let detail = if output.stderr.trim().is_empty() {
                    output.stdout.trim().to_owned()
                } else {
                    output.stderr.trim().to_owned()
                };
                outcome
                    .failed
                    .push((step.name, format!("exit {:?}: {detail}", output.code)));
            }
            Err(e) => outcome.failed.push((step.name, e.to_string())),
        }
    }
    outcome
}

/// The closing verdict, which is the whole point of the command reporting
/// rather than performing.
pub fn render_outcome(outcome: &SetupOutcome) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "\n{} run, {} already in place, {} failed",
        outcome.ran.len(),
        outcome.skipped.len(),
        outcome.failed.len()
    );
    for (name, error) in &outcome.failed {
        let _ = writeln!(out, "failed: {name}: {error}");
    }
    if outcome.restart_needed {
        let _ = writeln!(
            out,
            "\nA restart is needed before the hypervisor runs. This command does not perform it."
        );
    }
    if outcome.relogin_needed {
        let _ = writeln!(
            out,
            "\nSign out and back in before the new group membership and PATH reach your session. \
             This command does not perform it."
        );
    }
    let _ = writeln!(
        out,
        "\nThen run `cargo xtask vm doctor` to confirm, and \
         `cargo xtask vm build-image <target>` to build a guest."
    );
    out
}

/// The refusal an unelevated Windows shell gets.
pub fn elevation_message() -> String {
    "`cargo xtask vm setup` changes Windows features and group membership, so it needs an \
     elevated shell.\n\nStart one and run it again:\n  \
     Start-Process powershell -Verb RunAs\n  cd <repo>\n  cargo xtask vm setup\n\n\
     `cargo xtask vm doctor` works unelevated and changes nothing."
        .to_owned()
}

#[cfg(test)]
mod tests;
