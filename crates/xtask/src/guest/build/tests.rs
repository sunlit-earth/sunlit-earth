use super::*;
use crate::runner::CommandOutput;
use crate::runner::fake::FakeRunner;
use crate::store::manifest::{ImageRecord, Manifest, ParentRecord};
use crate::test_support::Scratch;

/// The automatic stop at the end of a build is the one nobody watches, and
/// it is where a killed builder used to look exactly like a clean one. Both
/// lines promise the build directory is still there, because it is; only one
/// of them promises the next build starts by compiling.
#[test]
fn the_line_that_puts_a_builder_away_says_whether_it_was_killed() {
    let clean = left_stopped_line(
        "sunlit-e2e-windows-builder",
        crate::provider::Stopped::ShutDown,
    );
    assert!(
        clean.contains("is stopped with its build directory"),
        "{clean}"
    );
    assert!(!clean.contains("repair"), "{clean}");

    let killed = left_stopped_line(
        "sunlit-e2e-windows-builder",
        crate::provider::Stopped::Killed,
    );
    assert!(killed.contains("was killed"), "{killed}");
    assert!(killed.contains("repairs the filesystem"), "{killed}");
    assert!(killed.contains("build directory"), "{killed}");
}

#[test]
fn the_guest_build_shows_its_progress_while_its_json_is_captured() {
    // A cold build is minutes long. Capturing both streams made `vm up`
    // look like it had hung, which is what it was reported as.
    let native = Cmd::new("cargo").args(build_args()).show_stderr();
    assert!(native.inherit_stderr);
    assert!(
        wsl_build_command(crate::host::facts::WSL_DISTRO, "/mnt/c/x")
            .show_stderr()
            .inherit_stderr
    );
    // The JSON has to keep coming back on stdout, or nothing downstream
    // knows which files were built.
    assert!(
        build_args().contains(&"--message-format=json".to_owned()),
        "{:?}",
        build_args()
    );
}

/// Each cell of the matrix compiles on the operating system its binaries
/// are for, and two of the four reach it through something other than this
/// host's own cargo.
#[test]
fn every_host_and_target_pair_names_what_compiles_it() {
    assert_eq!(
        builder_for(HostOs::Linux, Target::Linux),
        Ok(Builder::Native)
    );
    assert_eq!(
        builder_for(HostOs::Windows, Target::Windows),
        Ok(Builder::Native)
    );
    assert_eq!(
        builder_for(HostOs::Windows, Target::Linux),
        Ok(Builder::Wsl)
    );
    assert_eq!(
        builder_for(HostOs::Linux, Target::Windows),
        Ok(Builder::Guest(Image::WindowsBuilder))
    );
    assert!(builder_for(HostOs::Other, Target::Linux).is_err());
}

/// The one thing that can be absent is a builder image, and the refusal is
/// read by a caller deciding whether to boot a guest with nothing in it, so
/// it has to say which image and how to make it.
#[test]
fn a_builder_guest_that_has_not_been_built_is_named_along_with_the_command() {
    let dir = Scratch::new("no_builder_image");
    let store = Store::new(&dir);
    let err = usable_builder(&store, HostOs::Linux, Target::Windows, false).unwrap_err();
    assert!(err.contains("windows-builder"), "{err}");
    assert!(
        err.contains("cargo xtask vm build-image windows-builder"),
        "{err}"
    );
    // The cells that need no image are unaffected by what the store holds.
    assert_eq!(
        usable_builder(&store, HostOs::Linux, Target::Linux, false),
        Ok(Builder::Native)
    );
    assert_eq!(
        usable_builder(&store, HostOs::Windows, Target::Linux, false),
        Ok(Builder::Wsl)
    );
}

/// A store holding a Windows image and its builder layer, both far past the
/// evaluation period.
fn expired_store(root: &Path) -> Store {
    let store = Store::new(root);
    let records = |image: Image| -> Vec<ImageRecord> {
        [store.qcow2(image), store.vhdx(image)]
            .iter()
            .map(|disk| {
                std::fs::create_dir_all(disk.parent().expect("a parent")).expect("mkdir");
                std::fs::write(disk, b"disk").expect("write");
                ImageRecord {
                    file: file_name(disk),
                    bytes: 4,
                    checksum: "crc32:12345678".to_owned(),
                }
            })
            .collect()
    };
    let manifest = |image: Image, records: Vec<ImageRecord>| {
        Manifest::new(
            image,
            "crc32:aaaa1111".to_owned(),
            0,
            String::new(),
            String::new(),
            records,
        )
    };
    let base = records(Image::Windows);
    let parent = ParentRecord {
        image: Image::Windows.slug().to_owned(),
        file: base[0].file.clone(),
        checksum: base[0].checksum.clone(),
        built_unix: 0,
    };
    let layer = manifest(Image::WindowsBuilder, records(Image::WindowsBuilder));
    for (image, manifest) in [
        (Image::Windows, manifest(Image::Windows, base)),
        (Image::WindowsBuilder, layer.with_parent(parent)),
    ] {
        std::fs::write(store.manifest(image), manifest.to_json()).expect("write");
    }
    store
}

/// An expired builder is refused unless the person said it may be used, both
/// where a host is asked what compiles for it and where the guest boots.
#[test]
fn an_expired_builder_is_used_only_when_that_was_allowed() {
    let dir = Scratch::new("expired_builder");
    let store = expired_store(&dir);

    let refused = usable_builder(&store, HostOs::Linux, Target::Windows, false).unwrap_err();
    assert!(refused.contains("--allow-expired-image"), "{refused}");
    assert_eq!(
        usable_builder(&store, HostOs::Linux, Target::Windows, true),
        Ok(Builder::Guest(Image::WindowsBuilder))
    );

    // The runner answers nothing, so the boot fails either way. What
    // differs is whether it got past the image.
    let boot = |allow_expired| {
        builder_session(
            &FakeRunner::new(),
            &store,
            Image::WindowsBuilder,
            allow_expired,
        )
        .err()
        .expect("nothing boots here")
    };
    assert!(boot(false).contains("--allow-expired-image"));
    let past = boot(true);
    assert!(!past.contains("expired"), "{past}");
}

/// What cargo prints as JSON when a crate does not compile.
const BROKEN_BUILD: &str = concat!(
    r#"{"reason":"compiler-message","message":{"level":"error","rendered":"error[E0308]: mismatched types"}}"#,
    "\n",
    r#"{"reason":"build-finished","success":false}"#,
);

#[test]
fn a_failed_native_build_reports_what_the_compiler_said() {
    let runner = FakeRunner::new().on(
        "cargo",
        CommandOutput {
            code: Some(101),
            stdout: BROKEN_BUILD.to_owned(),
            stderr: String::new(),
        },
    );
    let err = build_natively(&runner, Path::new("/repo")).unwrap_err();
    assert!(err.contains("1 diagnostic the compiler reported"), "{err}");
}

/// The guest's build writes its JSON to a file, so the console output that
/// was followed during the build never held the errors.
#[test]
fn a_failed_build_in_a_builder_guest_reports_what_the_compiler_said() {
    let results = Scratch::new("guest_build_failure");
    let failure = || guest_build_failure(Image::WindowsBuilder, 1, &results);

    // A job that stopped before cargo ran wrote no JSON, and its reason is
    // in the output.
    let early = failure();
    assert!(early.contains("the output above says why"), "{early}");

    std::fs::create_dir_all(results.join("artifacts")).expect("mkdir");
    std::fs::write(results.join("artifacts").join(CARGO_JSON), BROKEN_BUILD).expect("write");
    let err = failure();
    assert!(err.contains("exited 1"), "{err}");
    assert!(err.contains("1 diagnostic the compiler reported"), "{err}");
    assert!(err.contains(&results.display().to_string()), "{err}");
}

/// Decision 6, as the three cases a build can find and the two things it
/// does afterwards. The case that matters most is the middle one: a crashed
/// guest is registered and not running exactly like a stopped one, and
/// resuming it would compile in a guest whose disk nothing vouches for.
#[test]
fn a_build_reuses_a_builder_it_finds_and_leaves_it_the_way_it_found_it() {
    use crate::store::state::{RunState, StartReason};

    let record = |stopped: bool| {
        let mut state = RunState::new(
            Image::WindowsBuilder,
            crate::provider::target::ProviderKind::Qemu,
            std::path::PathBuf::from("/srv/vm/run/windows-builder/overlay.qcow2"),
            StartReason::Suite,
            0,
        );
        state.stopped = stopped;
        state
    };

    assert_eq!(found_from(Some(&record(false)), true), Found::Running);
    assert_eq!(found_from(Some(&record(true)), false), Found::Stopped);
    // A crash, which is the one that must not be resumed.
    assert_eq!(found_from(Some(&record(false)), false), Found::Absent);
    assert_eq!(found_from(None, false), Found::Absent);
    // A record that says stopped and a guest that is up: the guest wins,
    // because a stop that failed after writing the record leaves this shape.
    assert_eq!(found_from(Some(&record(true)), true), Found::Running);

    // Nothing starts running behind a person's back, and nothing throws
    // away ten minutes of compile either.
    assert!(!stop_after_build(Found::Running));
    assert!(stop_after_build(Found::Stopped));
    assert!(stop_after_build(Found::Absent));
}

/// What the guest compiles is the tree as it stands, which is the whole
/// difference from `dist`: a release bundle is a commit and a staged binary
/// is what is being edited.
#[test]
fn the_builder_guest_is_sent_the_working_tree_and_not_head() {
    let script = worktree_archive_script(Path::new("/srv/vm/run/windows-builder/src.tar"));
    assert!(script.contains("git ls-files"), "{script}");
    assert!(script.contains("--others --exclude-standard"), "{script}");
    assert!(!script.contains("HEAD"), "{script}");
    // Under the prefix the job extracts, and without the LFS textures.
    assert!(script.contains("'s,^,src/,'"), "{script}");
    assert!(script.contains("':!textures'"), "{script}");
}

/// A Linux host asking `Path::file_name` about a Windows path gets the whole
/// path back, and the binaries staged under that name would be garbage.
#[test]
fn a_guest_path_is_split_on_the_guests_own_separator() {
    assert_eq!(
        guest_leaf(r"C:\sunlit-e2e\cargo-target\debug\sunlit-earth.exe"),
        "sunlit-earth.exe"
    );
    assert_eq!(
        guest_leaf(r"C:\sunlit-e2e\cargo-target\debug\deps\e2e-9f1c2b3a4d5e6f70.exe"),
        "e2e-9f1c2b3a4d5e6f70.exe"
    );
    // A Linux guest's own paths go through the same function.
    assert_eq!(
        guest_leaf("/home/tester/sunlit-target/debug/e2e-1a2b"),
        "e2e-1a2b"
    );
    assert_eq!(guest_leaf("bare.exe"), "bare.exe");
}

/// The job is the same cargo invocation the host would run, with the JSON
/// kept: the harness carries a hash in its name that only cargo knows, so
/// the host reads that file to learn what to bring back.
#[test]
fn the_guest_build_job_keeps_cargos_json_where_the_results_come_from() {
    let job = guest_build_job("1.100.0");
    for arg in build_args() {
        assert!(job.contains(&arg), "{arg} missing from {job}");
    }
    assert!(
        job.contains(&format!("%SUNLIT_E2E_ARTIFACTS%\\{CARGO_JSON}")),
        "{job}"
    );
    assert!(job.contains("toolchain install 1.100.0"), "{job}");
    assert!(job.contains("+1.100.0"), "{job}");
    // cmd.exe wants CRLF, and the job runner writes the script verbatim.
    assert!(job.contains("\r\n"), "{job}");
    assert!(!job.contains("--release"), "{job}");
    // The archive's modification times are kept: `-m` would stamp every
    // source file with the extraction time, and cargo rebuilds this
    // workspace's crates from mtimes.
    assert!(job.contains("tar.exe -xf "), "{job}");
    assert!(!job.contains("-xmf"), "{job}");
}

#[test]
fn the_build_never_runs_the_tests_and_pins_the_lockfile() {
    let args = build_args();
    assert!(args.contains(&"--no-run".to_owned()), "{args:?}");
    assert!(args.contains(&"--locked".to_owned()), "{args:?}");
    assert!(
        args.contains(&"--message-format=json".to_owned()),
        "{args:?}"
    );
    assert!(args.contains(&"e2e".to_owned()), "{args:?}");
}

#[test]
fn the_wsl_build_keeps_its_target_directory_out_of_the_windows_one() {
    let cmd = wsl_build_command("Ubuntu-22.04", "/mnt/c/work/sunlit-earth");
    let script = cmd.args.last().expect("the script");
    assert!(
        script.contains("CARGO_TARGET_DIR=$HOME/sunlit-target"),
        "{script}"
    );
    assert!(script.contains("cd '/mnt/c/work/sunlit-earth'"), "{script}");
    assert!(script.contains("--no-run"), "{script}");
    assert!(cmd.args.contains(&"Ubuntu-22.04".to_owned()));
}

#[test]
fn wslpath_is_asked_rather_than_the_translation_guessed() {
    let cmd = wslpath_command("Ubuntu-22.04", "-u", r"C:\work");
    assert_eq!(cmd.program, "wsl.exe");
    assert!(cmd.args.contains(&"wslpath".to_owned()));
}

#[test]
fn a_windows_path_reaches_wsl_with_its_separators_intact() {
    // wsl.exe eats single backslashes on the way in, so the path is
    // converted rather than passed through and hoped for.
    assert_eq!(wsl_arg(r"C:\Workspace\rustrover"), "C:/Workspace/rustrover");
    assert_eq!(wsl_arg("/already/unix"), "/already/unix");
    assert_eq!(
        wslpath_command("Ubuntu-22.04", "-u", r"C:\work\sunlit")
            .args
            .last()
            .map(String::as_str),
        Some("C:/work/sunlit")
    );
}

#[test]
fn selecting_needs_both_the_app_and_the_harness() {
    let artifacts = cargo_json::parse_artifacts(concat!(
        r#"{"reason":"compiler-artifact","target":{"kind":["bin"],"name":"sunlit-earth"},"profile":{"test":false},"executable":"/t/sunlit-earth"}"#,
        "\n",
        r#"{"reason":"compiler-artifact","target":{"kind":["test"],"name":"e2e"},"profile":{"test":true},"executable":"/t/deps/e2e-1"}"#,
    ));
    let (app, harness) = select(&artifacts).expect("both");
    assert_eq!(app, PathBuf::from("/t/sunlit-earth"));
    assert_eq!(harness, PathBuf::from("/t/deps/e2e-1"));

    let only_app = &artifacts[..1];
    assert!(select(only_app).unwrap_err().contains("e2e test harness"));
}
