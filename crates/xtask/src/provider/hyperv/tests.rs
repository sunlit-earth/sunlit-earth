use super::*;
use crate::provider::Provider as _;
use crate::provider::hyperv::scripts::QUERY_OK;
use crate::provider::target::ProviderKind;
use crate::runner::CommandOutput;
use crate::runner::fake::FakeRunner;
use crate::store::state::{RunState, StartReason};

/// What the state query answers decides whether a wait keeps going, and
/// only a verdict may end one: `Off` and "not registered" are verdicts,
/// while `Starting` is a guest on its way and a failed query is an
/// unknown, not a death.
#[test]
fn only_a_guest_that_is_off_or_gone_is_defunct() {
    let store = Store::new(r"C:\vm");
    let state = || {
        RunState::new(
            Image::Windows,
            ProviderKind::HyperV,
            PathBuf::from(r"C:\vm\run\windows\overlay.vhdx"),
            StartReason::Run,
            0,
        )
    };
    let verdict = |answer: &str| {
        let runner = FakeRunner::new().on(
            "STATE=$($vm.State)",
            CommandOutput::ok(format!("{answer}\n{QUERY_OK}\n")),
        );
        HypervProvider::new(&runner, &store, HostOs::Windows).defunct(&state())
    };

    let off = verdict("STATE=Off").expect("Off is a verdict");
    assert!(off.contains("stopped rather than booted"), "{off}");
    let gone = verdict("").expect("an unregistered VM is a verdict");
    assert!(gone.contains("no longer registered"), "{gone}");
    assert_eq!(verdict("STATE=Starting"), None);
    assert_eq!(verdict("STATE=Running"), None);

    // A query that failed is an unknown: the wait keeps going, bounded by
    // its own timeout, rather than being ended on a guess.
    let runner = FakeRunner::new();
    assert_eq!(
        HypervProvider::new(&runner, &store, HostOs::Windows).defunct(&state()),
        None
    );
}

fn dhcp_answer(state: &str, address: &str) -> CommandOutput {
    CommandOutput::ok(format!("DHCP={state}\nDHCP_ADDRESS={address}\n"))
}

fn run_state() -> RunState {
    RunState::new(
        Image::Windows,
        ProviderKind::HyperV,
        PathBuf::from(r"C:\vm\run\windows\overlay.vhdx"),
        StartReason::Run,
        0,
    )
}

/// A start on a host whose switch serves no DHCP would wait five minutes
/// for an address that cannot come, so it is refused before the guest is
/// started.
#[test]
fn a_start_is_refused_while_the_switch_serves_no_dhcp() {
    let store = Store::new(r"C:\vm");
    let runner = FakeRunner::new()
        .on("DHCP=$dhcpState", dhcp_answer("silent", "172.22.48.1"))
        .on("Start-VM", CommandOutput::ok(""));
    let error = HypervProvider::new(&runner, &store, HostOs::Windows)
        .start(&mut run_state())
        .expect_err("refused");
    assert!(error.contains("172.22.48.1:67"), "{error}");
    assert!(error.contains("Restart-Service hns"), "{error}");
    assert!(
        !runner.calls().iter().any(|call| call.contains("Start-VM")),
        "the guest was started anyway"
    );
}

/// Only a definite answer refuses a start: a query that failed, or a host
/// with no address on the switch, is no evidence of a fault.
#[test]
fn a_start_goes_ahead_when_dhcp_listens_or_the_question_has_no_answer() {
    let store = Store::new(r"C:\vm");
    let address = CommandOutput::ok(format!("IP=172.22.48.7\n{QUERY_OK}\n"));
    for dhcp in [
        Some(dhcp_answer("listening", "172.22.48.1")),
        Some(dhcp_answer("unknown", "")),
        None,
    ] {
        let mut runner = FakeRunner::new()
            .on("Start-VM", CommandOutput::ok(""))
            .on("Get-VMNetworkAdapter", address.clone());
        if let Some(dhcp) = dhcp {
            runner = runner.on("DHCP=$dhcpState", dhcp);
        }
        let mut state = run_state();
        HypervProvider::new(&runner, &store, HostOs::Windows)
            .start(&mut state)
            .expect("started");
        assert_eq!(state.ssh_host, "172.22.48.7");
    }
}

#[test]
fn a_guest_left_with_a_self_assigned_address_is_told_apart_from_a_slow_one() {
    let store = Store::new(r"C:\vm");
    let self_assigned = CommandOutput::ok(format!(
        "IP=169.254.131.218\nIP=fe80::f108:adae:32da:9df0\n{QUERY_OK}\n"
    ));
    let wait = |runner: &FakeRunner| {
        HypervProvider::new(runner, &store, HostOs::Windows)
            .wait_for_address("sunlit-e2e-windows", Duration::ZERO)
            .expect_err("no usable address")
    };

    let runner = FakeRunner::new()
        .on("Get-VMNetworkAdapter", self_assigned.clone())
        .on("DHCP=$dhcpState", dhcp_answer("silent", "172.22.48.1"));
    let error = wait(&runner);
    assert!(error.contains("169.254.131.218"), "{error}");
    assert!(error.contains("Restart-Service hns"), "{error}");

    let runner = FakeRunner::new()
        .on("Get-VMNetworkAdapter", self_assigned)
        .on("DHCP=$dhcpState", dhcp_answer("listening", "172.22.48.1"));
    let error = wait(&runner);
    assert!(error.contains("169.254.131.218"), "{error}");
    assert!(error.contains("ipconfig /all"), "{error}");
    assert!(!error.contains("Restart-Service"), "{error}");

    let runner = FakeRunner::new().on(
        "Get-VMNetworkAdapter",
        CommandOutput::ok(format!("{QUERY_OK}\n")),
    );
    let error = wait(&runner);
    assert!(error.contains("not reachable"), "{error}");
    assert!(!error.contains("DHCP"), "{error}");
}
