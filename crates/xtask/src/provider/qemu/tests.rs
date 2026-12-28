use super::*;
use crate::provider::Provider as _;
use crate::provider::desktop::{Desktop, SessionType};
use crate::runner::fake::FakeRunner;
use crate::test_support::Scratch;

fn launch(image: Image) -> Launch {
    let (memory_mb, cpus) = crate::provider::resources_for(image);
    Launch {
        name: image.vm_name(),
        overlay: PathBuf::from("/srv/vm/run/linux/overlay.qcow2"),
        image,
        memory_mb,
        cpus,
        accelerator: "kvm".to_owned(),
        ssh_port: SSH_PORT,
        qmp_port: QMP_PORT,
        vnc_displays: vec![VNC_DISPLAY],
        firmware: None,
        console: DEFAULT_CONSOLE,
        login: None,
    }
}

fn joined(image: Image) -> String {
    launch(image).args().join(" ")
}

/// A guest with two heads, which is what `--screens 2` records.
fn two_screen_state() -> RunState {
    let mut state = RunState::new(
        Image::Linux,
        ProviderKind::Qemu,
        PathBuf::from("/srv/vm/run/linux/overlay.qcow2"),
        StartReason::Run,
        0,
    );
    state.vnc_heads = vec!["127.0.0.1:5919".to_owned(), "127.0.0.1:5920".to_owned()];
    state.screens = Some(2);
    state
}

/// Every screen gets its own window. A guest's second screen is as much its
/// console as the first, and opening one of them would be a choice nothing
/// here is entitled to make.
#[test]
fn a_two_screen_guest_opens_a_viewer_on_each_of_them() {
    let store = Store::new("/srv/vm");
    let runner = FakeRunner::new().with_tool("vncviewer", "/usr/bin/vncviewer");
    let provider = QemuProvider::new(&runner, &store, HostOs::Linux);

    let said = provider.view(&two_screen_state()).expect("both viewers");
    assert!(said.contains("127.0.0.1:5919 and 127.0.0.1:5920"), "{said}");
    let spawned = runner.spawned.borrow().clone();
    assert_eq!(spawned.len(), 2, "{spawned:?}");
    assert!(spawned[0].contains("127.0.0.1:5919"), "{spawned:?}");
    assert!(spawned[1].contains("127.0.0.1:5920"), "{spawned:?}");
}

/// A viewer that fails on the second screen has already put a window on the
/// first, and a message naming only the failure reads as though nothing
/// started at all.
#[test]
fn a_viewer_that_fails_on_a_later_screen_says_what_is_already_open() {
    let store = Store::new("/srv/vm");
    let runner = FakeRunner::new()
        .with_tool("vncviewer", "/usr/bin/vncviewer")
        .failing_to_spawn("5920");
    let provider = QemuProvider::new(&runner, &store, HostOs::Linux);

    let refusal = provider
        .view(&two_screen_state())
        .expect_err("the second viewer was refused");
    assert!(refusal.contains("127.0.0.1:5920"), "{refusal}");
    assert!(refusal.contains("already open"), "{refusal}");
    assert_eq!(runner.spawned.borrow().len(), 1, "the first one did start");
}

/// With no viewer on the host the addresses are all the answer there is, so
/// both of them have to be in it, in the plural.
#[test]
fn two_consoles_with_no_viewer_are_both_named() {
    let store = Store::new("/srv/vm");
    let runner = FakeRunner::new();
    let provider = QemuProvider::new(&runner, &store, HostOs::Linux);

    let said = provider
        .view(&two_screen_state())
        .expect("advice, not a viewer");
    assert!(said.contains("127.0.0.1:5919 and 127.0.0.1:5920"), "{said}");
    assert!(said.contains("consoles are"), "{said}");
    assert!(said.contains("point any VNC client at them"), "{said}");
    assert!(runner.spawned.borrow().is_empty(), "nothing to start");
}

#[test]
fn a_qemu_guest_is_running_only_while_its_own_process_is() {
    let store = Store::new("/srv/vm");
    let runner = FakeRunner::new().with_process(
        4242,
        "qemu-system-x86_64",
        Some("qemu-system-x86_64 -name sunlit-e2e-linux -m 4096"),
    );
    let provider = QemuProvider::new(&runner, &store, HostOs::Linux);
    let mut state = RunState::new(
        Image::Linux,
        ProviderKind::Qemu,
        PathBuf::from("/srv/vm/run/linux/overlay.qcow2"),
        StartReason::Run,
        0,
    );
    // No pid recorded: a state file written before the process started.
    assert!(!provider.is_running(&state));
    // A pid that is not ours any more.
    state.pid = Some(1);
    assert!(!provider.is_running(&state));
    state.pid = Some(4242);
    assert!(provider.is_running(&state));
}

#[test]
fn a_reused_pid_is_not_mistaken_for_our_vm() {
    // Process ids are reused. Everything downstream of this check kills a
    // process tree, so being wrong here means killing a stranger's.
    assert_eq!(classify(None, "sunlit-e2e-linux"), Ownership::Gone);

    let editor = crate::runner::ProcessIdentity {
        image: "vim".to_owned(),
        command_line: Some("vim notes.txt".to_owned()),
    };
    assert_eq!(
        classify(Some(&editor), "sunlit-e2e-linux"),
        Ownership::Foreign("vim".to_owned())
    );

    // Another QEMU, but not this VM's: the name is on the command line so
    // that this case is distinguishable.
    let other_vm = crate::runner::ProcessIdentity {
        image: "qemu-system-x86".to_owned(),
        command_line: Some("qemu-system-x86_64 -name someone-elses-vm".to_owned()),
    };
    assert!(matches!(
        classify(Some(&other_vm), "sunlit-e2e-linux"),
        Ownership::Foreign(_)
    ));

    let ours = crate::runner::ProcessIdentity {
        image: "qemu-system-x86".to_owned(),
        command_line: Some("qemu-system-x86_64 -name sunlit-e2e-linux".to_owned()),
    };
    assert_eq!(classify(Some(&ours), "sunlit-e2e-linux"), Ownership::Ours);
}

#[test]
fn without_a_command_line_the_image_name_is_the_whole_answer() {
    // Windows gives no command line cheaply, so a matching image name is
    // as far as the check goes there.
    let windows = crate::runner::ProcessIdentity {
        image: "qemu-system-x86_64.exe".to_owned(),
        command_line: None,
    };
    assert_eq!(
        classify(Some(&windows), "sunlit-e2e-windows"),
        Ownership::Ours
    );
}

#[test]
fn destroying_a_reused_pid_refuses_rather_than_killing_it() {
    let store = Store::new("/srv/vm");
    let runner = FakeRunner::new().with_process(4242, "postgres", Some("postgres -D /data"));
    let provider = QemuProvider::new(&runner, &store, HostOs::Linux);
    let mut state = RunState::new(
        Image::Linux,
        ProviderKind::Qemu,
        PathBuf::from("/srv/vm/run/linux/overlay.qcow2"),
        StartReason::Run,
        0,
    );
    state.pid = Some(4242);
    let err = provider.destroy(&state).unwrap_err();
    assert!(err.contains("was reused"), "{err}");
    assert!(runner.terminated.borrow().is_empty(), "it killed something");
}

#[test]
fn destroying_a_running_guest_stops_it_and_reports_that_it_did() {
    // The path that licenses the caller to delete the overlay. Without a
    // test it was covered only by a fake-runner field nothing read.
    let store = Store::new("/srv/vm");
    let runner = FakeRunner::new().with_process(
        4242,
        "qemu-system-x86_64",
        Some("qemu-system-x86_64 -name sunlit-e2e-linux"),
    );
    let provider = QemuProvider::new(&runner, &store, HostOs::Linux);
    let mut state = RunState::new(
        Image::Linux,
        ProviderKind::Qemu,
        PathBuf::from("/srv/vm/run/linux/overlay.qcow2"),
        StartReason::Run,
        0,
    );
    state.pid = Some(4242);
    // No QMP port, so the teardown goes straight to terminating rather
    // than opening a socket to whatever happens to be on 4444 here.
    state.qmp_port = None;

    assert!(provider.is_running(&state));
    // `Killed` rather than `Stopped`, because nothing asked the guest
    // anything: a teardown counts the two alike, since the overlay whose
    // repair pass they differ over is deleted moments later.
    assert_eq!(provider.destroy(&state), Ok(Stopped::Killed));
    assert_eq!(*runner.terminated.borrow(), vec![4242]);
    // Gone afterwards, which is what `wait_for_exit` had to observe for
    // the destroy to report success at all.
    assert!(!provider.is_running(&state));
}

/// A stop that could not ask still insists, because everything a builder
/// keeps is a cache and a stop that hangs is worse than a cold build. What
/// separates it from a destroy is only the grace and the request; the
/// process going away is the same observation.
#[test]
fn a_stop_that_cannot_ask_the_guest_still_ends_it() {
    let store = Store::new("/srv/vm");
    let runner = FakeRunner::new().with_process(
        4242,
        "qemu-system-x86_64",
        Some("qemu-system-x86_64 -name sunlit-e2e-windows-builder"),
    );
    let provider = QemuProvider::new(&runner, &store, HostOs::Linux);
    let mut state = RunState::new(
        Image::WindowsBuilder,
        ProviderKind::Qemu,
        PathBuf::from("/srv/vm/run/windows-builder/overlay.qcow2"),
        StartReason::Suite,
        0,
    );
    state.pid = Some(4242);
    // No QMP port, so nothing here opens a socket to whatever is on 4444.
    state.qmp_port = None;

    // And it says which it was: a stop keeps the overlay, so the caller has
    // to know it is keeping one that was never closed.
    assert_eq!(provider.stop(&state), Ok(Stopped::Killed));
    assert_eq!(*runner.terminated.borrow(), vec![4242]);
    assert!(!provider.is_running(&state));
    // And a guest that is already gone is nothing to stop, which is what
    // tells `vm stop` to say so rather than to report a stop it did not do.
    assert_eq!(provider.stop(&state), Ok(Stopped::WasNotRunning));
}

/// A resumed guest cannot trust the ports in its own record: while it was
/// stopped, 2222 may have gone to a desktop guest, and QEMU exits over a
/// port it cannot bind before it has built the machine.
#[test]
fn a_resumed_guest_picks_its_ports_again() {
    let store = Store::new("/srv/vm");
    let runner = FakeRunner::new();
    let provider = QemuProvider::new(&runner, &store, HostOs::Linux);
    let mut state = RunState::new(
        Image::WindowsBuilder,
        ProviderKind::Qemu,
        PathBuf::from("/srv/vm/run/windows-builder/overlay.qcow2"),
        StartReason::Suite,
        0,
    );
    state.ssh_port = 0;
    state.qmp_port = None;
    state.vnc = None;

    provider.readdress(&mut state).expect("free ports");
    assert!(state.ssh_port >= SSH_PORT, "{}", state.ssh_port);
    assert_eq!(state.ssh_host, "127.0.0.1");
    assert_eq!(state.ssh_user, GUEST_USER);
    assert!(state.qmp_port.is_some_and(|port| port >= QMP_PORT));
    assert!(
        state
            .vnc
            .as_deref()
            .is_some_and(|vnc| vnc.starts_with("127.0.0.1:")),
        "{:?}",
        state.vnc
    );
}

/// The two ways to reach a kill are not the same fault, and the line has to
/// say which: one is a guest that will not comply, the other is a QMP socket
/// on this host that is not answering. Both warn about the repair pass,
/// because that is what the next boot of a kept overlay will do.
#[test]
fn the_line_before_a_kill_names_which_of_the_two_it_is() {
    let asked = insist_line("sunlit-e2e-windows-builder", true, Duration::from_secs(60));
    assert!(asked.contains("has not shut down in 60s"), "{asked}");
    assert!(asked.contains("repair pass"), "{asked}");

    let unasked = insist_line("sunlit-e2e-windows-builder", false, Duration::from_secs(60));
    assert!(unasked.contains("could not be asked"), "{unasked}");
    assert!(!unasked.contains("60s"), "{unasked}");
    assert!(unasked.contains("repair pass"), "{unasked}");
}

#[test]
fn destroying_a_vm_that_is_already_gone_is_not_a_stop() {
    let store = Store::new("/srv/vm");
    let runner = FakeRunner::new();
    let provider = QemuProvider::new(&runner, &store, HostOs::Linux);
    let mut state = RunState::new(
        Image::Linux,
        ProviderKind::Qemu,
        PathBuf::from("/srv/vm/run/linux/overlay.qcow2"),
        StartReason::Run,
        0,
    );
    state.pid = Some(4242);
    assert_eq!(provider.destroy(&state), Ok(Stopped::WasNotRunning));
}

#[test]
fn vnc_display_zero_is_port_5900() {
    assert_eq!(vnc_port(0), 5900);
    assert_eq!(vnc_port(3), 5903);
}

#[test]
fn a_free_port_is_taken_as_it_is() {
    // An OS-assigned port, freed the moment before it is asked about. Another
    // process can take it in between, which says nothing about the function,
    // so a lost draw is drawn again; a function that walked past free ports
    // would still fail every one of the attempts.
    let attempts = 50;
    let taken_as_it_is = (0..attempts).any(|_| {
        let free = std::net::TcpListener::bind(("127.0.0.1", 0))
            .expect("bind")
            .local_addr()
            .expect("addr")
            .port();
        free_port_from(free) == Ok(free)
    });
    assert!(
        taken_as_it_is,
        "no free port was taken as it was in {attempts} draws"
    );
}

#[test]
fn a_taken_port_is_walked_past() {
    let held = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind");
    let taken = held.local_addr().expect("addr").port();
    if taken > 65_000 {
        // At the very top of the range there may be no room left to walk
        // into; the OS hands ports out from the middle of it, so this is
        // one draw in tens of thousands.
        println!("skipping: the OS handed back {taken}, too near the top of the range");
        return;
    }
    let picked = free_port_from(taken).expect("a later port is free");
    assert!(picked > taken, "{picked} is not past {taken}");
    assert!(picked < taken + PORT_WALK, "{picked} left the walk");
    drop(held);
}

#[test]
fn the_three_port_walks_cannot_meet() {
    // Each preferred port is more than a whole walk from the next, so the
    // three picks can never hand out the same port however far the ones
    // before them had to move.
    assert!(u32::from(SSH_PORT) + u32::from(PORT_WALK) <= u32::from(QMP_PORT));
    assert!(u32::from(QMP_PORT) + u32::from(PORT_WALK) <= u32::from(vnc_port(VNC_DISPLAY)));
}

fn recorded_state() -> RunState {
    RunState::new(
        Image::Linux,
        ProviderKind::Qemu,
        PathBuf::from("/srv/vm/run/linux/overlay.qcow2"),
        StartReason::Run,
        0,
    )
}

#[test]
fn the_command_line_is_built_from_the_record() {
    // The record is where `create_from_golden` put the ports it could
    // actually bind, so a launch built from the constants would undo the
    // picking exactly where it matters.
    let store = Store::new("/srv/vm");
    let runner = FakeRunner::new();
    let provider = QemuProvider::new(&runner, &store, HostOs::Linux);
    let mut state = recorded_state();
    state.ssh_port = 2224;
    state.qmp_port = Some(4446);
    state.vnc = Some("127.0.0.1:5903".to_owned());
    let text = provider.launch_for(Image::Linux, &state).args().join(" ");
    assert!(text.contains("hostfwd=tcp:127.0.0.1:2224-:22"), "{text}");
    assert!(
        text.contains("-qmp tcp:127.0.0.1:4446,server=on,wait=off"),
        "{text}"
    );
    assert!(text.contains("-vnc 127.0.0.1:3"), "{text}");
}

#[test]
fn the_viewer_is_handed_the_address_in_the_form_it_accepts() {
    let store = Store::new("/srv/vm");
    let mut state = recorded_state();
    state.vnc = Some("127.0.0.1:5903".to_owned());

    let runner = FakeRunner::new().with_tool("krdc", "/usr/bin/krdc");
    let provider = QemuProvider::new(&runner, &store, HostOs::Linux);
    let note = provider.view(&state).expect("a viewer was found");
    assert_eq!(runner.spawned.borrow().len(), 1);
    assert!(
        runner.spawned.borrow()[0].contains("vnc://127.0.0.1:5903"),
        "{:?}",
        runner.spawned.borrow()
    );
    // The note is about the console, not about the URL the client wanted.
    assert!(note.contains("127.0.0.1:5903"), "{note}");

    let runner = FakeRunner::new().with_tool("vncviewer", "/usr/bin/vncviewer");
    let provider = QemuProvider::new(&runner, &store, HostOs::Linux);
    provider.view(&state).expect("a viewer was found");
    assert!(
        !runner.spawned.borrow()[0].contains("vnc://"),
        "{:?}",
        runner.spawned.borrow()
    );
}

#[test]
fn a_record_from_before_ports_could_move_launches_on_the_usual_ones() {
    // serde's defaults for an old vm.json leave 0 and None behind, and no
    // guest was ever forwarded on port 0.
    let store = Store::new("/srv/vm");
    let runner = FakeRunner::new();
    let provider = QemuProvider::new(&runner, &store, HostOs::Linux);
    let mut state = recorded_state();
    state.ssh_port = 0;
    state.qmp_port = None;
    state.vnc = None;
    let text = provider.launch_for(Image::Linux, &state).args().join(" ");
    assert!(text.contains("hostfwd=tcp:127.0.0.1:2222-:22"), "{text}");
    assert!(text.contains("tcp:127.0.0.1:4444,server=on"), "{text}");
    assert!(text.contains("-vnc 127.0.0.1:0"), "{text}");
}

#[test]
fn the_recorded_vnc_address_names_the_display_qemu_is_given() {
    let mut state = recorded_state();
    state.vnc = Some("127.0.0.1:5903".to_owned());
    assert_eq!(vnc_display_of(&state), 3);
    state.vnc = Some("127.0.0.1:5900".to_owned());
    assert_eq!(vnc_display_of(&state), 0);
    state.vnc = None;
    assert_eq!(vnc_display_of(&state), 0);
    state.vnc = Some("not an address".to_owned());
    assert_eq!(vnc_display_of(&state), 0);
}

#[test]
fn the_log_tail_skips_the_command_line_and_keeps_the_last_words() {
    use std::fmt::Write as _;

    let text = "qemu-system-x86_64 -name x\n\nline one\nline two\n";
    assert_eq!(log_tail(text), vec!["line one", "line two"]);

    let mut long = String::from("the command line\n");
    for i in 0..20 {
        let _ = writeln!(long, "line {i}");
    }
    let tail = log_tail(&long);
    assert_eq!(tail.len(), LOG_TAIL_LINES);
    assert_eq!(tail.last(), Some(&"line 19"));

    // A log holding only the command line has no last words.
    assert_eq!(log_tail("the command line\n"), [] as [&str; 0]);
    assert_eq!(log_tail(""), [] as [&str; 0]);
}

#[test]
fn a_running_guest_is_not_defunct() {
    let store = Store::new("/srv/vm");
    let runner = FakeRunner::new().with_process(
        4242,
        "qemu-system-x86_64",
        Some("qemu-system-x86_64 -name sunlit-e2e-linux"),
    );
    let provider = QemuProvider::new(&runner, &store, HostOs::Linux);
    let mut state = recorded_state();
    state.pid = Some(4242);
    assert_eq!(provider.defunct(&state), None);
}

#[test]
fn a_dead_qemu_reports_its_last_words_from_the_log() {
    // The message that ends the SSH wait: QEMU's own words, not the
    // command line the runner wrote as the log's first line.
    let dir = Scratch::new("post_mortem");
    let store = Store::new(&dir);
    let log = store.vm_log(Image::Linux);
    std::fs::create_dir_all(log.parent().expect("run dir")).expect("create");
    std::fs::write(
        &log,
        "qemu-system-x86_64.exe -name sunlit-e2e-linux -qmp tcp:127.0.0.1:4444\n\
         qemu-system-x86_64.exe: -qmp tcp:127.0.0.1:4444,server=on,wait=off: \
         Failed to bind socket: Input/output error\n",
    )
    .expect("write");

    let runner = FakeRunner::new();
    let provider = QemuProvider::new(&runner, &store, HostOs::Windows);
    let mut state = recorded_state();
    state.pid = Some(37380);
    let reason = provider.defunct(&state).expect("the process is gone");
    assert!(reason.contains("Failed to bind socket"), "{reason}");
    assert!(reason.contains(&log.display().to_string()), "{reason}");
    assert!(!reason.contains("-name sunlit-e2e-linux"), "{reason}");
}

#[test]
fn a_dead_qemu_with_no_log_still_names_where_it_would_be() {
    let store = Store::new("/srv/vm/nowhere");
    let runner = FakeRunner::new();
    let provider = QemuProvider::new(&runner, &store, HostOs::Linux);
    let mut state = recorded_state();
    state.pid = Some(37380);
    let reason = provider.defunct(&state).expect("the process is gone");
    assert!(reason.contains("has exited"), "{reason}");
    assert!(reason.contains("vm.log"), "{reason}");
}

#[test]
fn the_command_line_forwards_ssh_to_loopback_only() {
    let text = joined(Image::Linux);
    assert!(text.contains("hostfwd=tcp:127.0.0.1:2222-:22"), "{text}");
    // Binding the forward to 0.0.0.0 would put a passwordless guest on the
    // network, which is the one thing this must not do.
    assert!(!text.contains("hostfwd=tcp::"), "{text}");
}

#[test]
fn the_console_is_always_available_on_loopback_vnc() {
    let text = joined(Image::Linux);
    assert!(text.contains("-display none"), "{text}");
    assert!(text.contains("-vnc 127.0.0.1:0"), "{text}");
}

/// A screen is a VNC server bound to a head, a scanout on the device to bind
/// it to, and a size on that scanout, and none of the three is any use
/// without the others: without `max_outputs` the guest has one connector
/// however many servers are listening, without `head=` every server shows the
/// first screen, and without a size in `outputs` the guest reports the second
/// connector as disconnected and the session has one screen.
#[test]
fn a_second_screen_is_a_second_console_and_a_scanout_with_a_size() {
    let mut launch = launch(Image::Linux);
    launch.vnc_displays = vec![0, 1];
    let text = launch.args().join(" ");
    assert!(
        text.contains(&format!(
            "-vnc 127.0.0.1:0,display={DISPLAY_DEVICE_ID},head=0"
        )),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "-vnc 127.0.0.1:1,display={DISPLAY_DEVICE_ID},head=1"
        )),
        "{text}"
    );

    let device = display_args(Target::Linux, (1920, 1080), 2);
    let spec: serde_json::Value =
        serde_json::from_str(&device[1]).expect("the device is written as JSON");
    assert_eq!(spec["driver"], "virtio-vga");
    assert_eq!(spec["max_outputs"], 2);
    assert_eq!(
        spec["id"], DISPLAY_DEVICE_ID,
        "without an id there is no way to name a screen but the first: {spec}"
    );
    let outputs = spec["outputs"].as_array().expect("one entry per screen");
    assert_eq!(outputs.len(), 2, "{spec}");
    for output in outputs {
        assert_eq!(output["xres"], 1920, "{spec}");
        assert_eq!(output["yres"], 1080, "{spec}");
        assert!(
            output["name"].as_str().is_some_and(|n| !n.is_empty()),
            "the property requires a name: {spec}"
        );
    }
}

/// The ports are whatever was free when they were picked, so the second
/// screen's is not necessarily one past the first's, and the head numbers
/// are positions rather than ports.
#[test]
fn a_screen_that_had_to_move_keeps_its_place_in_the_order() {
    let mut launch = launch(Image::Linux);
    launch.vnc_displays = vec![3, 9];
    let text = launch.args().join(" ");
    assert!(
        text.contains(&format!(
            "-vnc 127.0.0.1:3,display={DISPLAY_DEVICE_ID},head=0"
        )),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "-vnc 127.0.0.1:9,display={DISPLAY_DEVICE_ID},head=1"
        )),
        "{text}"
    );
}

/// The guest everything else boots is told what it has always been told: one
/// `-vnc`, and a display device with no `max_outputs` on it.
#[test]
fn a_one_screen_guest_gets_the_command_line_it_always_got() {
    let text = joined(Image::Linux);
    assert_eq!(text.matches("-vnc ").count(), 1, "{text}");
    assert!(!text.contains("max_outputs"), "{text}");
    assert!(
        text.contains(&format!(
            "-device virtio-vga,xres={},yres={}",
            DEFAULT_CONSOLE.0, DEFAULT_CONSOLE.1
        )),
        "{text}"
    );
}

/// The Windows guest's display has no such property, and the flag that would
/// ask for one is refused a long way before this.
#[test]
fn the_windows_display_takes_no_outputs_whatever_it_is_asked() {
    let args = display_args(Target::Windows, (1920, 1080), 2).join(" ");
    assert_eq!(args, "-vga std");
}

#[test]
fn a_record_with_one_console_describes_one_screen() {
    let mut state = recorded_state();
    state.vnc = Some("127.0.0.1:5903".to_owned());
    assert_eq!(vnc_displays_of(&state), vec![3]);
    // And a record with no console at all is still a machine with a screen.
    state.vnc = None;
    assert_eq!(vnc_displays_of(&state), vec![VNC_DISPLAY]);
}

#[test]
fn a_record_with_two_consoles_describes_them_in_order() {
    let mut state = recorded_state();
    state.vnc = Some("127.0.0.1:5903".to_owned());
    state.vnc_heads = vec!["127.0.0.1:5903".to_owned(), "127.0.0.1:5907".to_owned()];
    assert_eq!(vnc_displays_of(&state), vec![3, 7]);
    // The single-console field stays the first screen's, so everything that
    // wants one console gets the one a person would look at first.
    assert_eq!(vnc_display_of(&state), 3);
}

/// The ports are real: the picker binds them to find out, so this asserts
/// what came back rather than what was hoped for.
#[test]
fn the_extra_consoles_are_picked_past_the_one_that_came_first() {
    let mut state = recorded_state();
    state.vnc = Some("127.0.0.1:5900".to_owned());
    state.screens = Some(3);
    fill_in_consoles(&mut state).expect("three loopback ports");
    assert_eq!(state.vnc_heads.len(), 3, "{:?}", state.vnc_heads);
    assert_eq!(state.vnc_heads[0], "127.0.0.1:5900");
    let displays = vnc_displays_of(&state);
    assert!(
        displays.windows(2).all(|pair| pair[0] < pair[1]),
        "the screens share a port or went backwards: {displays:?}"
    );
}

#[test]
fn a_one_screen_guest_is_left_with_the_console_it_was_given() {
    let mut state = recorded_state();
    state.vnc = Some("127.0.0.1:5900".to_owned());
    fill_in_consoles(&mut state).expect("nothing to pick");
    assert!(state.vnc_heads.is_empty(), "{:?}", state.vnc_heads);
    assert_eq!(state.consoles(), vec!["127.0.0.1:5900"]);
}

#[test]
fn the_guest_cpu_is_asked_for_rather_than_left_to_qemu() {
    // With QEMU's default `qemu64`, WHPX kills the vCPU as soon as the
    // Windows boot manager runs ("Unexpected VP exit code 4"), and the VM
    // then sits at the firmware logo forever. Both Packer templates carry
    // the same flag, which their own test checks.
    for image in Image::ALL {
        assert!(joined(image).contains("-cpu max"), "{image}");
    }
}

#[test]
fn qmp_listens_without_blocking_the_boot() {
    let text = joined(Image::Linux);
    // `wait=off` matters: with the default, QEMU would not start until
    // something connected to the monitor.
    assert!(
        text.contains("-qmp tcp:127.0.0.1:4444,server=on,wait=off"),
        "{text}"
    );
}

#[test]
fn the_windows_guest_gets_devices_it_has_drivers_for() {
    assert_eq!(vga_for(Target::Windows), "std");
    assert_eq!(vga_for(Target::Linux), "virtio-vga");
    // ide-hd lands on q35's built-in AHCI controller, which Windows has an
    // in-box driver for; virtio-blk needs one the Linux guest has and
    // Windows does not.
    assert!(
        joined(Image::Windows).contains("-device ide-hd,drive=hd0"),
        "{}",
        joined(Image::Windows)
    );
    assert!(
        joined(Image::Linux).contains("-device virtio-blk-pci,drive=hd0"),
        "{}",
        joined(Image::Linux)
    );
    for image in Image::ALL {
        assert!(joined(image).contains("if=none,id=hd0"), "{image}");
    }
}

#[test]
fn a_bad_drive_interface_is_refused_before_anything_is_spawned() {
    let mut broken = launch(Image::Windows);
    broken.overlay = PathBuf::from("/srv/vm/o.qcow2,if=ahci");
    let err = broken.validate().unwrap_err();
    assert!(err.contains("'ahci' is not one QEMU accepts"), "{err}");
    assert!(launch(Image::Linux).validate().is_ok());
}

#[test]
fn every_drive_uses_an_interface_qemu_accepts() {
    // `if=` is not free-form. An unaccepted value makes QEMU exit at
    // startup, and because the process is detached with its output in a
    // log, that surfaces ten minutes later as an SSH timeout.
    let mut with_firmware = launch(Image::Windows);
    with_firmware.firmware = Some(crate::provider::firmware::Firmware {
        code: PathBuf::from("/fw/code.fd"),
        vars: PathBuf::from("/fw/vars.fd"),
    });
    for launch in [launch(Image::Linux), launch(Image::Windows), with_firmware] {
        for arg in launch.args() {
            for field in arg.split(',') {
                let Some(value) = field.strip_prefix("if=") else {
                    continue;
                };
                assert!(
                    DRIVE_INTERFACES.contains(&value),
                    "if={value} is not one of {DRIVE_INTERFACES:?}"
                );
            }
        }
    }
}

#[test]
fn the_windows_guest_gets_more_memory_than_the_linux_one() {
    let (windows, _) = crate::provider::resources_for(Image::Windows);
    let (linux, _) = crate::provider::resources_for(Image::Linux);
    assert!(windows > linux);
}

#[test]
fn firmware_is_passed_only_when_there_is_some() {
    assert!(!joined(Image::Linux).contains("pflash"));
    let mut with_firmware = launch(Image::Windows);
    with_firmware.firmware = Some(crate::provider::firmware::Firmware {
        code: PathBuf::from("/usr/share/OVMF/OVMF_CODE.fd"),
        vars: PathBuf::from("/srv/vm/run/windows/efi-vars.fd"),
    });
    let text = with_firmware.args().join(" ");
    assert!(
        text.contains("if=pflash,format=raw,unit=0,readonly=on,file=/usr/share/OVMF/OVMF_CODE.fd"),
        "{text}"
    );
    // The writable half is the per-VM copy, never the host's own: the
    // firmware writes to it during boot, and two VMs sharing one store
    // corrupt each other's.
    assert!(
        text.contains("if=pflash,format=raw,unit=1,file=/srv/vm/run/windows/efi-vars.fd"),
        "{text}"
    );
}

#[test]
fn the_guest_clock_starts_from_utc() {
    // The renderer's whole output is a function of the date, so a guest
    // whose clock drifts to local time renders a different Earth.
    assert!(joined(Image::Linux).contains("-rtc base=utc"));
}

#[test]
fn the_vm_carries_the_ownership_prefix_into_qemu() {
    assert!(joined(Image::Linux).contains("-name sunlit-e2e-linux"));
}

#[test]
fn every_guest_gets_an_absolute_pointer_so_the_cursor_is_where_the_host_put_it() {
    // VNC sends absolute coordinates and QEMU's implicit PS/2 mouse is a
    // relative device, so a guest without an absolute pointer of its own
    // gets deltas and its own acceleration on top of them, and its cursor
    // drifts away from the host's. Each guest takes the device it has a
    // driver for.
    assert!(
        joined(Image::Linux).contains("-device virtio-tablet-pci"),
        "{}",
        joined(Image::Linux)
    );
    for image in [Image::Windows, Image::WindowsBuilder] {
        let text = joined(image);
        assert!(text.contains("-device usb-tablet,bus=xhci.0"), "{text}");
        // The tablet needs a controller, and the controller has to be named
        // before the device that sits on it.
        let controller = text.find(USB_CONTROLLER).expect("a USB controller");
        assert!(
            controller < text.find("usb-tablet").expect("a tablet"),
            "{text}"
        );
        assert!(!text.contains("virtio-tablet"), "{text}");
    }
}

/// One tablet per head is what a two-screen guest wants and not what QEMU's
/// `display=` gives on an input device: it is accepted, never resolved, and
/// both screens' pointer events were measured arriving at the same tablet.
/// A second device nothing speaks to is worse than none, so there is one.
#[test]
fn a_guest_with_two_screens_still_has_one_pointer() {
    let mut launch = launch(Image::Linux);
    launch.vnc_displays = vec![0, 1];
    let text = launch.args().join(" ");
    assert_eq!(
        text.matches("virtio-tablet-pci").count(),
        1,
        "a tablet per head is what this wants and not what QEMU's \
         display= does on an input device: {text}"
    );
    assert!(!text.contains("virtio-tablet-pci,display"), "{text}");
}

/// `head=` on a VNC server is silently ignored unless `display=` names the
/// device the head is on: QEMU looks a console up only when it has a device,
/// so without one both servers serve the first screen and the second window
/// is a copy of the first. A device id that does not exist is refused at
/// startup, which is why naming it is safe and leaving it out is not.
#[test]
fn a_screens_vnc_server_names_the_device_its_head_is_on() {
    let mut launch = launch(Image::Linux);
    launch.vnc_displays = vec![0, 1];
    let text = launch.args().join(" ");
    for head in 0..2 {
        assert!(
            text.contains(&format!(
                "-vnc 127.0.0.1:{head},display={DISPLAY_DEVICE_ID},head={head}"
            )),
            "{text}"
        );
    }
    // And a one-screen guest names neither, because its display device has
    // no id and its console is the only one there is.
    let single = joined(Image::Linux);
    assert!(single.contains("-vnc 127.0.0.1:0 "), "{single}");
    assert!(!single.contains("display=gpu"), "{single}");
}

#[test]
fn the_linux_console_is_a_size_the_host_chose_rather_than_one_the_guest_picked() {
    // `-device virtio-vga` rather than `-vga virtio`, because only the
    // device form carries the properties that set the preferred mode.
    let args = launch(Image::Linux).args();
    assert!(
        args.join(" ")
            .contains("-device virtio-vga,xres=1920,yres=1080"),
        "{args:?}"
    );
    assert!(!args.iter().any(|arg| arg == "-vga"), "{args:?}");

    let mut small = launch(Image::Linux);
    small.console = (1280, 800);
    assert!(
        small.args().join(" ").contains("xres=1280,yres=800"),
        "{:?}",
        small.args()
    );

    // The Windows guest's emulated VGA has no such property, and its console
    // is a Hyper-V matter anyway.
    let windows = joined(Image::Windows);
    assert!(windows.contains("-vga std"), "{windows}");
    assert!(!windows.contains("xres="), "{windows}");
}

#[test]
fn the_desktop_reaches_the_guest_through_fw_cfg_and_only_when_one_was_asked_for() {
    // No flag means the image's own default, so a guest booted by anything
    // that does not know about this behaves as it always did.
    assert!(
        !joined(Image::Linux).contains("fw_cfg"),
        "{}",
        joined(Image::Linux)
    );

    let mut with_desktop = launch(Image::Linux);
    with_desktop.login = Login::new(Desktop::Gnome, SessionType::X11).ok();
    let text = with_desktop.args().join(" ");
    assert!(
        text.contains("-fw_cfg name=opt/sunlit/desktop,string=gnome-xorg"),
        "{text}"
    );
    with_desktop.login = Login::new(Desktop::Gnome, SessionType::Wayland).ok();
    let text = with_desktop.args().join(" ");
    assert!(
        text.contains("-fw_cfg name=opt/sunlit/desktop,string=gnome-wayland"),
        "{text}"
    );
}

#[test]
fn the_overlay_is_a_child_with_the_backing_format_stated() {
    let args = overlay_args(
        Path::new("/srv/vm/images/linux/golden.qcow2"),
        Path::new("/srv/vm/run/linux/overlay.qcow2"),
    );
    assert_eq!(args[0], "create");
    assert!(args.contains(&"-F".to_owned()), "{args:?}");
    assert!(args.contains(&"qcow2".to_owned()));
    assert_eq!(
        args.last().map(String::as_str),
        Some("/srv/vm/run/linux/overlay.qcow2")
    );
    let backing = args.iter().position(|a| a == "-b").expect("backing flag");
    assert_eq!(args[backing + 1], "/srv/vm/images/linux/golden.qcow2");
}

#[test]
fn the_accelerator_follows_the_host() {
    assert_eq!(accelerator_for(HostOs::Windows), "whpx");
    assert_eq!(accelerator_for(HostOs::Linux), "kvm");
    assert_eq!(accelerator_for(HostOs::Other), "none");
}
