use super::*;
use crate::provider::target::Target;
use crate::test_support::Scratch;

fn sources<'a>(repo: &'a Path, exe: &'a Path, textures: &'a Path) -> Sources<'a> {
    Sources {
        repo,
        exe,
        textures,
    }
}

/// A fabricated repository with everything a bundle names in it, so the
/// layout can be assembled and archived without the real assets.
fn fabricate(dir: &Path) -> PathBuf {
    let repo = dir.join("repo");
    let _ = std::fs::remove_dir_all(&repo);
    let write = |relative: &str, body: &[u8]| {
        let path = repo.join(relative);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
        std::fs::write(&path, body).expect("write");
    };
    write(LICENSE, b"GNU GENERAL PUBLIC LICENSE\n");
    for platform in Platform::ALL {
        write(&readme_source(platform), b"Sunlit Earth\n");
    }
    write(bake_licenses::NOTICES_PATH, b"# Third-party licenses\n");
    write("assets/linux/install-user.sh", b"#!/usr/bin/env bash\n");
    write("assets/linux/sunlit-earth.desktop", b"[Desktop Entry]\n");
    write(
        &format!("assets/icon/{}.svg", bake_icon::ICON_NAME),
        b"<svg/>",
    );
    for size in bake_icon::HICOLOR_SIZES {
        let relative = bake_icon::hicolor_path(size);
        write(
            &format!(
                "{}/{}",
                bake_icon::BAKED_DIR,
                relative.to_string_lossy().replace('\\', "/")
            ),
            b"PNG",
        );
    }
    write(INFO_PLIST, real_plist().as_bytes());
    write(
        &format!("{}/{}", bake_icon::BAKED_DIR, bake_icon::ICNS_FILE),
        b"icns",
    );
    for name in artifacts::bundle_texture_files() {
        // Deliberately compressible bytes, so a writer that deflated a JXL
        // rather than storing it would be visible in the size.
        write(&format!("textures/{name}"), &vec![b'j'; 4096]);
    }
    write("bin/sunlit-earth", &vec![b'x'; 8192]);
    write("bin/sunlit-earth.exe", &vec![b'x'; 8192]);
    repo
}

/// The committed template, so a fabricated repository's plist is the one
/// the release really uses rather than a stand-in that could drift from it.
fn real_plist() -> String {
    std::fs::read_to_string(crate::store::repo_root().join(INFO_PLIST))
        .expect("the committed Info.plist template")
}

fn scratch(name: &str) -> Scratch {
    Scratch::new(&format!("bundle_{name}"))
}

/// Decision 29: named for the package version, not for `git describe`, and
/// the archive is each platform's own format.
#[test]
fn a_bundle_is_named_for_the_version_and_takes_its_targets_format() {
    assert_eq!(
        bundle_name("0.1.0", Platform::Windows, Arch::X86_64),
        "sunlit-earth-0.1.0-windows-x86_64"
    );
    assert_eq!(
        archive_name("0.1.0", Platform::Windows, Arch::X86_64),
        "sunlit-earth-0.1.0-windows-x86_64.zip"
    );
    assert_eq!(
        archive_name("0.1.0", Platform::Linux, Arch::X86_64),
        "sunlit-earth-0.1.0-linux-x86_64.tar.gz"
    );
    assert_eq!(
        archive_name("0.1.0-beta.1", Platform::Windows, Arch::X86_64),
        "sunlit-earth-0.1.0-beta.1-windows-x86_64.zip"
    );
    assert_eq!(Format::of(Platform::Windows), Format::Zip);
    assert_eq!(
        archive_name("0.1.0", Platform::Linux, Arch::Aarch64),
        "sunlit-earth-0.1.0-linux-aarch64.tar.gz"
    );
    assert_eq!(Format::of(Platform::Windows), Format::Zip);
    assert_eq!(Format::of(Platform::Linux), Format::TarGz);
    // The archive unpacks to one directory of the bundle's own name, and
    // no two builds of one release share an archive name.
    let mut names = std::collections::HashSet::new();
    for platform in Platform::ALL {
        for arch in Arch::ALL {
            let name = bundle_name("9.9.9", platform, arch);
            assert!(
                archive_name("9.9.9", platform, arch).starts_with(&name),
                "{platform} {arch}"
            );
            assert!(names.insert(archive_name("9.9.9", platform, arch)));
            if platform.packages().contains(&Package::App) {
                assert!(names.insert(app_archive_name("9.9.9", arch)));
            }
        }
    }
}

/// The version comes out of the manifest the build reads, not out of the
/// xtask binary, which may have been compiled from another tree.
#[test]
fn the_version_is_read_from_the_workspace_manifest() {
    let manifest = "[workspace]\nmembers = [\"crates/*\"]\n\
                    [workspace.package]\nversion = \"1.2.3\"\nedition = \"2024\"\n";
    assert_eq!(parse_version(manifest).as_deref(), Ok("1.2.3"));

    let err = parse_version("[workspace]\nmembers = []\n").unwrap_err();
    assert!(err.contains("[workspace.package] version"), "{err}");
    assert!(parse_version("this is not toml =").is_err());

    // And the real one, which is what a live run reads.
    let real = version(&crate::store::repo_root()).expect("the workspace version");
    let core = real.split(['-', '+']).next().unwrap_or_default();
    assert!(
        core.split('.').count() == 3
            && core
                .split('.')
                .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit())),
        "{real}"
    );
}

/// Decision 30, both halves: what every bundle carries, and the one thing
/// only the Linux bundle does.
#[test]
fn every_bundle_carries_the_textures_the_licence_and_the_third_party_notices() {
    let repo = PathBuf::from("/repo");
    let exe = PathBuf::from("/out/sunlit-earth");
    let textures = repo.join("textures");
    for platform in Platform::ALL {
        let items = layout(platform, &sources(&repo, &exe, &textures));
        let paths: Vec<&str> = items.iter().map(|i| i.path.as_str()).collect();
        assert!(paths.contains(&exe_name(platform)), "{platform}: {paths:?}");
        for name in artifacts::bundle_texture_files() {
            assert!(
                paths.contains(&format!("textures/{name}").as_str()),
                "{platform}: {paths:?}"
            );
        }
        assert!(paths.contains(&LICENSE), "{platform}: {paths:?}");
        let readme = items
            .iter()
            .find(|i| i.path == README)
            .unwrap_or_else(|| panic!("{platform} has no readme: {paths:?}"));
        assert_eq!(
            readme.source,
            Source::File(repo.join(readme_source(platform))),
            "{platform}"
        );
        assert!(
            paths.contains(&bake_licenses::NOTICES_NAME),
            "{platform}: {paths:?}"
        );
        for absent in [
            "textures/PROVENANCE.md",
            RECORD,
            "ATTRIBUTION.md",
            "assets/ATTRIBUTION.md",
        ] {
            assert!(!paths.contains(&absent), "{platform} carries {absent}");
        }
        // The binary is the one thing a tar header has to call executable.
        let exe_item = items
            .iter()
            .find(|i| i.path == exe_name(platform))
            .expect("the binary");
        assert!(exe_item.executable, "{platform}");
    }

    // The install kit is Linux only: there is nothing to install on
    // Windows, because the icon is a resource inside the exe.
    let linux = layout(Platform::Linux, &sources(&repo, &exe, &textures));
    let linux_paths: Vec<&str> = linux.iter().map(|i| i.path.as_str()).collect();
    assert!(
        linux_paths.contains(&"assets/linux/install-user.sh"),
        "{linux_paths:?}"
    );
    assert!(
        linux_paths.contains(&"assets/linux/sunlit-earth.desktop"),
        "{linux_paths:?}"
    );
    assert!(
        linux_paths.contains(&"assets/icon/sunlit-earth.svg"),
        "{linux_paths:?}"
    );
    assert_eq!(
        linux_paths
            .iter()
            .filter(|p| p.starts_with("assets/icon/baked/hicolor/"))
            .count(),
        bake_icon::HICOLOR_SIZES.len()
    );
    for bare in [Platform::Windows, Platform::MacOs] {
        let items = layout(bare, &sources(&repo, &exe, &textures));
        assert!(
            !items.iter().any(|i| i.path.starts_with("assets/")),
            "a {bare} bundle has nothing to install"
        );
    }

    // `install-user.sh` finds the entry and the icons by walking up from
    // itself, so the bundle has to keep the layout the repository gives
    // them rather than flattening it.
    assert!(
        linux_paths.contains(&"assets/linux/install-user.sh")
            && linux_paths.contains(&"assets/icon/sunlit-earth.svg"),
        "the install script's own relative paths are the layout"
    );
    // And it has to be runnable without a chmod, like the binary.
    assert!(
        linux
            .iter()
            .find(|i| i.path == "assets/linux/install-user.sh")
            .is_some_and(|i| i.executable)
    );
}

/// Every path inside a bundle uses forward slashes and stays inside it,
/// because both archive formats are written from those strings.
#[test]
fn no_bundle_path_escapes_the_bundle_or_carries_a_backslash() {
    let repo = PathBuf::from(r"C:\repo");
    let exe = PathBuf::from(r"C:\out\sunlit-earth.exe");
    let textures = repo.join("textures");
    for platform in Platform::ALL {
        for item in layout(platform, &sources(&repo, &exe, &textures)) {
            assert!(!item.path.contains('\\'), "{}", item.path);
            assert!(!item.path.starts_with('/'), "{}", item.path);
            assert!(!item.path.contains(".."), "{}", item.path);
        }
    }
}

/// Decision 31's read-back, over a fabricated tree: what the archive holds
/// is what the directory holds, and the tarball says the binary is 0755.
#[test]
fn each_archive_holds_exactly_what_was_assembled() {
    let dir = scratch("archives");
    let repo = fabricate(&dir);
    for platform in Platform::ALL {
        let exe = repo.join("bin").join(exe_name(platform));
        let items = layout(platform, &sources(&repo, &exe, &repo.join("textures")));
        let name = bundle_name("0.1.0", platform, Arch::X86_64);
        let root = assemble(&dir, &name, &items).expect("assembled");

        let assembled = walk(&root).expect("walked");
        assert_eq!(assembled.len(), items.len(), "{platform}");

        let format = Format::of(platform);
        let archive = dir.join(archive_name("0.1.0", platform, Arch::X86_64));
        let bytes = write(format, &root, &name, &items, &archive).expect("written");
        assert!(bytes > 0, "{platform}");

        let archived = read_back(format, &archive).expect("read back");
        verify(&name, &assembled, &archived).expect("the archive matches the directory");

        // Every entry is under the one top-level directory, so an unpack
        // anywhere produces one folder rather than a scattering.
        for entry in &archived {
            assert!(
                entry.path.starts_with(&format!("{name}/")),
                "{}",
                entry.path
            );
        }

        if format == Format::TarGz {
            let binary = archived
                .iter()
                .find(|e| e.path.ends_with("/sunlit-earth"))
                .expect("the binary");
            assert_eq!(binary.mode, Some(0o755), "the binary needs no chmod");
            let licence = archived
                .iter()
                .find(|e| e.path.ends_with(&format!("/{LICENSE}")))
                .expect("the licence");
            assert_eq!(licence.mode, Some(0o644));
        }
        if platform == Platform::Linux {
            let script = archived
                .iter()
                .find(|e| e.path.ends_with("/install-user.sh"))
                .expect("the install script");
            assert_eq!(script.mode, Some(0o755));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The comparison has to fail when the archive and the directory disagree,
/// or it is a check that always passes.
#[test]
fn a_truncated_or_missing_entry_fails_the_read_back() {
    let assembled = vec![("sunlit-earth".to_owned(), 10), ("LICENSE".to_owned(), 4)];
    let good = vec![
        Archived {
            path: "b/LICENSE".to_owned(),
            bytes: 4,
            mode: None,
        },
        Archived {
            path: "b/sunlit-earth".to_owned(),
            bytes: 10,
            mode: None,
        },
    ];
    // The comparison is order-independent only insofar as both sides are
    // sorted, which `walk` and `read_back` both do.
    let mut sorted = assembled.clone();
    sorted.sort();
    assert_eq!(verify("b", &sorted, &good), Ok(()));

    let missing = vec![good[0].clone()];
    let err = verify("b", &sorted, &missing).unwrap_err();
    assert!(err.contains("b/sunlit-earth"), "{err}");

    let mut truncated = good.clone();
    truncated[1].bytes = 3;
    let err = verify("b", &sorted, &truncated).unwrap_err();
    assert!(err.contains("3 bytes in the archive"), "{err}");

    let mut extra = good.clone();
    extra.push(Archived {
        path: "b/stowaway".to_owned(),
        bytes: 1,
        mode: None,
    });
    let err = verify("b", &sorted, &extra).unwrap_err();
    assert!(err.contains("b/stowaway"), "{err}");
}

/// The cube is 84 files, and a bundle one face short renders a grid: it must
/// stop at the source and again at the archive.
#[test]
fn a_bundle_one_cube_face_short_is_refused_at_the_source_and_at_the_archive() {
    let dir = scratch("one_face_short");
    let repo = fabricate(&dir);
    let exe = repo.join("bin").join("sunlit-earth.exe");
    let textures = repo.join("textures");
    let face = "day/200407/py.jxl";
    assert!(
        artifacts::cube_texture_files()
            .iter()
            .any(|name| name == face)
    );
    std::fs::remove_file(textures.join(face)).expect("remove a face");

    let items = layout(Platform::Windows, &sources(&repo, &exe, &textures));
    let name = bundle_name("0.1.0", Platform::Windows, Arch::X86_64);
    let err = assemble(&dir, &name, &items).unwrap_err();
    assert!(err.contains("py.jxl"), "{err}");

    std::fs::write(textures.join(face), vec![b'j'; 4096]).expect("restore the face");
    let root = assemble(&dir, &name, &items).expect("assembled");
    let archive = dir.join(archive_name("0.1.0", Platform::Windows, Arch::X86_64));
    write(Format::Zip, &root, &name, &items, &archive).expect("written");
    let mut read = read_back(Format::Zip, &archive).expect("read back");
    read.retain(|entry| !entry.path.ends_with(face));
    let assembled = walk(&root).expect("walk");
    let err = verify(&name, &assembled, &read).unwrap_err();
    assert!(err.contains(face), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// JXL is already compressed, so a zip that deflated it would spend time to
/// make it slightly larger. Everything else is deflated.
#[test]
fn the_already_compressed_entries_are_stored_and_the_rest_deflated() {
    assert!(stored("textures/day/200405/pz.jxl"));
    assert!(!stored("sunlit-earth.exe"));
    assert!(!stored("LICENSE"));
    assert!(!stored(
        "assets/icon/baked/hicolor/32x32/apps/sunlit-earth.png"
    ));

    let dir = scratch("methods");
    let repo = fabricate(&dir);
    let exe = repo.join("bin").join("sunlit-earth.exe");
    let items = layout(
        Platform::Windows,
        &sources(&repo, &exe, &repo.join("textures")),
    );
    let name = bundle_name("0.1.0", Platform::Windows, Arch::X86_64);
    let root = assemble(&dir, &name, &items).expect("assembled");
    let archive = dir.join(archive_name("0.1.0", Platform::Windows, Arch::X86_64));
    write(Format::Zip, &root, &name, &items, &archive).expect("written");

    let file = std::fs::File::open(&archive).expect("open");
    let mut zip = zip::ZipArchive::new(file).expect("a zip");
    let mut checked = 0;
    for index in 0..zip.len() {
        let entry = zip.by_index(index).expect("an entry");
        let name = entry.name().expect("a readable name").into_owned();
        let expected = if stored(&name) {
            zip::CompressionMethod::Stored
        } else {
            zip::CompressionMethod::Deflated
        };
        assert_eq!(entry.compression(), expected, "{name}");
        checked += 1;
    }
    assert_eq!(checked, items.len());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The closing line names the archive and what is in it, because the point
/// of a bundle is that a reader knows it is not just a binary. A bundle
/// nothing ran says that on the same line, because `--no-verify` writes an
/// archive that is in every other way the one a full run writes.
#[test]
fn the_closing_line_names_the_archive_and_whether_anything_ran_it() {
    let path = Path::new("/t/dist/linux/sunlit-earth-0.1.0-linux-x86_64.tar.gz");
    let verified = summary(path, true);
    assert!(
        verified.contains("sunlit-earth-0.1.0-linux-x86_64.tar.gz"),
        "{verified}"
    );
    assert!(verified.contains("textures"), "{verified}");
    assert!(!verified.contains("--no-verify"), "{verified}");

    let unverified = summary(path, false);
    assert!(unverified.starts_with(&verified), "{unverified}");
    assert!(unverified.contains("--no-verify"), "{unverified}");
    assert!(unverified.contains("verified_in"), "{unverified}");
}

/// The line a run without the assets prints after the verdict, instead of
/// a bundle. The verdict carries the advice where there is any, so an empty
/// file is not told to fetch from Git LFS.
#[test]
fn the_skip_says_what_is_missing_and_what_was_produced_anyway() {
    let text = skipped_note();
    assert!(!text.contains("git lfs"), "{text}");
    assert!(text.contains("grid"), "{text}");
    assert!(text.contains("loose binary"), "{text}");
}

/// The bundle's binary is the one the dist directory holds, under the same
/// name: two spellings of it would be two things to keep in step.
#[test]
fn the_bundles_binary_is_the_one_dist_names() {
    for target in Target::ALL {
        assert_eq!(
            exe_name(Platform::from(target)),
            crate::commands::dist::exe_name(target)
        );
    }
}

/// A bundle has three platforms and a guest two, and the conversion runs
/// one way only, which is what keeps `dist.rs` exhaustive without a macOS
/// arm that could never be reached.
#[test]
fn a_platform_names_itself_and_a_guest_target_becomes_one() {
    assert_eq!(Platform::Windows.slug(), "windows");
    assert_eq!(Platform::Linux.slug(), "linux");
    assert_eq!(Platform::MacOs.slug(), "macos");
    assert_eq!(Platform::MacOs.to_string(), "macos");
    for platform in Platform::ALL {
        assert_ne!(platform.slug(), "");
    }
    for target in Target::ALL {
        assert_eq!(Platform::from(target).slug(), target.slug());
    }
    // And the host is one of them, on every platform this tree builds for.
    assert!(Platform::host().is_some());
}

/// The macOS archive a tester unpacks in Terminal is a tarball, because
/// `tar` sets no quarantine attribute where a browser does, and its name
/// says that Terminal is what it is for.
#[test]
fn the_macos_bundle_is_a_tarball_named_for_the_terminal() {
    assert_eq!(Format::of(Platform::MacOs), Format::TarGz);
    assert_eq!(
        bundle_name("0.1.0-beta.4", Platform::MacOs, Arch::X86_64),
        "sunlit-earth-0.1.0-beta.4-macos-x86_64-terminal"
    );
    assert_eq!(
        archive_name("0.1.0-beta.4", Platform::MacOs, Arch::X86_64),
        "sunlit-earth-0.1.0-beta.4-macos-x86_64-terminal.tar.gz"
    );
    assert_eq!(exe_name(Platform::MacOs), "sunlit-earth");
}

/// What `--verify` reads: the archive unpacks to the one directory the
/// bundle is, with every file in it, and the tarball's mode field survives
/// the round trip on the platform that has one.
#[test]
fn an_archive_unpacks_to_the_directory_it_was_made_from() {
    let dir = scratch("unpack");
    let repo = fabricate(&dir);
    for platform in Platform::ALL {
        let exe = repo.join("bin").join(exe_name(platform));
        let items = layout(platform, &sources(&repo, &exe, &repo.join("textures")));
        let name = bundle_name("0.1.0", platform, Arch::X86_64);
        let root = assemble(&dir, &name, &items).expect("assembled");
        let format = Format::of(platform);
        let archive = dir.join(archive_name("0.1.0", platform, Arch::X86_64));
        write(format, &root, &name, &items, &archive).expect("written");

        let into = dir.join(format!("unpacked-{platform}"));
        unpack(format, &archive, &into).expect("unpacked");
        let unpacked = into.join(&name);
        assert!(unpacked.is_dir(), "{platform}: {}", unpacked.display());
        assert_eq!(
            walk(&unpacked).expect("walked"),
            walk(&root).expect("walked")
        );

        #[cfg(unix)]
        if format == Format::TarGz {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(unpacked.join(exe_name(platform)))
                .expect("the unpacked binary")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o755, "{platform}: it would not run");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The record names the runner, and the run where a workflow drove it.
#[test]
fn a_hosted_record_never_links_to_a_run_it_does_not_have() {
    let hosted = hosted_info();
    assert_ne!(hosted.runner_image, "");
    assert!(
        hosted.run_url.is_none() || hosted.run_id.is_some(),
        "{hosted:?}"
    );
}

/// The layout Apple's bundle format fixes: the executable at
/// `Contents/MacOS/`, everything it reads at `Contents/Resources/`, and the
/// plist that names them both at `Contents/`. The one that matters beyond
/// tidiness is `Contents/Resources/textures`, which is the candidate
/// `resolve_textures_dir` gained.
#[test]
fn the_app_bundle_puts_each_file_where_macos_looks_for_it() {
    let dir = scratch("app_layout");
    let repo = fabricate(&dir);
    let exe = repo.join("bin").join("sunlit-earth");
    let items =
        app_layout(&sources(&repo, &exe, &repo.join("textures")), "1.2.3").expect("the app layout");
    let paths: Vec<&str> = items.iter().map(|i| i.path.as_str()).collect();

    assert!(paths.contains(&"Contents/Info.plist"), "{paths:?}");
    assert!(paths.contains(&"Contents/MacOS/sunlit-earth"), "{paths:?}");
    assert!(
        paths.contains(&"Contents/Resources/sunlit-earth.icns"),
        "{paths:?}"
    );
    for name in artifacts::bundle_texture_files() {
        assert!(
            paths.contains(&format!("Contents/Resources/textures/{name}").as_str()),
            "{paths:?}"
        );
    }
    assert!(paths.contains(&"Contents/Resources/LICENSE"), "{paths:?}");
    assert!(
        paths.contains(&format!("Contents/Resources/{}", bake_licenses::NOTICES_NAME).as_str()),
        "{paths:?}"
    );

    // Nothing at the top of the bundle but `Contents`, which is what makes
    // it a bundle rather than a folder macOS opens.
    for item in &items {
        assert!(item.path.starts_with("Contents/"), "{}", item.path);
        assert!(!item.path.contains(".."), "{}", item.path);
    }
    // The binary is the one thing that has to stay executable.
    assert!(
        items
            .iter()
            .find(|i| i.path == "Contents/MacOS/sunlit-earth")
            .is_some_and(|i| i.executable)
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// `CFBundleShortVersionString` is what a user is shown, so a bundle whose
/// plist still said `@VERSION@` would be a release nobody could name. Both
/// keys take digits and periods only, so a prerelease goes in without its
/// suffix.
#[test]
fn the_plist_carries_the_version_and_the_identity_that_never_changes() {
    let dir = scratch("app_plist");
    let repo = fabricate(&dir);
    let exe = repo.join("bin").join("sunlit-earth");
    let items = app_layout(
        &sources(&repo, &exe, &repo.join("textures")),
        "0.1.0-beta.4",
    )
    .expect("the app layout");
    let plist = items
        .iter()
        .find(|i| i.path == "Contents/Info.plist")
        .expect("the plist");
    let Source::Made(bytes) = &plist.source else {
        panic!(
            "the plist is made, not copied: its version is not known until the manifest is read"
        );
    };
    let text = String::from_utf8(bytes.clone()).expect("the plist is text");
    assert_eq!(text.matches("<string>0.1.0</string>").count(), 2, "{text}");
    assert!(!text.contains("beta"), "{text}");
    assert!(!text.contains(VERSION_PLACEHOLDER), "{text}");

    // The real template, not the fabricated one: the identifier can never
    // change once chosen, because preferences and TCC grants key on it.
    let real = std::fs::read_to_string(crate::store::repo_root().join(INFO_PLIST))
        .expect("the committed template");
    for value in [
        "earth.sunlit.SunlitEarth",
        "sunlit-earth",
        "Sunlit Earth",
        "11.0",
        "NSHighResolutionCapable",
        VERSION_PLACEHOLDER,
    ] {
        assert!(real.contains(value), "the template has no {value}");
    }
    // The bundle starts with no Dock icon, so a hidden start at login never
    // shows one; the app gives itself the icon when its window shows.
    assert!(real.contains("<key>LSUIElement</key>\n\t<true/>"), "{real}");
    // AppKit's standard About panel, which the App menu's About opens,
    // takes its copyright line from this key.
    assert!(
        real.contains(
            "<key>NSHumanReadableCopyright</key>\n\t<string>© 2026 Sebastian Straub</string>"
        ),
        "{real}"
    );

    // A template with the placeholder taken out is a refusal, not a bundle
    // named after nothing.
    std::fs::write(repo.join(INFO_PLIST), "<plist/>").expect("write");
    let err = app_layout(&sources(&repo, &exe, &repo.join("textures")), "1.0.0").unwrap_err();
    assert!(err.contains(VERSION_PLACEHOLDER), "{err}");

    let _ = std::fs::remove_dir_all(&dir);
}

/// macOS ships two archives of one binary and the other platforms one, and
/// the two macOS names have to differ or the second would overwrite the
/// first in the release.
#[test]
fn macos_ships_two_archives_and_everyone_else_one() {
    assert_eq!(Platform::Windows.packages(), &[Package::Plain]);
    assert_eq!(Platform::Linux.packages(), &[Package::Plain]);
    assert_eq!(Platform::MacOs.packages(), &[Package::Plain, Package::App]);

    let tarball = archive_name("0.1.0", Platform::MacOs, Arch::X86_64);
    let app = app_archive_name("0.1.0", Arch::X86_64);
    assert_eq!(tarball, "sunlit-earth-0.1.0-macos-x86_64-terminal.tar.gz");
    assert_eq!(app, "sunlit-earth-0.1.0-macos-x86_64-app.zip");
    assert!(app.starts_with(&app_bundle_name("0.1.0", Arch::X86_64)));
    assert_ne!(tarball, app);
    // The `.app` is a zip whatever the platform's plain format is, because
    // `ditto` writes one.
    assert_eq!(archive_format(Platform::MacOs, Package::App), Format::Zip);
    assert_eq!(
        archive_format(Platform::MacOs, Package::Plain),
        Format::TarGz
    );
}

/// The `.app` zip unpacks to a directory with the `.app` and the readme in
/// it, and everything the `.app` holds stays inside the `.app`.
#[test]
fn the_app_zip_holds_the_app_with_the_readme_beside_it() {
    let dir = scratch("app_package");
    let repo = fabricate(&dir);
    let exe = repo.join("bin").join("sunlit-earth");
    let textures = repo.join("textures");
    let sources = sources(&repo, &exe, &textures);
    let app = app_layout(&sources, "0.1.0").expect("the app layout");
    let package = app_package_layout(&sources, "0.1.0").expect("the package layout");

    assert_eq!(package.len(), app.len() + 1);
    for item in &app {
        assert!(
            package
                .iter()
                .any(|p| p.path == format!("{APP_DIR}/{}", item.path)
                    && p.executable == item.executable),
            "{}",
            item.path
        );
    }
    assert!(
        package.iter().any(|p| p.path == README
            && p.source == Source::File(repo.join(readme_source(Platform::MacOs))))
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// Every platform has a readme in the repository, and the macOS one names
/// both of the archives it explains the choice between.
#[test]
fn every_platform_has_a_committed_readme() {
    let repo = crate::store::repo_root();
    for platform in Platform::ALL {
        let path = repo.join(readme_source(platform));
        let text =
            std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert!(
            text.contains("https://github.com/sunlit-earth/sunlit-earth"),
            "{platform}"
        );
    }
    let macos = std::fs::read_to_string(repo.join(readme_source(Platform::MacOs)))
        .expect("the macOS readme");
    for package in Platform::MacOs.packages() {
        let ending = format!(
            "{}.{}",
            package.suffix(Platform::MacOs),
            archive_format(Platform::MacOs, *package).extension()
        );
        assert!(
            macos.contains(&ending),
            "the macOS readme never names {ending}"
        );
    }
}

fn pe_header(machine: u16) -> Vec<u8> {
    let mut bytes = vec![0; 0x90];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
    bytes[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
    bytes
}

fn elf_header(machine: u16) -> Vec<u8> {
    let mut bytes = vec![0; 64];
    bytes[..4].copy_from_slice(b"\x7fELF");
    bytes[4] = 2;
    bytes[5] = 1;
    bytes[18..20].copy_from_slice(&machine.to_le_bytes());
    bytes
}

fn macho_header(cpu: u32) -> Vec<u8> {
    let mut bytes = vec![0; 32];
    bytes[..4].copy_from_slice(&0xFEED_FACFu32.to_le_bytes());
    bytes[4..8].copy_from_slice(&cpu.to_le_bytes());
    bytes
}

#[test]
fn the_platform_and_architecture_come_out_of_the_binarys_header() {
    let cases = [
        (pe_header(0x8664), Platform::Windows, Arch::X86_64),
        (pe_header(0xAA64), Platform::Windows, Arch::Aarch64),
        (elf_header(62), Platform::Linux, Arch::X86_64),
        (elf_header(183), Platform::Linux, Arch::Aarch64),
        (macho_header(0x0100_0007), Platform::MacOs, Arch::X86_64),
        (macho_header(0x0100_000C), Platform::MacOs, Arch::Aarch64),
    ];
    for (bytes, platform, arch) in cases {
        assert_eq!(Arch::of_binary(&bytes), Ok((platform, arch)));
    }
}

#[test]
fn a_binary_that_is_not_one_thin_known_architecture_is_refused() {
    let universal = 0xCAFE_BABEu32.to_be_bytes();
    assert!(
        Arch::of_binary(&universal)
            .unwrap_err()
            .contains("universal")
    );
    assert!(Arch::of_binary(&pe_header(0x014C)).is_err());
    assert!(Arch::of_binary(&elf_header(40)).is_err());
    assert!(Arch::of_binary(b"#!/bin/sh\n").is_err());
    assert!(Arch::of_binary(b"MZ").is_err());
    assert!(Arch::of_binary(&[]).is_err());
}

/// The xtask binary running this test is a real executable of this host's
/// own platform and architecture.
#[test]
fn the_running_binary_reads_as_this_host() {
    let exe = std::env::current_exe().expect("the test binary");
    let (platform, arch) = Arch::of(&exe).expect("a readable header");
    assert_eq!(Some(platform), Platform::host());
    assert_eq!(arch.slug(), std::env::consts::ARCH);
}

/// `ditto` stores extended attributes beside the files they belong to, and
/// no comparison against an assembled directory can account for them. What
/// must not happen is the filter swallowing a real file.
#[test]
fn only_the_archivers_own_metadata_is_dropped_from_the_read_back() {
    assert!(is_apple_metadata(
        "__MACOSX/Sunlit Earth.app/Contents/._Info.plist"
    ));
    assert!(is_apple_metadata("Sunlit Earth.app/Contents/._Info.plist"));
    assert!(!is_apple_metadata("Sunlit Earth.app/Contents/Info.plist"));
    assert!(!is_apple_metadata(
        "Sunlit Earth.app/Contents/MacOS/sunlit-earth"
    ));
    assert!(!is_apple_metadata("sunlit-earth-0.1.0-macos/sunlit-earth"));
    // A file whose own name merely starts with an underscore is not one.
    assert!(!is_apple_metadata(
        "Sunlit Earth.app/Contents/_CodeSignature/CodeResources"
    ));
}
