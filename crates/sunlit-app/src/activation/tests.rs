use super::*;

#[test]
fn a_launch_survives_its_encoding() {
    let launch = Launch {
        version: Some("1.2.3-beta.1".to_owned()),
        exe: Some(r"C:\Program Files\Sunlit 100% = Earth\sunlit-earth.exe".to_owned()),
        activation_token: Some("kwin-42_TIME1234".to_owned()),
        startup_id: Some("/home/jörg/Ünïcode ☀/sunlit-earth".to_owned()),
    };
    let text = launch.encode();
    assert!(text.ends_with("\n\n"), "{text:?}");
    let lines: Vec<&str> = text.lines().take_while(|line| !line.is_empty()).collect();
    for line in &lines {
        assert_eq!(line.matches('=').count(), 1, "{line}");
        assert!(line.is_ascii(), "{line}");
    }
    assert_eq!(Launch::decode(lines), launch);
}

#[test]
fn a_launch_that_leaves_fields_out_is_still_understood() {
    let launch = Launch {
        version: Some("1.0.0".to_owned()),
        ..Launch::default()
    };
    let text = launch.encode();
    assert_eq!(Launch::decode(text.lines()), launch);
    assert_eq!(
        Launch::decode(["unknown=x", "no equals sign", "exe=%zz", "version=2"]),
        Launch {
            version: Some("2".to_owned()),
            ..Launch::default()
        }
    );
}

#[test]
fn the_notice_is_for_another_version_only() {
    let running = "0.5.0";
    let launch = |version: Option<&str>| Launch {
        version: version.map(str::to_owned),
        ..Launch::default()
    };
    assert!(!launch(Some(running)).version_differs(running));
    assert!(launch(Some("0.6.0")).version_differs(running));
    assert!(
        !launch(None).version_differs(running),
        "a reopen that says nothing is this version"
    );
}

#[test]
fn the_running_instance_reads_up_to_the_empty_line() {
    let launch = Launch {
        version: Some("9.9.9".to_owned()),
        exe: Some("/opt/sunlit earth".to_owned()),
        ..Launch::default()
    };
    let text = launch.encode() + "trailing=ignored\n";
    assert_eq!(read_launch(text.as_bytes()), Some(launch));
    assert_eq!(
        read_launch("version=1\n".as_bytes()),
        None,
        "a launch that ends before its empty line said nothing"
    );
    let flood = "x=y\n".repeat(MAX_LINES + 1) + "\n";
    assert_eq!(read_launch(flood.as_bytes()), None);
}

#[test]
fn the_socket_name_is_per_user_and_stable() {
    let a = socket_name("sunlit-earth-app", "uid1000");
    assert_eq!(a, socket_name("sunlit-earth-app", "uid1000"));
    assert_ne!(a, socket_name("sunlit-earth-app", "uid1001"));
    assert_ne!(a, socket_name("sunlit-earth-e2e", "uid1000"));
    assert_eq!(user_part(), user_part());
}

#[test]
fn the_socket_is_a_file_in_the_runtime_folder_when_there_is_one() {
    let dir = std::env::temp_dir().join("run-user-1000");
    let none = |_: &Path| false;
    let found = addresses("sunlit-earth-app", "uid1000", dir.to_str(), None, none);
    let [Address::File(path)] = found.as_slice() else {
        panic!("an absolute runtime folder holds the socket: {found:?}");
    };
    assert_eq!(path.parent(), Some(dir.as_path()));
    assert_ne!(
        found,
        addresses("sunlit-earth-e2e", "uid1000", dir.to_str(), None, none),
        "two instance names are two sockets"
    );
    for unset in [None, Some(""), Some("  "), Some("relative/run")] {
        assert_eq!(
            addresses("sunlit-earth-app", "uid1000", unset, Some(1000), none),
            [Address::Namespaced(socket_name(
                "sunlit-earth-app",
                "uid1000"
            ))],
            "{unset:?}"
        );
    }
}

#[test]
fn the_runtime_folder_comes_first_then_the_uids_and_the_name_only_without_either() {
    let instance = "sunlit-earth-app";
    let named = Address::Namespaced(socket_name(instance, "uid1000"));
    let in_run_user =
        Address::File(Path::new("/run/user/1000").join(format!("{instance}-activation.sock")));
    let elsewhere = std::env::temp_dir().join("xdg-runtime");
    let in_elsewhere = Address::File(elsewhere.join(format!("{instance}-activation.sock")));
    let exists = |_: &Path| true;
    let missing = |_: &Path| false;

    assert_eq!(
        addresses(instance, "uid1000", elsewhere.to_str(), Some(1000), exists),
        [in_elsewhere.clone(), in_run_user.clone()],
        "with a folder of the user's own, the name every user can reach is left out"
    );
    assert_eq!(
        addresses(instance, "uid1000", None, Some(1000), exists),
        std::slice::from_ref(&in_run_user),
        "a shell without XDG_RUNTIME_DIR still finds /run/user/<uid>"
    );
    assert_eq!(
        addresses(instance, "uid1000", elsewhere.to_str(), Some(1000), missing),
        [in_elsewhere]
    );
    assert_eq!(
        addresses(instance, "uid1000", None, Some(1000), missing),
        std::slice::from_ref(&named)
    );
    assert_eq!(
        addresses(instance, "uid1000", Some(""), None, exists),
        [named],
        "no uid, no runtime folder: only the name, as on Windows and macOS"
    );
}

#[cfg(unix)]
#[test]
fn the_runtime_folder_that_is_run_user_is_tried_once() {
    let instance = "sunlit-earth-app";
    assert_eq!(
        addresses(
            instance,
            "uid1000",
            Some("/run/user/1000"),
            Some(1000),
            |_| true
        ),
        [Address::File(
            Path::new("/run/user/1000").join(format!("{instance}-activation.sock"))
        )]
    );
}

#[test]
fn an_unreachable_instance_names_every_address_and_its_error() {
    let file = Address::File(std::env::temp_dir().join("a.sock"));
    let named = Address::Namespaced("b".to_owned());
    let message = describe_failures(&[
        (&file, "permission denied".to_owned()),
        (&named, "connection refused".to_owned()),
    ]);
    assert!(
        message.contains(&format!("`{file}`: permission denied")),
        "{message}"
    );
    assert!(message.contains("`b`: connection refused"), "{message}");
    assert_eq!(describe_failures(&[]), "there was no address to try");
}

#[test]
fn an_instance_nobody_listens_for_reads_as_an_older_version() {
    let instance = format!("sunlit-earth-activation-older-{}", std::process::id());
    let e = connect(&this_addresses(&instance), Duration::ZERO).expect_err("nobody listens there");
    assert!(e.nobody_listens, "{e}");
}

#[test]
fn a_listener_that_answers_wrongly_is_not_an_older_version() {
    let instance = format!("sunlit-earth-activation-wrong-{}", std::process::id());
    let ActivationListener { listener, .. } = bind(&instance).expect("the socket binds");
    let _server = std::thread::spawn(move || {
        if let Some(Ok(mut stream)) = listener.incoming().next() {
            let _ = stream.write_all(b"hello\n");
        }
    });
    let e = exchange(&this_addresses(&instance), &Launch::default())
        .expect_err("the answer is not a pid");
    assert!(!e.nobody_listens, "{e}");
}

#[test]
fn answers_beyond_the_limit_are_refused_and_a_finished_one_frees_its_place() {
    let answering = Arc::new(AtomicUsize::new(0));
    let slots: Vec<AnswerSlot> = (0..MAX_ANSWERING)
        .map(|_| AnswerSlot::take(&answering).expect("a free place"))
        .collect();
    assert!(AnswerSlot::take(&answering).is_none());
    drop(slots);
    assert_eq!(answering.load(Ordering::Acquire), 0);
    assert!(AnswerSlot::take(&answering).is_some());
}

#[test]
fn the_startup_time_is_the_ids_time_suffix() {
    assert_eq!(startup_time("kdeinit;host;1234;0_TIME5678"), Some(5678));
    assert_eq!(startup_time("no-time-here"), None);
    assert_eq!(startup_time("broken_TIMEnow"), None);
}

#[test]
fn a_hidden_second_launch_does_not_connect() {
    let instance = format!("sunlit-earth-activation-quiet-{}", std::process::id());
    let (tx, rx) = crossbeam_channel::bounded(1);
    let _thread = bind(&instance)
        .expect("the socket binds")
        .serve(move |launch| {
            let _ = tx.send(launch);
        })
        .expect("the listener starts");
    assert_eq!(second_launch(&instance, true), SecondLaunch::StayedQuiet);
    assert!(
        rx.recv_timeout(Duration::from_millis(500)).is_err(),
        "a hidden launch reached the running instance"
    );
}

/// The whole exchange over a real socket, as a second launch and the
/// running instance do it.
#[test]
fn a_second_launch_reaches_the_running_instance() {
    let instance = format!("sunlit-earth-activation-test-{}", std::process::id());
    let (tx, rx) = crossbeam_channel::bounded(1);
    let _thread = bind(&instance)
        .expect("the socket binds")
        .serve(move |launch| {
            let _ = tx.send(launch);
        })
        .expect("the listener starts");
    let launch = Launch {
        version: Some("0.0.1".to_owned()),
        exe: Some("/a path/with = signs %".to_owned()),
        ..Launch::default()
    };
    let pid = hand_over(&instance, launch.clone()).expect("the exchange completes");
    assert_eq!(pid, std::process::id());
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(5))
            .expect("the launch arrives"),
        launch
    );
}
