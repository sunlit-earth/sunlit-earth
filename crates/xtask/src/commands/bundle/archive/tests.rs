use super::*;
use crate::commands::bundle::fixtures::{fabricate, scratch, sources};
use crate::commands::bundle::layout::{
    APP_DIR, LICENSE, README, app_layout, app_package_layout, archive_name, bundle_name, exe_name,
    layout, readme_source,
};
use crate::guest::artifacts;
use crate::release::platform::{Arch, Platform};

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
