use super::*;
use crate::provider::hyperv::SWITCH;

#[test]
fn the_switch_dhcp_answer_is_read_from_the_marker_lines() {
    let listening = "172.22.48.1".to_owned();
    assert_eq!(
        parse_switch_dhcp("DHCP=listening\nDHCP_ADDRESS=172.22.48.1\n"),
        SwitchDhcp::Listening { address: listening }
    );
    assert_eq!(
        parse_switch_dhcp("DHCP=silent\r\nDHCP_ADDRESS=172.22.48.1\r\n"),
        SwitchDhcp::Silent {
            address: "172.22.48.1".to_owned()
        }
    );
    // Without an address there is no switch to have an opinion about.
    assert_eq!(
        parse_switch_dhcp("DHCP=silent\nDHCP_ADDRESS=\n"),
        SwitchDhcp::Unknown
    );
    assert_eq!(parse_switch_dhcp("DHCP=unknown\n"), SwitchDhcp::Unknown);
    assert_eq!(parse_switch_dhcp(""), SwitchDhcp::Unknown);
}

#[test]
fn the_switch_dhcp_probe_asks_the_switch_the_guest_is_on_and_changes_nothing() {
    assert!(SWITCH_DHCP_PROBE.contains(&format!("'vEthernet ({SWITCH})'")));
    assert!(SWITCH_DHCP_PROBE.contains("LocalPort -eq 67"));
    for forbidden in ["Set-", "Restart-", "Stop-", "Start-", "New-", "Remove-"] {
        assert!(
            !SWITCH_DHCP_PROBE.contains(forbidden),
            "the probe must be read-only: {forbidden}"
        );
    }
    let script = switch_dhcp_script();
    assert!(script.contains("DHCP=$dhcpState"), "{script}");
    assert!(script.contains("DHCP_ADDRESS=$dhcpAddress"), "{script}");
}
