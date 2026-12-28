use super::*;

const STREAM: &str = concat!(
    r#"{"reason":"compiler-artifact","package_id":"sunlit-core 0.1.0","target":{"kind":["lib"],"name":"sunlit-core"},"profile":{"test":false},"executable":null}"#,
    "\n",
    r#"{"reason":"compiler-artifact","package_id":"sunlit-earth 0.1.0","target":{"kind":["bin"],"name":"sunlit-earth"},"profile":{"test":false},"executable":"/home/dev/t/debug/sunlit-earth"}"#,
    "\n",
    r#"{"reason":"compiler-artifact","package_id":"sunlit-earth 0.1.0","target":{"kind":["test"],"name":"e2e"},"profile":{"test":true},"executable":"/home/dev/t/debug/deps/e2e-9f3c1a2b"}"#,
    "\n",
    r#"{"reason":"compiler-artifact","package_id":"sunlit-earth 0.1.0","target":{"kind":["test"],"name":"slint_ui"},"profile":{"test":true},"executable":"/home/dev/t/debug/deps/slint_ui-7d21"}"#,
    "\n",
    r#"{"reason":"build-finished","success":true}"#,
    "\n",
);

#[test]
fn only_artifacts_with_an_executable_come_through() {
    let artifacts = parse_artifacts(STREAM);
    assert_eq!(artifacts.len(), 3);
    assert!(
        artifacts
            .iter()
            .all(|a| !a.executable.as_os_str().is_empty())
    );
}

#[test]
fn the_test_harness_is_found_by_name() {
    let artifacts = parse_artifacts(STREAM);
    let e2e = test_binary(&artifacts, "e2e").expect("the e2e harness");
    assert_eq!(
        e2e.executable,
        PathBuf::from("/home/dev/t/debug/deps/e2e-9f3c1a2b")
    );
    assert!(e2e.is_test);
    assert!(test_binary(&artifacts, "soak").is_none());
}

#[test]
fn the_application_binary_is_found_separately() {
    let artifacts = parse_artifacts(STREAM);
    let app = bin(&artifacts, "sunlit-earth").expect("the app");
    assert_eq!(
        app.executable,
        PathBuf::from("/home/dev/t/debug/sunlit-earth")
    );
    assert!(!app.is_test);
    // The harness and the binary it spawns are different files, and
    // confusing them would copy the wrong one into the guest.
    assert_ne!(
        app.executable,
        test_binary(&artifacts, "e2e").unwrap().executable
    );
}

#[test]
fn a_lib_artifact_is_never_mistaken_for_a_binary() {
    let artifacts = parse_artifacts(STREAM);
    assert!(bin(&artifacts, "sunlit-core").is_none());
}

#[test]
fn noise_on_the_stream_is_ignored_rather_than_fatal() {
    let noisy = format!("warning: unused variable\n{STREAM}not json either\n");
    assert_eq!(parse_artifacts(&noisy).len(), 3);
    assert_eq!(parse_artifacts(""), [] as [Artifact; 0]);
}

#[test]
fn windows_paths_survive_the_round_trip() {
    let line = r#"{"reason":"compiler-artifact","target":{"kind":["test"],"name":"e2e"},"profile":{"test":true},"executable":"C:\\work\\target\\debug\\deps\\e2e-1a2b.exe"}"#;
    let artifacts = parse_artifacts(line);
    assert_eq!(
        artifacts[0].executable,
        PathBuf::from(r"C:\work\target\debug\deps\e2e-1a2b.exe")
    );
}
