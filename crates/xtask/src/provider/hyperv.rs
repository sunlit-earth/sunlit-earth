//! The `Hyper-V` provider: `PowerShell` cmdlets and a differencing VHDX.
//!
//! Used for the Windows guest on a Windows host, which is the configuration the
//! product ships on. Everything here goes through `powershell.exe`; there is no
//! management API worth linking for eight commands.
//!
//! Unlike QEMU there is no process of ours to watch and no port to forward: the
//! hypervisor owns the VM, the guest gets an address from the Default Switch,
//! and both liveness and reachability are questions to ask the hypervisor.

pub mod dhcp;
pub mod screen;
pub mod scripts;
pub mod vmconnect;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::guest::ssh::SshTarget;
use crate::provider::Stopped;
use crate::provider::console;
use crate::provider::target::{HostOs, Image, ProviderKind, Target};
use crate::runner::{Cmd, Runner, powershell, ps_quote};
use crate::store::Store;
use crate::store::state::{RunState, StartReason};
use crate::util;

use self::dhcp::{SwitchDhcp, parse_switch_dhcp, silent_dhcp_message, switch_dhcp_script};
use self::screen::{console_resolution, parse_work_area, view_note, work_area_script};
use self::scripts::{
    address_script, answered, create_script, destroy_script, first_usable_ipv4, id_script,
    parse_addresses, parse_id, parse_state, shutdown_script, state_script, turn_off_script,
};
use self::vmconnect::{
    VMCONNECT_SERVER, forget_settings, vmconnect_settings, vmconnect_settings_path,
};

/// The virtual switch every client Windows has out of the box. It NATs the
/// guest onto the host, which is all this needs and is why it is not worth
/// creating one.
pub const SWITCH: &str = "Default Switch";

/// How long to wait for the guest to report an address.
pub const ADDRESS_TIMEOUT: Duration = Duration::from_mins(5);

/// The account the golden image creates.
pub const GUEST_USER: &str = "tester";

// Memory and processors come from `crate::provider::resources_for`, which the
// QEMU launch reads too: an image has one machine size whichever hypervisor is
// holding it, and a builder gets more of the host than a desktop guest does.

/// The `Hyper-V` provider.
pub struct HypervProvider<'a> {
    runner: &'a dyn Runner,
    store: &'a Store,
    host: HostOs,
}

impl<'a> HypervProvider<'a> {
    pub fn new(runner: &'a dyn Runner, store: &'a Store, host: HostOs) -> Self {
        Self {
            runner,
            store,
            host,
        }
    }

    fn run_script(&self, script: &str) -> Result<String, String> {
        let out = self
            .runner
            .capture(&powershell(script))
            .map_err(|e| format!("cannot run powershell.exe: {e}"))?;
        if out.success() {
            Ok(out.stdout)
        } else {
            Err(format!(
                "Hyper-V refused: exit {:?}: {}",
                out.code,
                out.stderr.trim()
            ))
        }
    }

    /// The VM's state, `None` if it is not registered.
    ///
    /// The error is kept rather than swallowed: "the cmdlets did not work"
    /// and "there is no such VM" are the same answer to `is_running` and very
    /// different answers to "may I delete this disk now". Which is why the
    /// answer has to be the script's own word for it rather than its exit code;
    /// see [`scripts::QUERY_OK`].
    fn query_state(&self, name: &str) -> Result<Option<String>, String> {
        let out = self.run_script(&state_script(name))?;
        if !answered(&out) {
            return Err(format!(
                "the query about {name} did not run to the end, so whether it \
                 exists is unknown. Its output was: {}",
                out.trim()
            ));
        }
        Ok(parse_state(&out))
    }

    /// The console resolution for a guest about to be created, said out loud.
    ///
    /// Printed because all three answers are ones somebody would want to know
    /// about: a size asked for, a size derived from this screen, and the small
    /// default that means the screen could not be read. Without the line, the
    /// last of those is indistinguishable from nothing having changed.
    pub fn console_size(&self) -> (u32, u32) {
        let requested = console::requested_resolution(true);
        let area = self
            .runner
            .capture(&powershell(&work_area_script()))
            .ok()
            .filter(crate::runner::CommandOutput::success)
            .and_then(|out| parse_work_area(&out.stdout));
        let (width, height) = console_resolution(requested, area);
        let env = console::RESOLUTION_ENV;
        match (requested, area) {
            (Some(_), _) => println!("console: {width}x{height}, from {env}"),
            (None, Some((aw, ah))) => {
                println!("console: {width}x{height}, the largest that fits this host's {aw}x{ah}");
            }
            (None, None) => println!(
                "console: {width}x{height}; this host's screen size could not be read, \
                 and {env} sets it explicitly"
            ),
        }
        (width, height)
    }

    /// Write `vmconnect`'s settings for this guest, so its connection dialog
    /// does not open.
    ///
    /// The dialog asks which resolution to use and whether to share local
    /// devices. Neither question has an interesting answer for a guest that will
    /// be discarded, and the checkbox that remembers them is filed under the
    /// VM's identifier, which is new every time one boots: answering it by hand
    /// lasts exactly until the next `vm up`. So the file is written before
    /// `vmconnect` starts.
    ///
    /// Best effort throughout. Every failure in here costs one dialog, so a
    /// missing `%APPDATA%`, a VM that cannot be found, or an unwritable
    /// directory are all reasons to carry on quietly rather than to refuse to
    /// open a console.
    fn answer_connection_dialog(&self, state: &RunState) {
        let Some(app_data) = std::env::var_os("APPDATA").map(PathBuf::from) else {
            return;
        };
        let Ok(out) = self.run_script(&id_script(&state.vm_name)) else {
            return;
        };
        let Some(id) = parse_id(&out) else {
            return;
        };
        let path = vmconnect_settings_path(&app_data, &id);
        if let Some(dir) = path.parent()
            && std::fs::create_dir_all(dir).is_err()
        {
            return;
        }
        let settings = vmconnect_settings(&state.vm_name, self.console_size_quietly());
        let _ = std::fs::write(&path, settings);
        forget_settings(&app_data, &state.vm_name, Some(&path));
    }

    /// The console size, without repeating the line that explains it.
    ///
    /// `view` runs long after the guest was created, so the choice has already
    /// been made and printed once; saying it again would suggest something had
    /// changed.
    fn console_size_quietly(&self) -> (u32, u32) {
        let requested = console::requested_resolution(false);
        let area = self
            .runner
            .capture(&powershell(&work_area_script()))
            .ok()
            .filter(crate::runner::CommandOutput::success)
            .and_then(|out| parse_work_area(&out.stdout));
        console_resolution(requested, area)
    }

    /// Poll until the VM is `Off`, up to `grace`.
    ///
    /// A confirmation rather than the wait itself, since both scripts that reach
    /// it are bounded already: the shutdown request waits out decision 2's grace
    /// inside `Wait-Job`, and a turn-off is immediate. `Duration::ZERO` asks the
    /// question once, which is what a caller that has already waited wants; a
    /// real grace is for the turn-off, whose completion is asynchronous.
    fn wait_for_off(&self, name: &str, grace: Duration) -> bool {
        let start = Instant::now();
        loop {
            // A VM that is no longer registered is off in every sense a stop
            // cares about. A query that failed is an unknown rather than a
            // verdict, so it keeps the wait going and the grace bounds it.
            match self.query_state(name) {
                Ok(None) => return true,
                Ok(Some(found)) if found.eq_ignore_ascii_case("Off") => return true,
                _ => {}
            }
            if start.elapsed() >= grace {
                return false;
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    }

    /// What the host says about the Default Switch's DHCP server, `Unknown`
    /// when the question could not be asked.
    fn switch_dhcp(&self) -> SwitchDhcp {
        self.run_script(&switch_dhcp_script())
            .map_or(SwitchDhcp::Unknown, |out| parse_switch_dhcp(&out))
    }

    /// Poll until the guest reports a usable address.
    fn wait_for_address(&self, name: &str, timeout: Duration) -> Result<String, String> {
        let start = Instant::now();
        let mut self_assigned = None;
        loop {
            if let Ok(out) = self.run_script(&address_script(name))
                && answered(&out)
            {
                let addresses = parse_addresses(&out);
                if let Some(address) = first_usable_ipv4(&addresses) {
                    return Ok(address);
                }
                if let Some(address) = addresses.iter().find(|a| a.starts_with("169.254.")) {
                    self_assigned = Some(address.clone());
                }
            }
            if start.elapsed() >= timeout {
                return Err(self.no_address_message(name, timeout, self_assigned.as_deref()));
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    }

    /// Why a guest has no address, as far as the host can tell.
    fn no_address_message(
        &self,
        name: &str,
        timeout: Duration,
        self_assigned: Option<&str>,
    ) -> String {
        let waited = format!(
            "{name} reported no address within {:.0}s",
            timeout.as_secs_f64()
        );
        let Some(address) = self_assigned else {
            return format!(
                "{waited}. The guest is booting but not reachable; \
                 `cargo xtask vm view windows` shows its console."
            );
        };
        let lead = format!(
            "{waited}: it has only the self-assigned {address}, so no DHCP server answered \
             it on the Default Switch"
        );
        match self.switch_dhcp() {
            SwitchDhcp::Silent { address } => {
                format!("{lead}, and {}", silent_dhcp_message(&address))
            }
            _ => format!(
                "{lead}. Something on the host listens for DHCP there, so look at the guest: \
                 `cargo xtask vm view windows` shows its console, and `ipconfig /all` in it \
                 shows what its adapter tried."
            ),
        }
    }
}

impl crate::provider::Provider for HypervProvider<'_> {
    fn kind(&self) -> ProviderKind {
        ProviderKind::HyperV
    }

    fn create_from_golden(&self, image: Image, reason: StartReason) -> Result<RunState, String> {
        let golden = self.store.vhdx(image);
        if !golden.is_file() {
            return Err(format!(
                "no {image} VHDX at {}; `cargo xtask vm build-image {image}` builds one",
                golden.display()
            ));
        }
        let name = image.vm_name();
        let overlay = self.store.overlay(image);
        std::fs::create_dir_all(self.store.run_dir(image))
            .map_err(|e| format!("cannot create the run directory: {e}"))?;

        // A leftover VM of ours holds the differencing disk open.
        let _ = self.run_script(&destroy_script(&name));
        let _ = std::fs::remove_file(&overlay);

        self.run_script(&create_script(
            &name,
            &golden.to_string_lossy(),
            &overlay.to_string_lossy(),
            self.console_size(),
            crate::provider::resources_for(image),
        ))?;

        let mut state = RunState::new(
            image,
            ProviderKind::HyperV,
            overlay,
            reason,
            util::now_unix(),
        );
        state.ssh_port = 22;
        GUEST_USER.clone_into(&mut state.ssh_user);
        Ok(state)
    }

    fn start(&self, state: &mut RunState) -> Result<(), String> {
        // Asked before the start rather than after the wait: a guest started
        // without it costs five minutes to learn what one query says now. An
        // unknown answer starts the guest, since it is no evidence of a fault.
        if let SwitchDhcp::Silent { address } = self.switch_dhcp() {
            return Err(silent_dhcp_message(&address));
        }
        self.run_script(&format!("Start-VM -Name {}", ps_quote(&state.vm_name)))?;
        state.started_unix = util::now_unix();
        println!("waiting for the guest to report an address");
        state.ssh_host = self.wait_for_address(&state.vm_name, ADDRESS_TIMEOUT)?;
        println!("  {} is at {}", state.vm_name, state.ssh_host);
        Ok(())
    }

    fn destroy(&self, state: &RunState) -> Result<Stopped, String> {
        // Asked unconditionally, not only when the VM is running. An Off,
        // Saved, or Paused guest is still registered and still holds its
        // differencing disk, and a host where these cmdlets fail at all (no
        // Hyper-V Administrators membership, say) reports every VM as not
        // running. Deleting the disk of a VM that was never unregistered
        // leaves a broken VM that neither status nor destroy can see again.
        let before = self.query_state(&state.vm_name)?;

        // The console settings go with the VM, whether or not there was one left
        // to stop. They are filed under an identifier that means nothing once
        // the VM is gone, so this is the last moment anything can recognize
        // them; the next boot's guest has a new identifier and writes its own.
        if let Some(app_data) = std::env::var_os("APPDATA").map(PathBuf::from) {
            forget_settings(&app_data, &state.vm_name, None);
        }

        if before.is_none() {
            return Ok(Stopped::WasNotRunning);
        }
        self.run_script(&destroy_script(&state.vm_name))?;

        // Confirm rather than assume: the script tolerates a missing VM, so
        // its success alone does not prove this one is gone.
        if self.query_state(&state.vm_name)?.is_some() {
            return Err(format!(
                "{} is still registered after Remove-VM",
                state.vm_name
            ));
        }
        // `before` is known to be Some here, and the state names come back
        // from PowerShell in whatever case it feels like, two lines from
        // another comparison that already allows for that.
        Ok(match before {
            Some(ref state) if state.eq_ignore_ascii_case("Off") => Stopped::WasNotRunning,
            _ => Stopped::ShutDown,
        })
    }

    fn stop(&self, state: &RunState) -> Result<Stopped, String> {
        // `query_state` rather than `is_running`, for the same reason `destroy`
        // uses it: "the cmdlets did not work" and "there is no such VM" are
        // different answers, and only one of them means there is nothing to do.
        let before = self.query_state(&state.vm_name)?;
        match before {
            None => return Ok(Stopped::WasNotRunning),
            Some(ref found) if found.eq_ignore_ascii_case("Off") => {
                return Ok(Stopped::WasNotRunning);
            }
            Some(_) => {}
        }

        // A request that the cmdlets refused is not the end of the stop: the
        // guest is still up, and what follows cuts the power.
        if let Err(e) = self.run_script(&shutdown_script(
            &state.vm_name,
            crate::provider::SHUTDOWN_GRACE,
        )) {
            println!("warning: {} was not asked to shut down: {e}", state.vm_name);
        }
        // The script spent the grace itself, so this is one question rather than
        // a second wait: a `Stop-VM` that finished means the guest is Off, and
        // one that did not is what the turn-off below is for.
        if self.wait_for_off(&state.vm_name, Duration::ZERO) {
            return Ok(Stopped::ShutDown);
        }

        println!(
            "  {} has not shut down in {:.0}s; turning it off, so its disk will \
             need a repair pass",
            state.vm_name,
            crate::provider::SHUTDOWN_GRACE.as_secs_f64()
        );
        self.run_script(&turn_off_script(&state.vm_name))?;
        // A turn-off is immediate, so the same grace is a confirmation that
        // costs nothing when it works and bounds the case where it did not.
        if self.wait_for_off(&state.vm_name, crate::provider::SHUTDOWN_GRACE) {
            // Cutting the power is this side's kill: the guest never ran its own
            // shutdown, which is the whole of what `Killed` means.
            Ok(Stopped::Killed)
        } else {
            Err(format!(
                "{} is still not Off after being asked and then told to stop",
                state.vm_name
            ))
        }
    }

    /// Whether the VM is running right now.
    ///
    /// A failed query answers `false`, which is the only thing a boolean can
    /// say, and is why nothing that deletes anything is allowed to ask this:
    /// `destroy` uses `query_state` so that "the cmdlets did not work" stays
    /// distinguishable from "there is no such VM". The callers are `vm ssh`,
    /// `vm view`, `vm status`, the one-VM-at-a-time check, and the answer
    /// `clear_stale_state` hands `session::may_clear`. The first four either report
    /// it or refuse. The fifth decides whether a recorded image build is
    /// running, and so whether clearing it away is allowed at all. A query that
    /// failed answers no there, which would allow a live build to be cleared;
    /// what keeps that from costing the install is that the clearing itself goes
    /// through `destroy`, which asks `query_state` and refuses to delete
    /// anything it cannot account for. So even there a false negative costs a
    /// message rather than a disk.
    fn is_running(&self, state: &RunState) -> bool {
        match self.query_state(&state.vm_name) {
            Ok(Some(state)) => state.eq_ignore_ascii_case("Running"),
            Ok(None) => false,
            Err(e) => {
                eprintln!(
                    "warning: cannot tell whether {} is running: {e}",
                    state.vm_name
                );
                false
            }
        }
    }

    fn defunct(&self, state: &RunState) -> Option<String> {
        match self.query_state(&state.vm_name) {
            // `Off` on a single reading is a verdict here, unlike in the build
            // watcher: `Start-VM` has already returned by the time anyone
            // waits, and a `Hyper-V` guest stays `Running` through the reboots
            // a boot performs, so `Off` means it stopped rather than booted.
            Ok(Some(found)) if found.eq_ignore_ascii_case("Off") => Some(format!(
                "Hyper-V reports {} as Off: it stopped rather than booted. \
                 `Get-WinEvent -LogName Microsoft-Windows-Hyper-V-Worker-Admin` \
                 has the hypervisor's own account of why.",
                state.vm_name
            )),
            Ok(None) => Some(format!(
                "{} is no longer registered with Hyper-V",
                state.vm_name
            )),
            // `Starting`, `Running`, and a query that failed all keep the wait
            // going: an unknown is not a verdict, and the wait's own timeout
            // still bounds it.
            _ => None,
        }
    }

    fn view(&self, state: &RunState) -> Result<String, String> {
        let viewer = crate::host::facts::resolve_tool(self.runner, "vmconnect", self.host)
            .unwrap_or_else(|| PathBuf::from("vmconnect.exe"));
        // Only where an enhanced session is on offer, because the dialog this
        // answers is the enhanced one: a guest that was not handed over has no
        // such session and is never asked.
        if state.handed_over {
            self.answer_connection_dialog(state);
        }
        self.runner
            .spawn(
                &Cmd::new(viewer.to_string_lossy())
                    .args([VMCONNECT_SERVER.to_owned(), state.vm_name.clone()]),
                None,
            )
            .map_err(|e| format!("cannot start vmconnect: {e}"))?;
        Ok(format!(
            "vmconnect is opening {name}.\n{}",
            // The guest this hypervisor holds unless the override moved another
            // one onto it, which is also the safe answer for a record too
            // corrupt to name one.
            view_note(state.target().unwrap_or(Target::Windows), state.handed_over),
            name = state.vm_name,
        ))
    }

    fn ssh_target(&self, state: &RunState) -> SshTarget {
        SshTarget::from_state(state, self.store.ssh_key())
    }

    fn runner(&self) -> &dyn Runner {
        self.runner
    }
}

#[cfg(test)]
mod tests;
