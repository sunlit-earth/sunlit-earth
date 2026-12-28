//! The `Hyper-V` provider: `PowerShell` cmdlets and a differencing VHDX.
//!
//! Used for the Windows guest on a Windows host, which is the configuration the
//! product ships on. Everything here goes through `powershell.exe`; there is no
//! management API worth linking for eight commands.
//!
//! Unlike QEMU there is no process of ours to watch and no port to forward: the
//! hypervisor owns the VM, the guest gets an address from the Default Switch,
//! and both liveness and reachability are questions to ask the hypervisor.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::guest::ssh::SshTarget;
use crate::provider::Stopped;
use crate::provider::console;
use crate::provider::target::{HostOs, Image, ProviderKind, Target};
use crate::runner::{Cmd, Runner, powershell, ps_quote};
use crate::store::Store;
use crate::store::state::{RunState, StartReason};
use crate::util;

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

/// The modes the automatic choice picks from, smallest first.
///
/// Every one of them is in the list the guest's synthetic adapter advertises
/// (`CIM_VideoControllerResolution`, read inside a running guest on
/// 2026-08-21), and the largest is where that list ends. `Set-VMVideo` accepts
/// more than that and the guest honours it: 2560x1440 was set and the guest
/// came up in it. Going past what the adapter offers is a thing to ask for
/// rather than to be given, so it is reachable through [`RESOLUTION_ENV`] and
/// not from here.
pub const CONSOLE_MODES: [(u32, u32); 6] = [
    (1024, 768),
    (1280, 800),
    (1440, 900),
    (1600, 900),
    (1680, 1050),
    (1920, 1080),
];

/// Room to leave between the guest's framebuffer and the edges of the host's
/// screen: the window's borders across, and its title bar plus `vmconnect`'s
/// own toolbar and status bar down. A guest larger than the screen it is shown
/// on is the same problem as one too small, arrived at from the other side.
///
/// The work area this is subtracted from already excludes the host's taskbar.
const WINDOW_MARGIN: (u32, u32) = (32, 120);

/// The resolution to give a guest's console, and why.
///
/// A Hyper-V guest is seen through a basic `vmconnect` session, which shows the
/// framebuffer as it is: the window is the resolution, and there is no dragging
/// it larger. That makes the resolution the only lever, and 1024x768, which is
/// what a guest picks when nothing tells it otherwise, is a small window on any
/// screen bought in the last decade.
///
/// So the largest mode that fits the host's own screen, which is what makes it
/// right on a laptop and on a 3440x1440 desktop without either being
/// configured. An explicit request wins outright, including one larger than
/// anything here. A host whose screen size could not be read keeps today's
/// behaviour rather than guessing a size that might not fit, and the caller
/// says which of the three happened.
pub fn console_resolution(
    requested: Option<(u32, u32)>,
    host_work_area: Option<(u32, u32)>,
) -> (u32, u32) {
    if let Some(size) = requested {
        return size;
    }
    let smallest = CONSOLE_MODES[0];
    let Some((area_width, area_height)) = host_work_area else {
        return smallest;
    };
    let (margin_width, margin_height) = WINDOW_MARGIN;
    let width_budget = area_width.saturating_sub(margin_width);
    let height_budget = area_height.saturating_sub(margin_height);
    CONSOLE_MODES
        .into_iter()
        .rfind(|&(width, height)| width <= width_budget && height <= height_budget)
        .unwrap_or(smallest)
}

/// The marker the work-area query prints, and the script that prints it.
///
/// `Screen.PrimaryScreen.WorkingArea` rather than the whole virtual desktop or
/// the monitor's raw mode: it is the one that already excludes the taskbar, and
/// on a multi-monitor host the console window opens on one screen rather than
/// across all of them.
pub const WORK_AREA_MARK: &str = "WORKAREA=";

pub fn work_area_script() -> String {
    format!(
        "Add-Type -AssemblyName System.Windows.Forms\n\
         $screen = [System.Windows.Forms.Screen]::PrimaryScreen\n\
         if ($screen) {{\n  \
         $area = $screen.WorkingArea\n  \
         Write-Output ('{WORK_AREA_MARK}{{0}}x{{1}}' -f $area.Width, $area.Height)\n\
         }}\n"
    )
}

/// The work area out of that script's output, if it printed one.
pub fn parse_work_area(stdout: &str) -> Option<(u32, u32)> {
    stdout
        .lines()
        .find_map(|line| line.trim().strip_prefix(WORK_AREA_MARK))
        .and_then(console::parse_resolution)
}

/// The script that creates the VM.
///
/// A differencing child of the read-only golden VHDX, exactly as the QEMU
/// provider makes a qcow2 overlay, so every run starts pristine and nothing
/// ever writes to the image (retrospective 8.3).
///
/// Generation 2 because Windows 11 needs UEFI. Secure Boot is off: the image
/// was installed with the requirement bypassed, and turning it on here would
/// be asserting something about the disk that was never true.
pub fn create_script(
    name: &str,
    golden: &str,
    overlay: &str,
    console: (u32, u32),
    (memory_mb, cpus): (u32, u32),
) -> String {
    format!(
        "New-VHD -Path {overlay} -ParentPath {golden} -Differencing | Out-Null\n\
         New-VM -Name {name} -Generation 2 -MemoryStartupBytes {memory} \
         -VHDPath {overlay} -SwitchName {switch} | Out-Null\n\
         Set-VM -Name {name} -ProcessorCount {cpus} -AutomaticCheckpointsEnabled $false \
         -AutomaticStartAction Nothing -AutomaticStopAction TurnOff\n\
         Set-VMFirmware -VMName {name} -EnableSecureBoot Off\n\
         $drive = Get-VMHardDiskDrive -VMName {name}\n\
         Set-VMFirmware -VMName {name} -FirstBootDevice $drive\n\
         Set-VMMemory -VMName {name} -DynamicMemoryEnabled $false\n\
         {video}",
        name = ps_quote(name),
        golden = ps_quote(golden),
        overlay = ps_quote(overlay),
        switch = ps_quote(SWITCH),
        memory = u64::from(memory_mb) * 1024 * 1024,
        cpus = cpus,
        video = video_script(name, console),
    )
}

/// What to say when a console asks for credentials it was not supposed to ask
/// for.
///
/// Every text that tells somebody a guest offers no enhanced session can be
/// wrong in this one way, so the sentence lives once and all of them print it:
/// [`view_note`] below, and the closing text of `vm smoke --keep` and of a
/// `vm up` or `e2e --keep` whose hand-over failed.
///
/// Hedged deliberately. Remote Desktop Services running in a guest nobody handed
/// over has more than one cause: a golden image built before the one that
/// disables the service, which is the usual one and the reason this text exists
/// at all; a hand-over that started the service and then failed before
/// the guest confirmed it, which leaves the service running and the record
/// saying otherwise; and a guest that is still being installed, which has no
/// golden image behind it at all and whose reader is already running the command
/// that fixes the first case. Naming one of them as the cause misdiagnoses the
/// other two, so the explanation names all three and the advice, which does not
/// depend on which it is, comes first.
///
/// What the dialog wants is not discussed, on purpose. It differs by cause, and
/// telling somebody how to satisfy a dialog they have just been told to cancel
/// is an invitation to try.
pub const CREDENTIAL_DIALOG_CAVEAT: &str = "If a credential dialog appears anyway, cancel it rather than signing in: \
     connecting takes the console session over, and nothing in this guest was \
     prepared for anybody to connect to it. What the dialog means is that Remote \
     Desktop Services is running in there, and that has more than one cause. \
     Usually it is a golden image built before the one that disables the service, \
     which `cargo xtask vm build-image windows` replaces. A hand-over that \
     started the service and then failed before the guest confirmed it looks the \
     same from here, and so does a guest that is still being installed, which has \
     no golden image behind it yet.";

/// What to say about the session `vmconnect` is about to open, which depends on
/// whether this guest was handed over.
///
/// A guest handed over to a person has been given a passwordless account and a
/// running Remote Desktop service, so the enhanced session vmconnect prefers is
/// there for the taking, and it is the only session that can be resized. Any
/// other guest has neither, so vmconnect opens the basic session that is safe to
/// watch and asks for nothing. The two cases have opposite advice, and printing
/// both would leave the reader to work out which applies.
///
/// Keyed on the hand-over rather than on the reason the guest was started for,
/// because the reason is decided before the boot and the hand-over is a thing
/// the guest confirmed afterwards. The advice below is about what a dialog will
/// ask for, and a hand-over that did not happen leaves no dialog to answer;
/// [`CREDENTIAL_DIALOG_CAVEAT`] is what covers the guests where that is wrong.
///
/// The target is asked about because this hypervisor can hold either guest:
/// `SUNLIT_EARTH_VM_PROVIDER=hyperv` moves the Linux one onto it, and every
/// sentence below about accounts, passwords and Remote Desktop Services is about
/// the Windows guest's hand-over, which is not implemented for the other one.
pub fn view_note(target: Target, handed_over: bool) -> String {
    if target != Target::Windows {
        // A guest on this hypervisor that no hand-over touches, which is what
        // the override produces. It has an enhanced session's dialog to answer
        // for nobody and no blank password to promise, so it is described as the
        // console it opens rather than as a Windows guest that failed at
        // something.
        return format!(
            "This is a {target} guest on Hyper-V, which is what \
             SUNLIT_EARTH_VM_PROVIDER=hyperv produces. Nothing prepared it for \
             anybody to sign in to, so what opens is the basic console session, \
             fixed at the console resolution and carrying no clipboard: text and \
             files go in over `vm ssh` and scp. The account keeps whatever \
             password the image gave it."
        );
    }
    if handed_over {
        "It will offer an enhanced session, which is the one that can be \
         resized: the guest's desktop follows the window. The dialog wants the \
         guest's account, `tester`, and no password at all, so leave that field \
         empty and connect. A basic session needs nothing typed but is fixed at \
         the console resolution.\n\
         Enhanced is RDP, and RDP takes the console session over. That is \
         harmless here, because nothing of ours is running in this guest."
            .to_owned()
    } else {
        // The second paragraph is not hypothetical: the image ships with Remote
        // Desktop Services disabled, but staleness only warns at boot, so a
        // guest built before that change still offers the enhanced session this
        // text says it does not.
        format!(
            "This guest was not handed over, so it offers no enhanced session and \
             asks for nothing: what opens is a basic session showing the console \
             desktop as it is. That is deliberate for a guest with a run in it. An \
             enhanced session is RDP, and connecting would take the console session \
             out from under the job, which is where its windows are.\n\
             {CREDENTIAL_DIALOG_CAVEAT}\n\
             Watching is harmless; clicking during a run perturbs it."
        )
    }
}

/// The line that fixes the guest's console resolution.
///
/// Here rather than anywhere later because the cmdlet refuses to run against a
/// VM that is on: "the virtual machine must be turned off to set the resolution
/// type or the horizontal or vertical resolution". Between `New-VM` and
/// `Start-VM` is the only window either create script has, and it is enough:
/// the mode is in place before the firmware draws anything, so the console is
/// the right size from the first frame rather than after a logon.
///
/// `Single` and not `Maximum`: `Maximum` advertises a list up to the size given
/// and leaves the guest to pick, which it does exactly as it does today, at
/// 1024x768. `Single` advertises one mode, so the guest has nothing else to
/// choose. What that costs is changing the resolution from inside the guest,
/// which is a trade worth making: the resolution now comes from the host, where
/// the screen it has to fit on is.
pub fn video_script(name: &str, (width, height): (u32, u32)) -> String {
    format!(
        "Set-VMVideo -VMName {name} -ResolutionType Single \
         -HorizontalResolution {width} -VerticalResolution {height}\n",
        name = ps_quote(name),
    )
}

/// The line a query script prints to prove it ran.
///
/// Marker rather than exit code, and not for elegance. `Get-VM -Name X` on a
/// host with no such VM writes an error record, and `-ErrorAction
/// SilentlyContinue` hides the record without undoing what it did to the exit
/// code: `powershell.exe` still exits 1. Every caller then reads "Hyper-V
/// refused" where the truth is "there is no such VM", which is the one
/// distinction a teardown may not get wrong, and it is what ended the first
/// live Windows image build one step from success.
///
/// So no query asks for a VM by name any more. Listing every VM and filtering
/// in the script is a question that has an answer either way, and this marker
/// says the listing itself worked: a host where the cmdlets fail, for a stopped
/// service or a missing group membership, throws before printing it. The crate
/// already learned this lesson once, from winget (deviation 19): what a script
/// knows, a script has to say, because `powershell -EncodedCommand` will not
/// carry it in the exit code.
pub const QUERY_OK: &str = "QUERY=ok";

/// A query script: find our VM without its absence reading as a failure, report
/// on it, and prove the query ran.
pub fn query_script(name: &str, body: &str) -> String {
    format!(
        "$vm = @(Get-VM) | Where-Object {{ $_.Name -eq {name} }} | Select-Object -First 1\n\
         {body}\
         Write-Output '{QUERY_OK}'\n",
        name = ps_quote(name)
    )
}

/// Whether a query script's own answer arrived.
pub fn answered(stdout: &str) -> bool {
    stdout.lines().any(|line| line.trim() == QUERY_OK)
}

/// The script that reports a VM's state, or nothing if it does not exist.
pub fn state_script(name: &str) -> String {
    query_script(name, "if ($vm) { Write-Output \"STATE=$($vm.State)\" }\n")
}

/// The script that reports the VM's own identifier.
///
/// Which is what `vmconnect` files its per-VM settings under, and every `vm up`
/// creates a VM with a new one.
pub fn id_script(name: &str) -> String {
    query_script(name, "if ($vm) { Write-Output \"ID=$($vm.Id)\" }\n")
}

/// Read the `ID=` line out of that script's output.
pub fn parse_id(stdout: &str) -> Option<String> {
    stdout
        .lines()
        .find_map(|line| line.trim().strip_prefix("ID="))
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

/// The host `vmconnect` is pointed at, in both places that name one.
///
/// It is the argument `vmconnect` is started with and the `VmServerName` in the
/// settings it reads, from here so that the two agree. They did not to begin
/// with: the file said `%COMPUTERNAME%`, which is what the dialog's own checkbox
/// writes, while the process was started against `localhost`. The dialog was
/// suppressed anyway, so `vmconnect` keys the settings on the file name, but a
/// version that ever compared or used the name in the file would have connected
/// somewhere the caller never asked for. Both spellings reach this same machine,
/// and this one is the connection actually being made.
pub const VMCONNECT_SERVER: &str = "localhost";

/// The directory `vmconnect` keeps its per-VM settings in.
///
/// In the roaming profile beside `vmconnect.config`. Found by watching what the
/// connection dialog's "save my settings for future connections to this virtual
/// machine" checkbox wrote.
pub fn vmconnect_settings_dir(app_data: &Path) -> PathBuf {
    app_data
        .join("Microsoft")
        .join("Windows")
        .join("Hyper-V")
        .join("Client")
        .join("1.0")
}

/// The prefix and suffix of one of those settings files.
const SETTINGS_PREFIX: &str = "vmconnect.rdp.";
const SETTINGS_SUFFIX: &str = ".config";

/// Where `vmconnect` keeps its settings for one VM.
///
/// A .NET settings document per VM identifier. The name is upper case as the
/// checkbox writes it, and the identifier in it is the VM's own, so a guest
/// recreated under the same name gets a new one and is asked again.
pub fn vmconnect_settings_path(app_data: &Path, vm_id: &str) -> PathBuf {
    vmconnect_settings_dir(app_data).join(format!(
        "{SETTINGS_PREFIX}{}{SETTINGS_SUFFIX}",
        vm_id.to_uppercase()
    ))
}

/// Whether a file name in that directory is a per-VM settings document at all.
///
/// The name filter comes first because it decides what is worth opening:
/// everything else in there belongs to the user rather than to us.
pub fn looks_like_settings(file_name: &str) -> bool {
    file_name.starts_with(SETTINGS_PREFIX) && file_name.ends_with(SETTINGS_SUFFIX)
}

/// Whether one such file is a settings document of ours, naming this VM.
///
/// Both halves are needed and neither is enough. The name says it is a per-VM
/// settings document rather than `vmconnect.config` or anything else somebody
/// keeps in their roaming profile; the VM name inside says the document is one
/// of ours, since the identifier in the file name is a number nothing on the
/// host can be matched against once the VM is gone.
pub fn is_our_settings(file_name: &str, text: &str, vm_name: &str) -> bool {
    looks_like_settings(file_name) && text.contains(&format!("<value>{vm_name}</value>"))
}

/// Delete the settings files that name this VM, except one to keep.
///
/// One file per boot, two kilobytes each, in a directory that is the user's
/// rather than ours: small, but litter of a kind nothing else would ever clean
/// up, since the VM it was named after no longer exists. Called from two places
/// for the two ways one becomes stale: before a console opens, where the file
/// about to be used is the one to keep, and when the VM is destroyed, where
/// there is nothing left to keep it for.
///
/// Best effort throughout. A file that cannot be read is not one to delete, and
/// a directory that cannot be listed holds nothing this is willing to guess at.
pub fn forget_settings(app_data: &Path, vm_name: &str, keep: Option<&Path>) {
    let dir = vmconnect_settings_dir(app_data);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    // Kept by name rather than by comparing paths: everything here is in the
    // one directory, and the file system these names came off is
    // case-insensitive while `PathBuf` is not. A write to a name that differs
    // only in case lands in the existing file, which would then not match the
    // path that wrote it and would be swept as an earlier guest's.
    let keep = keep
        .and_then(Path::file_name)
        .and_then(|name| name.to_str());
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !looks_like_settings(name) || keep.is_some_and(|keep| keep.eq_ignore_ascii_case(name)) {
            continue;
        }
        // The file says which VM it belongs to, and that is the only thing that
        // makes it ours to delete.
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if is_our_settings(name, &text, vm_name) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Those settings, with the dialog already answered.
///
/// `SavedConfigExists` and `SaveButtonChecked` are the two that matter: with
/// them the dialog does not open, and `vmconnect` goes straight to the session.
/// Everything else is what the checkbox itself saves, kept as it writes it,
/// except the desktop size, which is the same size the basic session's console
/// gets. It is only the starting size in an enhanced session, since dragging the
/// window changes it, and starting at the size that fits this screen is better
/// than starting at whatever was last on the dialog's slider.
///
/// A whole file rather than an edit: it is written before every connection, for
/// an identifier that did not exist until this guest booted, so there is never
/// an existing one of ours to preserve.
pub fn vmconnect_settings(vm_name: &str, (width, height): (u32, u32)) -> String {
    let setting = |name: &str, kind: &str, value: &str| {
        format!(
            "        <setting name=\"{name}\" type=\"{kind}\">\n            \
             <value>{value}</value>\n        </setting>\n"
        )
    };
    let bool_setting = |name: &str, value: bool| {
        setting(name, "System.Boolean", if value { "True" } else { "False" })
    };
    let string_setting = |name: &str, value: &str| setting(name, "System.String", value);
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <configuration>\n    \
         <Microsoft.Virtualization.Client.RdpOptions>\n\
         {saved}{save_button}{size}{name}{host}\
         {clipboard}{printer}{enable_printer}{smartcards}{webauthn}\
         {audio_capture}{audio_playback}{full_screen}{all_monitors}\
         {drives}{usb}{pnp}    \
         </Microsoft.Virtualization.Client.RdpOptions>\n\
         </configuration>",
        saved = bool_setting("SavedConfigExists", true),
        save_button = bool_setting("SaveButtonChecked", true),
        size = setting(
            "DesktopSize",
            "System.Drawing.Size",
            &format!("{width}, {height}")
        ),
        name = string_setting("VmName", vm_name),
        host = string_setting("VmServerName", VMCONNECT_SERVER),
        clipboard = bool_setting("ClipboardRedirection", true),
        printer = bool_setting("PrinterRedirection", true),
        enable_printer = bool_setting("EnablePrinterRedirection", true),
        smartcards = bool_setting("SmartCardsRedirection", true),
        webauthn = bool_setting("WebAuthnRedirection", true),
        audio_capture = bool_setting("AudioCaptureRedirectionMode", false),
        audio_playback = setting(
            "AudioPlaybackRedirectionMode",
            "Microsoft.Virtualization.Client.RdpOptions+AudioPlaybackRedirectionType",
            "AUDIO_MODE_REDIRECT"
        ),
        full_screen = bool_setting("FullScreen", false),
        all_monitors = bool_setting("UseAllMonitors", false),
        // Empty, as the dialog leaves them: nothing of the host's is shared
        // with a guest that exists to be thrown away.
        drives = string_setting("RedirectedDrives", ""),
        usb = string_setting("RedirectedUsbDevices", ""),
        pnp = string_setting("RedirectedPnpDevices", ""),
    )
}

/// The script that reports the guest's addresses.
///
/// `Get-VMNetworkAdapter` reads them out of the integration services, which
/// every Windows guest has built in, so nothing has to be installed in the
/// guest to make this work. Handed the VM object rather than its name, so a
/// guest that has gone away is an empty answer rather than an error.
pub fn address_script(name: &str) -> String {
    query_script(
        name,
        "if ($vm) {\n  \
         $vm | Get-VMNetworkAdapter | ForEach-Object { $_.IPAddresses } | \
         ForEach-Object { Write-Output \"IP=$_\" }\n\
         }\n",
    )
}

/// The script that tears the VM down.
///
/// `-TurnOff` rather than a graceful shutdown: the guest holds nothing worth
/// flushing, its disk is a differencing child about to be deleted, and waiting
/// for Windows to shut down politely costs a minute per run.
///
/// The two cmdlets that change anything name the VM explicitly, even though the
/// object is already in hand, because a mutating cmdlet reading its subject from
/// a pipeline is one refactor away from acting on everything the pipeline holds.
pub fn destroy_script(name: &str) -> String {
    query_script(
        name,
        &format!(
            "if ($vm) {{\n  \
             if ($vm.State -ne 'Off') {{ Stop-VM -Name {name} -TurnOff -Force }}\n  \
             Remove-VM -Name {name} -Force\n\
             }}\n",
            name = ps_quote(name)
        ),
    )
}

/// The script that asks the guest to shut itself down and keeps the VM.
///
/// `Stop-VM` without `-TurnOff` is a shutdown request the integration services
/// carry into the guest, so the guest closes its own filesystem: that is the
/// whole point of a stop, since what the VM keeps is a cargo build directory
/// inside it. The VM stays registered and keeps its differencing disk.
///
/// The grace is inside the script because that is the only place it can be.
/// `Stop-VM` without `-AsJob` blocks until the guest is off or Hyper-V gives up
/// on it, on a schedule that is the cmdlet's rather than this plan's, and a
/// caller that polls afterwards has already waited however long that took. So
/// the request becomes a job and `Wait-Job -Timeout` is the bound: decision 2's
/// sixty seconds are spent here, once, and what follows the script is a question
/// rather than a second wait.
///
/// Unverified on a Windows host: this half of plan decision 2 is written to the
/// same shape as the scripts around it and has never run.
pub fn shutdown_script(name: &str, grace: Duration) -> String {
    query_script(
        name,
        &format!(
            "if ($vm -and $vm.State -ne 'Off') {{ \
             Stop-VM -Name {name} -Force -AsJob | Wait-Job -Timeout {secs} | Out-Null }}\n",
            name = ps_quote(name),
            secs = grace.as_secs()
        ),
    )
}

/// The script that cuts the power and still keeps the VM.
///
/// What a stop falls back to when the guest did not comply, which is `destroy`'s
/// first half without the `Remove-VM`: the disk survives, and the cost is the
/// repair pass the next boot performs on it.
pub fn turn_off_script(name: &str) -> String {
    query_script(
        name,
        &format!(
            "if ($vm -and $vm.State -ne 'Off') {{ Stop-VM -Name {name} -TurnOff -Force }}\n",
            name = ps_quote(name)
        ),
    )
}

/// Read `STATE=` out of the state script's output.
pub fn parse_state(stdout: &str) -> Option<String> {
    stdout
        .lines()
        .find_map(|line| line.trim().strip_prefix("STATE="))
        .map(|state| state.trim().to_owned())
}

/// Read the `IP=` lines out of the address script's output.
pub fn parse_addresses(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .filter_map(|line| line.trim().strip_prefix("IP="))
        .map(|ip| ip.trim().to_owned())
        .filter(|ip| !ip.is_empty())
        .collect()
}

/// The first IPv4 address, which is the one to connect to.
///
/// A guest reports link-local IPv6 addresses long before it has a usable IPv4
/// one, and 169.254 addresses while DHCP is still going, so neither counts as
/// an answer.
pub fn first_usable_ipv4(addresses: &[String]) -> Option<String> {
    addresses
        .iter()
        .find(|address| {
            !address.contains(':')
                && !address.starts_with("169.254.")
                && address.split('.').count() == 4
        })
        .cloned()
}

/// Sets `$dhcpAddress` to the host's IPv4 address on the Default Switch and
/// `$dhcpState` to `listening`, `silent` or `unknown`, for whether anything on
/// the host listens for DHCP there.
///
/// The switch's DHCP server is part of Internet Connection Sharing and listens
/// on UDP port 67 at that address. Without it a guest assigns itself a 169.254
/// address and never gets a usable one. Both cmdlets answer without elevation.
/// A fragment rather than a script, because `vm doctor`'s host probe carries it
/// too.
pub const SWITCH_DHCP_PROBE: &str = r"
$dhcpState = 'unknown'
$dhcpAddress = ''
try {
  $dhcpAddress = [string](Get-NetIPAddress -InterfaceAlias 'vEthernet (Default Switch)' -AddressFamily IPv4 -ErrorAction Stop | Select-Object -First 1).IPAddress
  $dhcpListeners = @(Get-NetUDPEndpoint -ErrorAction Stop | Where-Object { $_.LocalPort -eq 67 -and ($_.LocalAddress -eq $dhcpAddress -or $_.LocalAddress -eq '0.0.0.0') })
  if ($dhcpAddress) { $dhcpState = if ($dhcpListeners.Count -gt 0) { 'listening' } else { 'silent' } }
} catch { }
";

/// What a guest on the Default Switch can expect from its DHCP server, as the
/// host sees it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum SwitchDhcp {
    /// Something on the host listens for DHCP at its address on the switch.
    Listening { address: String },
    /// The host has an address on the switch and nothing listens for DHCP there.
    Silent { address: String },
    /// The question could not be answered: no switch, no address on it, or a
    /// query that failed.
    #[default]
    Unknown,
}

impl SwitchDhcp {
    /// Read the two values [`SWITCH_DHCP_PROBE`] sets.
    pub fn parse(state: &str, address: &str) -> Self {
        let address = address.trim().to_owned();
        if address.is_empty() {
            return Self::Unknown;
        }
        match state.trim() {
            "listening" => Self::Listening { address },
            "silent" => Self::Silent { address },
            _ => Self::Unknown,
        }
    }
}

/// The script that asks the host about the Default Switch's DHCP server.
pub fn switch_dhcp_script() -> String {
    format!(
        "{SWITCH_DHCP_PROBE}\
         Write-Output \"DHCP=$dhcpState\"\n\
         Write-Output \"DHCP_ADDRESS=$dhcpAddress\"\n"
    )
}

/// Read that script's output.
pub fn parse_switch_dhcp(stdout: &str) -> SwitchDhcp {
    let value = |key: &str| {
        stdout
            .lines()
            .find_map(|line| line.trim().strip_prefix(key))
            .unwrap_or_default()
    };
    SwitchDhcp::parse(value("DHCP="), value("DHCP_ADDRESS="))
}

/// What to say about a Default Switch whose DHCP server is not running, and
/// how to bring it back.
///
/// The cause seen on the development host was the server failing to start as
/// the host resumed from sleep (Host Network Service event 1030,
/// `IpICSHlpStartDhcpServer : 0x80072741`, one second after the resume), after
/// which it never tried again. Restarting the Host Network Service starts it.
pub fn silent_dhcp_message(address: &str) -> String {
    format!(
        "the Default Switch's DHCP server is not running: the host is {address} on the \
         switch and nothing listens on {address}:67, so a guest would only ever have a \
         self-assigned 169.254 address and could not be reached. It has been seen to fail \
         to start when the host resumed from sleep, and it does not try again on its own. \
         With no guest running, in an elevated PowerShell: \
         `wsl --shutdown; Restart-Service hns -Force` (this also drops WSL's networking \
         until WSL starts again), or restart the host. `cargo xtask vm doctor` checks it."
    )
}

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
    /// see [`QUERY_OK`].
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
    /// `clear_stale_state` hands `vm::may_clear`. The first four either report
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
