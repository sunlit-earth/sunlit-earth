use super::*;

fn sample() -> RunState {
    let mut state = RunState::new(
        Image::Linux,
        ProviderKind::Qemu,
        PathBuf::from("/srv/vm/run/linux/overlay.qcow2"),
        StartReason::Keep,
        1_755_600_000,
    );
    state.ssh_host = "127.0.0.1".to_owned();
    state.ssh_port = 2222;
    state.ssh_user = "tester".to_owned();
    state.vnc = Some("127.0.0.1:5900".to_owned());
    state.qmp_port = Some(4444);
    state.pid = Some(1234);
    state
}

#[test]
fn a_state_file_round_trips() {
    let state = sample();
    let parsed = RunState::from_json(&state.to_json()).expect("round trip");
    assert_eq!(parsed, state);
    assert_eq!(parsed.provider_kind(), Some(ProviderKind::Qemu));
}

#[test]
fn the_reason_is_stored_in_lowercase() {
    let json = sample().to_json();
    assert!(json.contains(r#""reason": "keep""#), "{json}");
    let parsed = RunState::from_json(&json.replace(r#""keep""#, r#""up""#)).expect("parses");
    assert_eq!(parsed.reason, StartReason::Up);
}

#[test]
fn a_minimal_state_file_parses() {
    let parsed = RunState::from_json(
        r#"{"target":"windows","provider":"hyperv","vm_name":"sunlit-e2e-windows",
                "overlay":"C:/vm/run/windows/overlay.vhdx","reason":"run"}"#,
    )
    .expect("defaults fill the rest");
    assert!(parsed.is_ours());
    assert_eq!(parsed.pid, None);
    assert_eq!(parsed.ssh_port, 0);
    // A record written before the hand-over was recorded at all reads as a
    // guest nobody was handed, which is the answer that costs a dialog
    // rather than the one that promises a password nobody blanked.
    assert!(!parsed.handed_over);
    // And one written before the desktop was recorded reads as a guest on
    // the image's own default, which is what it is.
    assert_eq!(parsed.desktop, None);
    // A record from before a builder could be stopped reads as a guest
    // nobody stopped, so a crashed one is not mistaken for one to resume.
    assert!(!parsed.stopped);
    // A record from before there was more than one image per target can
    // only be about that target's desktop image, and reads as one.
    assert_eq!(parsed.image(), Some(Image::Windows));
}

#[test]
fn a_builder_guest_records_the_image_it_is_a_child_of() {
    let state = RunState::new(
        Image::WindowsBuilder,
        ProviderKind::HyperV,
        PathBuf::from("C:/vm/run/windows-builder/overlay.vhdx"),
        StartReason::Dist,
        1_755_600_000,
    );
    let json = state.to_json();
    assert!(json.contains(r#""image": "windows-builder""#), "{json}");
    // The target is the operating system, which is what the guest contract,
    // the SSH account and the job scripts key on.
    assert!(json.contains(r#""target": "windows""#), "{json}");
    assert!(json.contains(r#""reason": "dist""#), "{json}");
    let parsed = RunState::from_json(&json).expect("round trip");
    assert_eq!(parsed, state);
    assert_eq!(parsed.image(), Some(Image::WindowsBuilder));
    assert_eq!(parsed.target(), Some(Target::Windows));
    assert!(parsed.is_ours());
}

/// The image and the target are written together and read separately, so a
/// record where they disagree would send a teardown to one image's overlay
/// while asking the other's guest contract about it. Neither half wins.
#[test]
fn a_record_whose_image_and_target_disagree_is_not_ours() {
    let mut state = sample();
    state.image = Image::WindowsBuilder.slug().to_owned();
    assert_eq!(state.image(), None);
    assert!(!state.is_ours());

    let mut unknown = sample();
    unknown.image = "windows-server-core".to_owned();
    assert_eq!(unknown.image(), None);
    assert!(!unknown.is_ours());
}

#[test]
fn a_guest_booted_into_a_named_desktop_says_which_in_its_record() {
    let mut state = sample();
    state.desktop = Some(crate::provider::desktop::Desktop::Xfce.flag().to_owned());
    let json = state.to_json();
    assert!(json.contains(r#""desktop": "xfce""#), "{json}");
    let parsed = RunState::from_json(&json).expect("round trip");
    assert_eq!(parsed, state);
    assert_eq!(
        parsed
            .desktop
            .as_deref()
            .and_then(crate::provider::desktop::Desktop::parse),
        Some(crate::provider::desktop::Desktop::Xfce)
    );
}

#[test]
fn a_guest_booted_into_a_wayland_session_says_so_in_its_record() {
    use crate::provider::desktop::{Desktop, Login, SessionType};
    let mut state = sample();
    let gnome = Login::new(Desktop::Gnome, SessionType::Wayland).expect("offered");
    state.desktop = Some(gnome.desktop().flag().to_owned());
    state.session_type = Some(gnome.session_type().flag().to_owned());
    let json = state.to_json();
    assert!(json.contains(r#""session_type": "wayland""#), "{json}");
    let parsed = RunState::from_json(&json).expect("round trip");
    assert_eq!(parsed.login(), Some(gnome));

    state.session_type = None;
    assert_eq!(
        state.login().map(Login::session_type),
        Some(SessionType::X11),
        "a record without the field is an X11 guest"
    );
}

#[test]
fn a_handed_over_guest_says_so_in_its_record() {
    let mut state = sample();
    state.handed_over = true;
    let json = state.to_json();
    assert!(json.contains(r#""handed_over": true"#), "{json}");
    assert_eq!(RunState::from_json(&json).expect("round trip"), state);
}

#[test]
fn a_crashed_build_leaves_a_record_that_names_itself_as_one() {
    // Written before the image field existed, which is the shape a record
    // from the last release has.
    // What `vm status` reads after a build died: the same file every other
    // guest leaves, distinguishable only by its reason, and naming the
    // unfinished disk that `vm down` deletes with it.
    let json = r#"{"format_version":1,"target":"windows","provider":"hyperv",
             "vm_name":"sunlit-e2e-windows",
             "overlay":"C:/vm/run/windows/build.vhdx","reason":"build",
             "ssh_user":"tester","ssh_port":22,"started_unix":1755600000}"#;
    let parsed = RunState::from_json(json).expect("a build record parses");
    assert_eq!(parsed.reason, StartReason::Build);
    assert!(parsed.is_ours());
    assert!(parsed.reason.label().contains("build"));
    assert!(
        parsed.overlay.to_string_lossy().ends_with("build.vhdx"),
        "{:?}",
        parsed.overlay
    );
    // And it round trips under the same spelling, because the file is
    // written by one version of this and read by another.
    let mut state = RunState::new(
        Image::Windows,
        ProviderKind::HyperV,
        PathBuf::from("C:/vm/run/windows/build.vhdx"),
        StartReason::Build,
        1_755_600_000,
    );
    state.ssh_user = "tester".to_owned();
    state.ssh_port = 22;
    assert!(state.to_json().contains(r#""reason": "build""#));
    assert_eq!(
        RunState::from_json(&state.to_json()).expect("round trip"),
        state
    );
}

/// The two guests `is_running` cannot tell apart. One is resumed and the
/// other is cleared away, so the record has to say which is which, and what
/// ending each costs is not the same sentence either: a stopped builder
/// holds a build directory and a crashed one holds nothing.
#[test]
fn a_stopped_guest_is_told_from_a_crashed_one_by_its_record() {
    let mut crashed = sample();
    crashed.reason = StartReason::Suite;
    assert!(!crashed.stopped);
    assert!(
        crashed
            .cost_of_ending()
            .is_some_and(|cost| cost.contains("empty target directory"))
    );

    let mut stopped = crashed.clone();
    stopped.stopped = true;
    let json = stopped.to_json();
    assert!(json.contains(r#""stopped": true"#), "{json}");
    assert_eq!(RunState::from_json(&json).expect("round trip"), stopped);
    let cost = stopped.cost_of_ending().expect("a stopped guest holds one");
    assert!(cost.contains("build directory"), "{cost}");
    assert!(!cost.contains("running in it"), "{cost}");

    // And a stopped guest of a kind that costs nothing to end still says
    // what it is holding, because that is the property of being stopped
    // rather than of what it was booted for.
    let mut kept = sample();
    kept.stopped = true;
    assert_eq!(kept.reason.cost_of_ending(), None);
    assert!(kept.cost_of_ending().is_some());
}

#[test]
fn a_state_file_naming_a_foreign_vm_is_not_ours() {
    let mut state = sample();
    state.vm_name = "production-db".to_owned();
    assert!(!state.is_ours());

    let mut other = sample();
    other.target = "solaris".to_owned();
    assert!(!other.is_ours());
}

#[test]
fn a_truncated_state_file_is_an_error_not_a_default() {
    assert!(RunState::from_json("{\"target\":").is_err());
    assert!(RunState::from_json("{}").is_err());
}
