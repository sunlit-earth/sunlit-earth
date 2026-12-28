use super::*;
use crate::runner::CommandOutput;
use crate::runner::fake::FakeRunner;
use crate::test_support::Scratch;

fn target() -> SshTarget {
    SshTarget {
        user: "tester".to_owned(),
        host: "127.0.0.1".to_owned(),
        port: 2222,
        key: PathBuf::from("/srv/vm/ssh/id_ed25519"),
    }
}

#[test]
fn the_known_hosts_file_sits_beside_the_key_and_never_in_the_home_directory() {
    // `NUL` is what this used to be on a Windows host, and the MSYS2 ssh
    // that Git for Windows ships took it literally: the run left a file
    // called NUL in the directory the xtask was started from. A path in the
    // store is one both clients understand.
    // Joined rather than spelled out, because `with_file_name` uses the
    // host's own separator and this test runs on all three.
    let dir = Path::new("/srv/vm/ssh");
    let expected = dir.join("known_hosts");
    assert_eq!(known_hosts(&dir.join("id_ed25519")), expected);
    let options = common_options(&dir.join("id_ed25519"));
    assert!(
        options.contains(&format!("UserKnownHostsFile={}", expected.display())),
        "{options:?}"
    );
    for option in &options {
        assert!(
            !option.contains("NUL") && !option.contains("/dev/null"),
            "{option} names a null device only one of the two clients understands"
        );
    }
}

#[test]
fn a_store_under_a_directory_with_a_space_is_quoted_for_ssh() {
    // UserKnownHostsFile takes a list of files separated by whitespace, so
    // an unquoted path with a space in it is two paths, neither of them
    // real. %LOCALAPPDATA% carries the account name, which can have one.
    let spaced = Path::new("/home/Ada Byron/.local/SunlitEarth/vm/ssh").join("id_ed25519");
    let option = known_hosts_option(&spaced);
    assert!(option.starts_with("UserKnownHostsFile=\""), "{option}");
    assert!(option.ends_with("known_hosts\""), "{option}");
    // The ordinary case stays the plain path it looks like.
    let plain = Path::new("/srv/vm/ssh").join("id_ed25519");
    assert_eq!(
        known_hosts_option(&plain),
        format!(
            "UserKnownHostsFile={}",
            Path::new("/srv/vm/ssh").join("known_hosts").display()
        )
    );
}

#[test]
fn the_known_hosts_file_is_inside_the_image_store() {
    // Which is what makes it the xtask's own junk rather than the
    // developer's, and what a `vm purge` of the whole store would take with
    // it.
    let store = crate::store::Store::new("/srv/vm");
    assert!(store.contains(&known_hosts(&store.ssh_key())));
}

/// Every boot starts with an empty file, which is what makes the
/// changed-key banner unreachable: the keys behind this one address belong
/// to whichever guest last booted, and the Linux guest's are new every time.
#[test]
fn forgetting_the_host_keys_leaves_the_key_pair_alone() {
    let dir = Scratch::new("ssh_forget_host_keys");
    let store = crate::store::Store::new(&dir);
    let known = known_hosts(&store.ssh_key());
    std::fs::create_dir_all(known.parent().expect("a parent")).expect("temp tree");
    std::fs::write(&known, b"[127.0.0.1]:2222 ssh-ed25519 AAAA\n").expect("write");
    // The key pair itself is what the guests trust, and it stays.
    std::fs::write(store.ssh_key(), b"private").expect("write");

    forget_host_keys(&store);
    assert!(!known.exists());
    assert!(store.ssh_key().is_file());
    // A missing file is the ordinary case, so a second call is a no-op
    // rather than a warning.
    forget_host_keys(&store);
}

#[test]
fn every_connection_refuses_to_prompt_for_anything() {
    let options = common_options(Path::new("/k"));
    assert!(options.contains(&"BatchMode=yes".to_owned()));
    assert!(options.contains(&"IdentitiesOnly=yes".to_owned()));
    assert!(options.contains(&"StrictHostKeyChecking=no".to_owned()));
}

#[test]
fn the_ssh_command_puts_the_remote_command_last() {
    let cmd = ssh_command(&target(), Some("whoami"));
    assert_eq!(cmd.program, "ssh");
    assert_eq!(cmd.args.last().map(String::as_str), Some("whoami"));
    let destination = cmd.args.len() - 2;
    assert_eq!(cmd.args[destination], "tester@127.0.0.1");
    assert!(cmd.args.contains(&"-p".to_owned()));
    assert!(cmd.args.contains(&"2222".to_owned()));
}

#[test]
fn an_interactive_session_passes_no_remote_command() {
    let cmd = ssh_command(&target(), None);
    assert_eq!(
        cmd.args.last().map(String::as_str),
        Some("tester@127.0.0.1")
    );
}

#[test]
fn scp_spells_the_port_with_a_capital_p_in_both_directions() {
    let to = scp_to_command(&target(), Path::new("/tmp/app"), "/var/lib/sunlit-e2e/bin/");
    assert_eq!(to.program, "scp");
    assert!(to.args.contains(&"-P".to_owned()), "{:?}", to.args);
    assert!(!to.args.contains(&"-p".to_owned()), "{:?}", to.args);
    assert_eq!(
        to.args.last().map(String::as_str),
        Some("tester@127.0.0.1:/var/lib/sunlit-e2e/bin/")
    );

    let from = scp_from_command(
        &target(),
        "/var/lib/sunlit-e2e/results",
        Path::new("/tmp/out"),
    );
    assert!(from.args.contains(&"-P".to_owned()));
    assert_eq!(from.args.last().map(String::as_str), Some("/tmp/out"));
    let remote = from.args.len() - 2;
    assert_eq!(
        from.args[remote],
        "tester@127.0.0.1:/var/lib/sunlit-e2e/results"
    );
}

#[test]
fn a_windows_guest_path_reaches_scp_with_forward_slashes() {
    // The remote half of an scp argument goes through cmd.exe on a Windows
    // guest, which does not handle backslashes there reliably.
    assert_eq!(scp_remote_path(r"C:\sunlit-e2e\bin"), "C:/sunlit-e2e/bin");
    assert_eq!(
        scp_remote_path("/var/lib/sunlit-e2e/results"),
        "/var/lib/sunlit-e2e/results"
    );

    let cmd = scp_to_command(&target(), Path::new("/tmp/app"), r"C:\sunlit-e2e\bin");
    assert_eq!(
        cmd.args.last().map(String::as_str),
        Some("tester@127.0.0.1:C:/sunlit-e2e/bin")
    );
}

#[test]
fn copies_are_recursive_so_a_results_directory_comes_back_whole() {
    let from = scp_from_command(&target(), "r", Path::new("/tmp/out"));
    assert!(from.args.contains(&"-r".to_owned()));
}

#[test]
fn waiting_succeeds_as_soon_as_the_guest_answers() {
    let runner = FakeRunner::new().on(
        "sunlit-e2e-ssh-ready",
        CommandOutput::ok("sunlit-e2e-ssh-ready\n"),
    );
    let elapsed = wait_ready(
        &runner,
        &target(),
        Duration::from_millis(50),
        Duration::from_millis(1),
        &|| None,
    )
    .expect("ready");
    assert!(elapsed < Duration::from_secs(1));
}

#[test]
fn waiting_gives_up_with_the_last_error_rather_than_a_bare_timeout() {
    let runner = FakeRunner::new().on(
        "sunlit-e2e-ssh-ready",
        CommandOutput::failed(255, "Connection refused"),
    );
    let err = wait_ready(
        &runner,
        &target(),
        Duration::from_millis(5),
        Duration::from_millis(1),
        &|| None,
    )
    .unwrap_err();
    assert!(err.contains("127.0.0.1:2222"), "{err}");
    assert!(err.contains("Connection refused"), "{err}");
}

#[test]
fn a_guest_reported_dead_ends_the_wait_with_the_reason() {
    let runner = FakeRunner::new().on(
        "sunlit-e2e-ssh-ready",
        CommandOutput::failed(255, "Connection refused"),
    );
    // An hour of timeout and an hour of poll: reaching the assertions at
    // all proves the wait ended on the verdict rather than on either.
    let err = wait_ready(
        &runner,
        &target(),
        Duration::from_hours(1),
        Duration::from_hours(1),
        &|| Some("qemu has exited".to_owned()),
    )
    .unwrap_err();
    assert!(err.contains("not coming up"), "{err}");
    assert!(err.contains("qemu has exited"), "{err}");
}

#[test]
fn a_guest_that_answers_is_never_asked_whether_it_died() {
    // The probe settles it: a guest that answered is alive whatever a
    // stale process table would have said.
    let runner = FakeRunner::new().on(
        "sunlit-e2e-ssh-ready",
        CommandOutput::ok("sunlit-e2e-ssh-ready\n"),
    );
    wait_ready(
        &runner,
        &target(),
        Duration::from_millis(50),
        Duration::from_millis(1),
        &|| unreachable!("a successful probe settles it"),
    )
    .expect("ready");
}
