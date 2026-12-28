//! Whether the virtual switch hands out addresses, which a guest cannot be
//! reached without.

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

#[cfg(test)]
mod tests;
