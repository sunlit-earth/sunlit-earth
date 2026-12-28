use super::*;

/// The archive is the whole of what reaches the guest, so what is in it and
/// what is not are both load-bearing: `textures/` is Git LFS and the build
/// does not read it, and the prefix is what keeps the extraction to one
/// directory.
#[test]
fn the_archive_is_head_without_the_textures_and_under_one_prefix() {
    let args = archive_args(Path::new("/srv/vm/run/linux-builder/dist/src.tar"));
    assert_eq!(args[0], "archive");
    assert!(args.iter().any(|a| a == "--format=tar"), "{args:?}");
    assert!(args.iter().any(|a| a == "--prefix=src/"), "{args:?}");
    assert!(args.iter().any(|a| a == "HEAD"), "{args:?}");
    assert!(args.iter().any(|a| a == ":!textures"), "{args:?}");
    assert!(args.iter().any(|a| a.starts_with("--output=")), "{args:?}");
}

/// Nothing in a job may depend on the working directory or on `PATH`: it
/// runs from a scheduled task on Windows and a detached session on Linux,
/// and neither inherits a shell anybody configured.
#[test]
fn the_build_job_names_every_tool_by_absolute_path() {
    let pinned =
        crate::guest::toolchain::parse("[toolchain]\nchannel = \"1.100.0\"\n").expect("parses");

    let linux = build_job(Target::Linux, &pinned);
    assert!(linux.contains("$HOME/.cargo/bin/cargo"), "{linux}");
    assert!(linux.contains("toolchain install 1.100.0"), "{linux}");
    assert!(
        linux.contains("build --release --locked -p sunlit-earth"),
        "{linux}"
    );
    assert!(linux.contains("CARGO_NET_RETRY"), "{linux}");
    assert!(linux.contains("readelf -d"), "{linux}");
    assert!(linux.contains("objdump -T"), "{linux}");
    assert!(linux.contains("$SUNLIT_E2E_ARTIFACTS/deps.txt"), "{linux}");
    assert!(!linux.contains("\r\n"), "a shell script with CRLF in it");

    let windows = build_job(Target::Windows, &pinned);
    assert!(
        windows.contains(r"%USERPROFILE%\.cargo\bin\cargo.exe"),
        "{windows}"
    );
    assert!(windows.contains("toolchain install 1.100.0"), "{windows}");
    assert!(
        windows.contains(&format!("set LIBCLANG_PATH={LIBCLANG_DIR}")),
        "{windows}"
    );
    assert!(windows.contains("dumpbin"), "{windows}");
    assert!(windows.contains("vswhere.exe"), "{windows}");
    // cmd.exe wants CRLF, and every line has to be able to fail the job.
    assert!(windows.contains("\r\n"), "{windows}");
    assert!(windows.contains("|| exit /b 1"), "{windows}");
    // In a batch file the loop variable is doubled, and doubled exactly: a
    // single % is read as an argument reference, and cmd refuses %%%i and
    // %%%%i outright with "cannot be processed syntactically". `contains`
    // alone cannot tell the three apart.
    assert!(windows.contains("%%i"), "{windows}");
    assert!(!windows.contains("%%%"), "{windows}");
}

/// The source tree is replaced before every build, and the build directory
/// is beside it rather than in it.
#[test]
fn the_build_directory_is_outside_the_source_tree() {
    let pinned =
        crate::guest::toolchain::parse("[toolchain]\nchannel = \"1.100.0\"\n").expect("parses");
    for target in Target::ALL {
        let job = build_job(target, &pinned);
        assert!(job.contains(GUEST_TARGET_DIR), "{target}: {job}");
        assert!(!job.contains("src/target/release"), "{target}: {job}");
        assert!(!job.contains(r"src\target\release"), "{target}: {job}");
    }
}
