//! The `PowerShell` the provider and the image builds run, and how its answers are
//! read.

use std::time::Duration;

use crate::runner::ps_quote;

use super::SWITCH;
use super::screen::video_script;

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

#[cfg(test)]
mod tests;
