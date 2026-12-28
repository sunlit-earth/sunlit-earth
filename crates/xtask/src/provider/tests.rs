use super::*;

#[test]
fn a_builder_never_gets_less_of_the_host_than_the_guest_under_test() {
    // Not a check on the figures, which are a judgement about this host, but
    // on the ordering: a release build with fat LTO is the heaviest thing
    // any guest does, and it runs in the image with the least in it.
    for target in Target::ALL {
        let (desktop_mib, _) = resources_for(Image::desktop(target));
        let (builder_mib, _) = resources_for(Image::builder(target));
        assert!(builder_mib >= desktop_mib, "{target}");
    }
    // The two builders run the same work, so what differs between them is
    // memory alone, and only because one of the two has been measured.
    assert_eq!(
        resources_for(Image::WindowsBuilder).1,
        resources_for(Image::LinuxBuilder).1
    );
}

/// A builder's cores come from the host rather than from a constant, so a
/// sixteen-core machine stops giving half of itself to nothing.
#[test]
fn a_builder_gets_one_vcpu_per_core_this_host_will_give_a_thread() {
    assert_eq!(builder_cpus(Some(16)), 16);
    assert_eq!(builder_cpus(Some(4)), 4);
    assert_eq!(builder_cpus(Some(1)), 1);
    // A host that cannot be asked at all keeps the figure both builders had
    // before anybody asked.
    assert_eq!(builder_cpus(None), 8);
    // And what the builders actually get is that answer for this host.
    let here = builder_cpus(std::thread::available_parallelism().ok().map(Into::into));
    for image in Image::ALL.into_iter().filter(|image| image.is_builder()) {
        assert_eq!(resources_for(image).1, here, "{image}");
    }
}

/// A layer is a differencing child in one disk format, and the override
/// moves a guest between hypervisors. Pointing it at a layer would have
/// Hyper-V refuse the attach with a message about a broken chain, or qcow2
/// read the file without refusing at all.
#[test]
fn the_provider_override_is_refused_for_a_layer_and_says_why() {
    let text = layer_provider_refusal(Image::WindowsBuilder, ProviderKind::Qemu);
    assert!(text.contains(PROVIDER_ENV), "{text}");
    assert!(text.contains("windows-builder"), "{text}");
    assert!(text.contains("one format per host"), "{text}");
    assert!(text.contains("desktop images can be moved"), "{text}");
}

#[test]
fn guest_paths_use_each_operating_systems_separator() {
    assert_eq!(guest_root(Target::Linux), "/var/lib/sunlit-e2e");
    assert_eq!(guest_root(Target::Windows), r"C:\sunlit-e2e");
    assert_eq!(guest_results(Target::Linux), "/var/lib/sunlit-e2e/results");
    assert_eq!(guest_results(Target::Windows), r"C:\sunlit-e2e\results");
    assert_eq!(guest_bin(Target::Linux), "/var/lib/sunlit-e2e/bin");
    assert_eq!(guest_bin(Target::Windows), r"C:\sunlit-e2e\bin");
    assert_eq!(
        guest_textures(Target::Linux),
        "/var/lib/sunlit-e2e/textures"
    );
    assert_eq!(guest_textures(Target::Windows), r"C:\sunlit-e2e\textures");
}

#[test]
fn every_guest_path_is_absolute() {
    // The same path is used twice: as an scp destination and inside a
    // script the guest runs. Those two do not share a working directory,
    // so a relative path resolves differently in each.
    assert!(guest_root(Target::Linux).starts_with('/'));
    assert!(guest_results(Target::Linux).starts_with('/'));
    assert!(guest_bin(Target::Linux).starts_with('/'));
    assert!(guest_textures(Target::Linux).starts_with('/'));
    assert!(guest_root(Target::Windows).starts_with("C:"));
    assert!(guest_results(Target::Windows).starts_with("C:"));
    assert!(guest_bin(Target::Windows).starts_with("C:"));
    assert!(guest_textures(Target::Windows).starts_with("C:"));
}

/// `session.env` has a line for a variable only when the session has it. A
/// Wayland session's names its compositor socket, which is what makes the
/// app a Wayland client there, and an X11 session's has no such line at
/// all; a blank `XDG_DATA_DIRS`, which sway would otherwise leave, makes
/// gdk-pixbuf recognize no image format in anything started from the file.
#[test]
fn the_session_marker_writes_only_the_variables_the_session_has() {
    let linux = std::fs::read_to_string(
        crate::store::repo_root().join("vm/linux/scripts/guest-contract.sh"),
    )
    .expect("the Linux guest contract script");
    let head = linux
        .find("for name in DISPLAY")
        .expect("the marker's loop over the variables");
    let rest = &linux[head..];
    let list_end = rest.find("; do").expect("the loop's list");
    let names: Vec<&str> = rest[..list_end]
        .split_whitespace()
        .skip(2)
        .filter(|word| *word != "\\")
        .collect();
    for name in [
        "WAYLAND_DISPLAY",
        "XDG_DATA_DIRS",
        "XDG_CURRENT_DESKTOP",
        "DISPLAY",
    ] {
        assert!(names.contains(&name), "{name} is not written: {names:?}");
    }
    let body_end = rest
        .find("done > \"${root}/session.env\"")
        .expect("the loop writes session.env");
    let body = &rest[list_end..body_end];
    let guarded = "  if [ -n \"${value}\" ]; then
    echo \"${name}=${value}\"
  fi";
    assert!(
        body.contains(guarded),
        "a variable is written blank: {body}"
    );
    assert!(
        !linux.contains("echo \"WAYLAND_DISPLAY="),
        "a line outside the loop writes WAYLAND_DISPLAY"
    );
}

/// The orchestrator and the scripts baked into the images have to name the
/// same directory. Nothing else connects them, so a rename on either side
/// would otherwise be found by a guest that boots and then fails to run
/// anything.
///
/// Every spelling is pinned, not one per file: the Linux root appears in
/// the `install -d` that creates the scp destinations, in the session
/// marker that writes `session.env`, and in the job runner's default, and
/// a rename that missed any one of them would still break a run.
#[test]
fn the_guest_roots_match_the_shipped_runners() {
    let repo = crate::store::repo_root();

    let linux = std::fs::read_to_string(repo.join("vm/linux/scripts/guest-contract.sh"))
        .expect("the Linux guest contract script");
    // The runner's default, the directory creation, and the session
    // marker's own copy of the path.
    for expected in [
        format!("SUNLIT_E2E_ROOT:-{GUEST_ROOT_LINUX}"),
        format!(
            "root={GUEST_ROOT_LINUX}
"
        ),
    ] {
        assert!(
            linux.contains(&expected),
            "the Linux guest contract does not contain {expected:?}"
        );
    }
    // Both scripts it writes set the root, and both must agree.
    assert_eq!(
        linux.matches(&format!("root={GUEST_ROOT_LINUX}")).count()
            + linux
                .matches(&format!("SUNLIT_E2E_ROOT:-{GUEST_ROOT_LINUX}"))
                .count(),
        3,
        "the Linux root is spelled a different number of times than expected; \
         every spelling has to be {GUEST_ROOT_LINUX}"
    );
    // Nothing may still reach for a home-relative path.
    assert!(
        !linux.contains("$HOME/sunlit-e2e"),
        "a home-relative path survives in the Linux guest contract"
    );

    let finalize = std::fs::read_to_string(repo.join("vm/linux/scripts/finalize.sh"))
        .expect("the Linux finalize script");
    assert!(
        finalize.contains(GUEST_ROOT_LINUX),
        "finalize.sh clears a different directory than the contract creates"
    );

    for name in ["run-job.cmd", "session-ready.cmd"] {
        let script = std::fs::read_to_string(repo.join("vm/windows/scripts").join(name))
            .unwrap_or_else(|e| panic!("cannot read {name}: {e}"));
        assert!(
            script.contains(&format!("set ROOT={GUEST_ROOT_WINDOWS}")),
            "{name} does not use {GUEST_ROOT_WINDOWS}"
        );
    }

    // The marker `job.rs` polls for is written by the session-ready
    // script, so the two have to agree on its name as well as its
    // directory.
    let ready = std::fs::read_to_string(repo.join("vm/windows/scripts/session-ready.cmd"))
        .expect("the Windows session marker");
    assert!(ready.contains(r"%ROOT%\ready"), "{ready}");
    assert!(
        crate::guest::job::session_ready_command(Target::Windows)
            .contains(&format!(r"{GUEST_ROOT_WINDOWS}\ready")),
        "the orchestrator polls a different marker path than the guest writes"
    );
}
