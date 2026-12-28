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
fn shell_quoting_survives_an_apostrophe_in_a_path() {
    assert_eq!(
        shell_quote("/mnt/c/Users/o'brien"),
        r"'/mnt/c/Users/o'\''brien'"
    );
    assert_eq!(shell_quote("/plain"), "'/plain'");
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

#[test]
fn guest_paths_follow_each_operating_systems_separator() {
    let linux = guest_paths(Target::Linux, "sunlit-earth", "e2e-1a2b", true);
    assert_eq!(linux.app, "/var/lib/sunlit-e2e/bin/sunlit-earth");
    assert_eq!(linux.harness, "/var/lib/sunlit-e2e/bin/e2e-1a2b");
    assert_eq!(linux.fixtures, "/var/lib/sunlit-e2e/fixtures");
    assert_eq!(
        linux.textures.as_deref(),
        Some("/var/lib/sunlit-e2e/textures")
    );

    let windows = guest_paths(Target::Windows, "sunlit-earth.exe", "e2e-1a2b.exe", true);
    assert_eq!(windows.app, r"C:\sunlit-e2e\bin\sunlit-earth.exe");
    assert_eq!(windows.harness, r"C:\sunlit-e2e\bin\e2e-1a2b.exe");
    assert_eq!(windows.fixtures, r"C:\sunlit-e2e\fixtures");
    assert_eq!(windows.textures.as_deref(), Some(r"C:\sunlit-e2e\textures"));

    // Nothing staged, nothing named.
    for target in Target::ALL {
        assert_eq!(guest_paths(target, "a", "h", false).textures, None);
    }
}

#[test]
fn a_git_lfs_pointer_is_not_mistaken_for_a_texture() {
    // All real: the sizes of the two flat assets in this repository.
    let real = [Some(285_458), Some(501_115)];
    assert_eq!(textures_verdict(real), Ok(()));

    // A pointer file is a few hundred bytes and is otherwise a file like
    // any other, so existence is not the question to ask. The Moon's
    // 285 KB clears the floor by a wide margin.
    let mut pointer = real;
    pointer[0] = Some(130);
    let err = textures_verdict(pointer).unwrap_err();
    assert!(err.contains("lroc_color_poles_1k.jxl"), "{err}");
    assert!(err.contains("git lfs pull"), "{err}");

    // Missing is reported as missing rather than as a pointer. The
    // panorama is not sampled by the render case, but a guest without it
    // draws an empty sky.
    let mut absent = real;
    absent[1] = None;
    let err = textures_verdict(absent).unwrap_err();
    assert!(err.contains("milkyway_2020_4k.jxl"), "{err}");
    assert!(!err.contains("pointer"), "{err}");

    // And empty as empty: no pointer is, and fetching from LFS would not
    // repair a copy that stopped short.
    let mut empty = real;
    empty[1] = Some(0);
    let err = textures_verdict(empty).unwrap_err();
    assert!(err.contains("milkyway_2020_4k.jxl is empty"), "{err}");
    assert!(!err.contains("git lfs pull"), "{err}");
}

/// The app decides which files it loads; the xtask decides which files the
/// guest gets. Nothing else connects the two, so a rename in the app would
/// otherwise surface as the render case sampling the procedural grid in a
/// guest that was told it had textures.
#[test]
fn the_staged_textures_are_the_ones_the_app_asks_for() {
    let startup = std::fs::read_to_string(
        store::repo_root()
            .join("crates")
            .join("sunlit-app")
            .join("src")
            .join("startup.rs"),
    )
    .expect("the app's startup.rs");
    let resolver = startup
        .split("fn resolve_textures(")
        .nth(1)
        .expect("resolve_textures is where the app names its textures");
    let body = &resolver[..resolver.find("\n}").unwrap_or(resolver.len())];
    for name in TEXTURE_FILES {
        assert!(
            body.contains(name),
            "the app no longer resolves {name}, so staging it is pointless"
        );
    }
    // Every slot, and no further one the guest would be missing.
    assert_eq!(body.matches(".jxl").count(), TEXTURE_FILES.len());
}

/// The list is the core's own, compiled from its source, and the core's
/// tests hold its resolve to the same list; these are the spellings a
/// release archive and a user's checkout have to agree on.
#[test]
fn the_cube_is_eighty_four_distinct_files() {
    let files = cube_texture_files();
    assert_eq!(files.len(), 84);
    let mut sorted = files.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), 84);
    assert_eq!(files[0], "day/200401/px.jxl");
    assert_eq!(files[6 * 9 + 3], "day/200410/ny.jxl");
    assert_eq!(files[6 * 11 + 5], "day/200412/nz.jxl");
    assert_eq!(files[6 * 12 + 2], "night/py.jxl");
    assert_eq!(files[83], "mask/nz.jxl");
    assert_eq!(bundle_texture_files().len(), 86);
}

fn cube_dir(name: &str) -> Scratch {
    let dir = Scratch::new(&format!("cube_{name}"));
    for file in cube_texture_files() {
        let path = dir.join(&file);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
        std::fs::write(path, b"jxl stand-in").expect("write");
    }
    dir
}

#[test]
fn a_complete_cube_is_accepted() {
    let dir = cube_dir("complete");
    assert_eq!(cube_verdict(&dir), Ok(()));
}

#[test]
fn a_missing_cube_face_is_named() {
    let dir = cube_dir("missing");
    std::fs::remove_file(dir.join("night/pz.jxl")).expect("remove");
    let err = cube_verdict(&dir).unwrap_err();
    assert!(err.contains("night/pz.jxl"), "{err}");
}

/// The faces are smaller than the flat maps' threshold, so a pointer has to
/// be told from a face by what it says.
#[test]
fn a_cube_face_pointer_is_not_a_face() {
    let dir = cube_dir("pointer");
    std::fs::write(
        dir.join("day/200406/ny.jxl"),
        b"version https://git-lfs.github.com/spec/v1
oid sha256:0
size 9
",
    )
    .expect("write");
    let err = cube_verdict(&dir).unwrap_err();
    assert!(
        err.contains("day/200406/ny.jxl") && err.contains("git lfs pull"),
        "{err}"
    );
}

#[test]
fn an_empty_cube_face_is_empty_rather_than_a_pointer() {
    let dir = cube_dir("empty");
    std::fs::write(dir.join("mask/px.jxl"), b"").expect("write");
    let err = cube_verdict(&dir).unwrap_err();
    assert!(err.contains("mask/px.jxl is empty"), "{err}");
    assert!(!err.contains("pointer rather"), "{err}");
    assert!(!err.contains("git lfs pull"), "{err}");
}

fn repo_with_textures(name: &str) -> Scratch {
    let repo = Scratch::new(&format!("repo_{name}"));
    let textures = repo.join("textures");
    std::fs::create_dir_all(&textures).expect("mkdir");
    for name in TEXTURE_FILES {
        let size = usize::try_from(TEXTURE_MIN_BYTES).expect("a size") + 1;
        std::fs::write(textures.join(name), vec![0_u8; size]).expect("write");
    }
    for file in cube_texture_files() {
        let path = textures.join(&file);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
        std::fs::write(path, b"jxl stand-in").expect("write");
    }
    repo
}

#[test]
fn the_textures_are_present_when_the_flat_maps_and_every_face_are() {
    let repo = repo_with_textures("present");
    assert_eq!(textures_present(&repo), Ok(repo.join("textures")));
}

#[test]
fn the_textures_are_not_present_without_a_cube_face() {
    let repo = repo_with_textures("no_face");
    std::fs::remove_file(repo.join("textures/day/200406/ny.jxl")).expect("remove");
    let err = textures_present(&repo).unwrap_err();
    assert!(err.contains("day/200406/ny.jxl"), "{err}");
}
