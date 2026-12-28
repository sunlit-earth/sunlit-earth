use super::*;

#[test]
fn all_runs_both_targets_in_order() {
    assert_eq!(Which::All.targets(), vec![Target::Windows, Target::Linux]);
    assert_eq!(Which::Linux.targets(), vec![Target::Linux]);
    assert_eq!(Which::Windows.targets(), vec![Target::Windows]);
}

fn options(which: Which, keep: bool, verify: bool) -> Options {
    Options {
        which,
        keep,
        verify,
        allow_expired: false,
        allow_dirty: false,
    }
}

fn boot(target: Target, builder: bool) -> Boot {
    Boot {
        target,
        builder,
        failed: false,
    }
}

/// Decision 13's `--keep` keeps the last guest the run booted, singular,
/// and decision 16 is why it cannot be more: the next boot is refused while
/// another guest is registered, so a first target that kept its builder
/// would refuse the second target's build rather than leave two guests
/// behind.
#[test]
fn a_run_keeps_the_last_guest_it_booted_and_nothing_before_it() {
    // The four boots of `dist --keep`, in the order the run makes them.
    let all = options(Which::All, true, true);
    assert!(!keeps_guest(all, boot(Target::Windows, true)));
    assert!(!keeps_guest(all, boot(Target::Windows, false)));
    assert!(!keeps_guest(all, boot(Target::Linux, true)));
    assert!(keeps_guest(all, boot(Target::Linux, false)));

    // With no verification boot the builder is the last guest of a target,
    // and still only of the run's last target.
    let bare = options(Which::All, true, false);
    assert!(!keeps_guest(bare, boot(Target::Windows, true)));
    assert!(keeps_guest(bare, boot(Target::Linux, true)));

    // A build that failed booted nothing after itself, which makes its
    // builder the last guest of that target and of nothing else.
    let failed = |target, builder| Boot {
        target,
        builder,
        failed: true,
    };
    assert!(!keeps_guest(all, failed(Target::Windows, true)));
    assert!(keeps_guest(all, failed(Target::Linux, true)));

    // A run of one target: its only target is its last one.
    let one = options(Which::Windows, true, true);
    assert!(!keeps_guest(one, boot(Target::Windows, true)));
    assert!(keeps_guest(one, boot(Target::Windows, false)));

    // Without the flag every guest goes, whichever boot it came from.
    for which in [Which::All, Which::Windows, Which::Linux] {
        for target in Target::ALL {
            for builder in [true, false] {
                let without = options(which, false, true);
                assert!(!keeps_guest(without, boot(target, builder)));
            }
        }
    }
}

#[test]
fn the_summary_names_the_one_guest_that_was_kept() {
    let text = kept_summary(Image::Linux);
    assert!(text.contains(&Image::Linux.vm_name()), "{text}");
    assert!(text.contains("vm down linux"), "{text}");
    assert!(text.contains("--keep"), "{text}");
}

/// `vm status` counts the files in a run directory and `vm down` deletes
/// them, and neither looks a level deeper: an archive in a subdirectory of
/// one is eight megabytes that nothing accounts for and nothing removes.
#[test]
fn the_source_archive_sits_where_the_inventory_and_the_teardown_look() {
    let store = Store::new("/srv/vm");
    for target in Target::ALL {
        let builder = Image::builder(target);
        let archive = archive_path(&store, builder);
        assert_eq!(archive.parent(), Some(store.run_dir(builder).as_path()));
        assert_eq!(
            archive.file_name().and_then(|n| n.to_str()),
            Some("src.tar")
        );
    }
}

/// Untracked files are not dirt: the archive is of `HEAD`, so a file git has
/// never seen cannot reach the guest, and refusing over one would make the
/// command unusable in any working checkout.
#[test]
fn only_tracked_changes_make_a_tree_dirty() {
    assert!(!parse_dirty(""));
    assert!(!parse_dirty("\n  \n"));
    assert!(parse_dirty(" M crates/xtask/src/main.rs\n"));
    assert!(parse_dirty("A  new.rs\n"));
}

#[test]
fn the_refusal_says_what_would_be_built_and_how_to_proceed() {
    let text = dirty_refusal();
    assert!(text.contains("HEAD"), "{text}");
    assert!(text.contains("--allow-dirty"), "{text}");
}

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

#[test]
fn the_toolchain_probe_is_quiet_when_there_is_no_toolchain() {
    for target in Target::ALL {
        let probe = toolchain_probe(target);
        assert!(probe.contains(TOOLCHAIN_MARKER), "{probe}");
        assert!(probe.contains("cargo"), "{probe}");
    }
    assert!(toolchain_probe(Target::Linux).ends_with("|| true"));
    assert!(toolchain_probe(Target::Windows).starts_with("if exist "));
    assert!(missing_toolchain(Image::WindowsBuilder).contains("vm build-image windows-builder"));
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
        windows.contains(&format!(
            "set LIBCLANG_PATH={}",
            crate::commands::build_layer::LIBCLANG_DIR
        )),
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

/// Decision 32. A render that never found the textures still produces a
/// 640x360 PNG, so the verification renders the same scene twice: once
/// against a directory the job creates and leaves empty, which is the grid
/// by construction, and once with the variable unset, which is the lookup a
/// user's machine does.
#[test]
fn the_bundles_verification_renders_the_grid_and_the_bundle_and_nothing_between() {
    for target in Target::ALL {
        let bundle = Verification::Bundle {
            exe: "/b/sunlit-earth",
            empty: "/e",
        };
        let job = verify_job(target, &bundle);
        assert_eq!(job.matches("render --output").count(), 2, "{target}: {job}");
        assert!(job.contains(GRID_FILE), "{target}: {job}");
        assert!(job.contains(SMOKE_FILE), "{target}: {job}");
        assert!(job.contains("--width 640"), "{target}: {job}");
        assert!(job.contains("--height 360"), "{target}: {job}");
        // The empty directory is made by the job rather than assumed, and
        // made empty rather than found empty.
        assert!(job.contains("mkdir"), "{target}: {job}");

        // The second render must see no `SUNLIT_EARTH_TEXTURES` at all, or
        // it would be testing the variable rather than the bundle. The
        // grid render is the last place the name may appear.
        let last_set = job
            .rfind("SUNLIT_EARTH_TEXTURES")
            .expect("the grid render sets it");
        let last_render = job.rfind("render --output").expect("two renders");
        assert!(last_set < last_render, "{target}: {job}");

        // And nothing runs from inside the bundle, because a
        // working-directory-relative `textures` would answer before the
        // walk-up the bundle's layout depends on.
        let root = match target {
            Target::Windows => crate::provider::GUEST_ROOT_WINDOWS,
            Target::Linux => crate::provider::GUEST_ROOT_LINUX,
        };
        assert!(
            job.contains(&format!("cd {root}")) || job.contains(&format!("cd /d \"{root}\"")),
            "{target}: {job}"
        );
    }

    // The fallback is the plan's own verification: one render, and no
    // textures directory to name, because there are none to find.
    for target in Target::ALL {
        let loose = verify_job(
            target,
            &Verification::Loose {
                exe: "/b/sunlit-earth",
            },
        );
        assert_eq!(
            loose.matches("render --output").count(),
            1,
            "{target}: {loose}"
        );
        assert!(
            !loose.contains("SUNLIT_EARTH_TEXTURES"),
            "{target}: {loose}"
        );
        assert!(!loose.contains(GRID_FILE), "{target}: {loose}");
    }
}

/// A grid and a globe are far apart; two renders of the same globe seconds
/// apart are not. Both directions, because a floor nothing can fail is not
/// a check.
#[test]
fn the_two_renders_are_told_apart_by_how_far_they_are_from_each_other() {
    let flat = |value: u8| {
        let mut png = Vec::new();
        let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([value, value, value, 255]));
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .expect("encodes");
        png
    };
    // The alpha channel is equal in both, so a difference of `d` over three
    // channels of four is three quarters of `d`.
    let far = render_difference(&flat(0), &flat(200)).expect("both decode");
    assert!(far > TEXTURE_LOOKUP_FLOOR, "{far}");
    let near = render_difference(&flat(120), &flat(121)).expect("both decode");
    assert!(near < TEXTURE_LOOKUP_FLOOR, "{near}");
    assert!(render_difference(&flat(9), &flat(9)).expect("identical") < 1e-9);

    // Two renders of different sizes are not two renders of one scene.
    let mut wide = Vec::new();
    image::DynamicImage::ImageRgba8(image::RgbaImage::new(9, 8))
        .write_to(
            &mut std::io::Cursor::new(&mut wide),
            image::ImageFormat::Png,
        )
        .expect("encodes");
    assert!(render_difference(&flat(0), &wide).is_err());
    assert!(render_difference(b"not a png", &flat(0)).is_err());

    let refusal = grid_refusal(0.3, Path::new("/t/results"));
    assert!(refusal.contains("0.30"), "{refusal}");
    assert!(
        refusal.contains("/t/results") || refusal.contains(r"\t\results"),
        "{refusal}"
    );
    assert!(refusal.contains("resolve_textures_dir"), "{refusal}");
}

/// A `render` that failed after opening its output leaves a file behind, so
/// the check is on the header rather than on the size.
#[test]
fn a_png_is_measured_from_its_header_and_anything_else_is_refused() {
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    png.extend_from_slice(&13u32.to_be_bytes());
    png.extend_from_slice(b"IHDR");
    png.extend_from_slice(&640u32.to_be_bytes());
    png.extend_from_slice(&360u32.to_be_bytes());
    assert_eq!(png_size(&png), Some((640, 360)));

    assert_eq!(png_size(&[]), None);
    assert_eq!(png_size(b"not a png at all, but long enough to read"), None);
    let mut truncated = png.clone();
    truncated.truncate(20);
    assert_eq!(png_size(&truncated), None);
    // A file whose signature is right and whose first chunk is not IHDR is
    // not something to read a size out of.
    let mut wrong_chunk = png.clone();
    wrong_chunk[12..16].copy_from_slice(b"IDAT");
    assert_eq!(png_size(&wrong_chunk), None);
}

const READELF: &str = "Dynamic section at offset 0x2d1000 contains 27 entries:\n\
     \x20 Tag        Type                         Name/Value\n\
     \x20 0x0000000000000001 (NEEDED)             Shared library: [libfontconfig.so.1]\n\
     \x20 0x0000000000000001 (NEEDED)             Shared library: [libgcc_s.so.1]\n\
     \x20 0x0000000000000001 (NEEDED)             Shared library: [libm.so.6]\n\
     \x20 0x0000000000000001 (NEEDED)             Shared library: [libc.so.6]\n\
     \x20 0x000000000000000c (INIT)               0x1e000\n";

const OBJDUMP: &str = "DYNAMIC SYMBOL TABLE:\n\
     0000000000000000      DF *UND*  0000000000000000  GLIBC_2.2.5 memcpy\n\
     0000000000000000      DF *UND*  0000000000000000  GLIBC_2.34  pthread_create\n\
     0000000000000000      DF *UND*  0000000000000000  GLIBC_2.35  __libc_start_main\n\
     0000000000000000      DF *UND*  0000000000000000  GCC_3.0     _Unwind_Resume\n";

#[test]
fn the_linux_linkage_is_read_out_of_the_builders_own_report() {
    let deps = format!("== readelf -d\n{READELF}== objdump -T\n{OBJDUMP}");
    let linkage = check_linkage(Target::Linux, &deps).expect("the expected linkage");
    assert_eq!(linkage.glibc_floor.as_deref(), Some("2.35"));
    assert_eq!(linkage.needed.len(), 4);
    for expected in EXPECTED_NEEDED {
        assert!(linkage.needed.iter().any(|n| n == expected), "{expected}");
    }
    assert_eq!(linkage.crt_static, None);
}

#[test]
fn a_glibc_floor_above_the_builders_is_refused() {
    let deps = format!("{READELF}DYNAMIC SYMBOL TABLE:\n  GLIBC_2.38 statx\n  GLIBC_2.35 x\n");
    let err = check_linkage(Target::Linux, &deps).unwrap_err();
    assert!(err.contains("glibc 2.38"), "{err}");
    assert!(err.contains("2.35 floor"), "{err}");
}

#[test]
fn a_library_the_port_does_not_use_is_refused_by_name() {
    let deps = format!(
        "{READELF}   0x0000000000000001 (NEEDED)  Shared library: [libX11.so.6]\n\
         DYNAMIC SYMBOL TABLE:\n  GLIBC_2.35 x\n"
    );
    let err = check_linkage(Target::Linux, &deps).unwrap_err();
    assert!(err.contains("libX11.so.6"), "{err}");
}

#[test]
fn an_empty_report_is_a_builder_that_did_not_look_rather_than_a_pass() {
    for target in Target::ALL {
        let err = check_linkage(target, "nothing here\n").unwrap_err();
        assert!(err.contains("did not read the binary"), "{target}: {err}");
    }
}

const DUMPBIN: &str = "Microsoft (R) COFF/PE Dumper Version 14.44.35207.0\n\
     Copyright (C) Microsoft Corporation.  All rights reserved.\n\
     \n\
     Dump of file sunlit-earth.exe\n\
     \n\
     File Type: EXECUTABLE IMAGE\n\
     \n\
     \x20 Image has the following dependencies:\n\
     \n\
     \x20   KERNEL32.dll\n\
     \x20   ADVAPI32.dll\n\
     \x20   d3d12.dll\n\
     \n\
     \x20 Summary\n\
     \n\
     \x20     1000 .data\n";

/// The claim a Windows release binary makes is about its own imports, and it
/// cannot be checked by running it: a guest with the redistributable
/// installed runs a dynamically linked binary perfectly well.
#[test]
fn the_windows_linkage_proves_the_static_runtime_on_the_artifact() {
    let linkage = check_linkage(Target::Windows, DUMPBIN).expect("no runtime imports");
    assert_eq!(linkage.crt_static, Some(true));
    assert!(linkage.imports.iter().any(|i| i == "KERNEL32.dll"));
    assert!(!linkage.imports.iter().any(|i| i.contains("Summary")));
    assert!(linkage.glibc_floor.is_none());

    for dll in FORBIDDEN_IMPORTS {
        let with = format!("{DUMPBIN}    {dll}\n");
        let err = check_linkage(Target::Windows, &with).unwrap_err();
        assert!(err.contains(dll), "{err}");
        assert!(
            err.contains("crt-static") || err.contains("static C runtime"),
            "{err}"
        );
    }
    // Windows spells its own DLLs in whatever case it feels like.
    let shouty = DUMPBIN.replace("d3d12.dll", "VCRUNTIME140.DLL");
    assert!(check_linkage(Target::Windows, &shouty).is_err());
}

#[test]
fn a_build_record_round_trips() {
    let info = BuildInfo {
        format_version: BUILD_INFO_VERSION,
        target: Target::Linux.slug().to_owned(),
        arch: "x86_64".to_owned(),
        commit: "0123456789abcdef".to_owned(),
        describe: "v0.1.0-3-g0123456".to_owned(),
        dirty: false,
        built_utc: "2026-08-28T12:00:00Z".to_owned(),
        duration_secs: 1_234,
        channel: "1.100.0".to_owned(),
        toolchain: "rustc 1.100.0".to_owned(),
        builder: Builder::Vm(BuilderInfo {
            image: Image::LinuxBuilder.slug().to_owned(),
            template_hash: "crc32:deadbeef".to_owned(),
            built_utc: "2026-08-28T09:00:00Z".to_owned(),
            source: "ubuntu 22.04 cloud image".to_owned(),
            parent_checksum: None,
        }),
        linkage: Some(Linkage {
            needed: EXPECTED_NEEDED.iter().map(|s| (*s).to_owned()).collect(),
            glibc_floor: Some("2.35".to_owned()),
            imports: Vec::new(),
            crt_static: None,
        }),
        bundles: vec![BundleInfo {
            name: "sunlit-earth-0.1.0-linux-x86_64".to_owned(),
            archive: "sunlit-earth-0.1.0-linux-x86_64.tar.gz".to_owned(),
            entries: 17,
            texture_lookup_delta: Some(31.75),
        }],
        verified_in: Some(Image::Linux.slug().to_owned()),
        xtask_version: "0.1.0".to_owned(),
    };
    let parsed = BuildInfo::from_json(&info.to_json()).expect("round trip");
    assert_eq!(parsed, info);
    // The two facts a reader looks for first are the commit and the channel.
    let json = info.to_json();
    assert!(json.contains("\"commit\""), "{json}");
    assert!(json.contains("\"channel\": \"1.100.0\""), "{json}");
    assert!(json.contains("\"glibc_floor\": \"2.35\""), "{json}");
    // A Linux record carries no Windows fields at all rather than empty ones.
    assert!(!json.contains("crt_static"), "{json}");
    assert!(!json.contains("imports"), "{json}");
    // And the bundle section says what was written and what the two renders
    // in the desktop guest measured, which is decision 32 recorded rather
    // than claimed.
    assert!(
        json.contains("sunlit-earth-0.1.0-linux-x86_64.tar.gz"),
        "{json}"
    );
    assert!(json.contains("texture_lookup_delta"), "{json}");

    // A run with no bundle carries no bundle section at all, the way a
    // Linux record carries no Windows fields.
    let mut bare = info.clone();
    bare.bundles.clear();
    assert!(!bare.to_json().contains("bundle"), "{}", bare.to_json());

    // The two verification fields are the exception, and they are the
    // exception because the record travels inside the bundle: a reader who
    // never saw the command run has to be able to tell an unverified
    // release from one nobody wrote the field for.
    let mut unverified = info.clone();
    unverified.verified_in = None;
    if let Some(bundle) = unverified.bundles.first_mut() {
        bundle.texture_lookup_delta = None;
    }
    let json = unverified.to_json();
    assert!(json.contains("\"verified_in\": null"), "{json}");
    assert!(json.contains("\"texture_lookup_delta\": null"), "{json}");
    assert_eq!(BuildInfo::from_json(&json).expect("round trip"), unverified);

    // The other builder, which is told apart by the tag rather than by
    // which fields happen to be filled in.
    let mut hosted = info.clone();
    hosted.builder = Builder::Hosted(HostedInfo {
        runner_image: "macOS 26.0.20250901".to_owned(),
        run_id: Some("34055254636".to_owned()),
        run_url: Some(
            "https://github.com/sunlit-earth/sunlit-earth/actions/runs/34055254636".to_owned(),
        ),
    });
    hosted.linkage = None;
    let json = hosted.to_json();
    assert!(json.contains("\"kind\": \"hosted\""), "{json}");
    assert!(json.contains("34055254636"), "{json}");
    assert!(!json.contains("linkage"), "{json}");
    assert_eq!(BuildInfo::from_json(&json).expect("round trip"), hosted);
    assert!(
        info.to_json().contains("\"kind\": \"vm\""),
        "{}",
        info.to_json()
    );
}

#[test]
fn the_dist_directory_is_under_the_target_directory_and_per_platform() {
    for platform in bundle::Platform::ALL {
        let dir = dist_dir(platform);
        assert!(
            dir.ends_with(Path::new("dist").join(platform.slug())),
            "{dir:?}"
        );
    }
    let dirs: Vec<PathBuf> = bundle::Platform::ALL.into_iter().map(dist_dir).collect();
    for (index, dir) in dirs.iter().enumerate() {
        assert!(!dirs[index + 1..].contains(dir), "{dir:?} is not its own");
    }
}

#[test]
fn what_the_artifact_needs_to_run_is_stated_per_target() {
    let windows = runtime_requirements(Target::Windows);
    assert!(windows.contains("Windows 10"), "{windows}");
    assert!(windows.contains("no redistributable"), "{windows}");
    let linux = runtime_requirements(Target::Linux);
    assert!(linux.contains("2.35"), "{linux}");
    assert!(linux.contains("fontconfig"), "{linux}");
}

/// The flag on its own keeps the last guest of the run, which for a
/// verifying `dist` is the desktop image: a text offering the builder has
/// to name the command that actually leaves the builder up.
#[test]
fn the_command_that_keeps_a_builder_is_one_that_keeps_a_builder() {
    use crate::session::explain::keep_command;
    for image in Image::ALL {
        let text = keep_command(image);
        if !image.is_builder() {
            assert!(!text.contains("--no-verify"), "{text}");
            continue;
        }
        let options = Options {
            which: match image.target() {
                Target::Windows => Which::Windows,
                Target::Linux => Which::Linux,
            },
            keep: true,
            verify: !text.contains("--no-verify"),
            allow_expired: false,
            allow_dirty: false,
        };
        let boot = Boot {
            target: image.target(),
            builder: true,
            failed: false,
        };
        assert!(
            keeps_guest(options, boot),
            "`{text}` does not keep the {image} guest"
        );
    }
}
