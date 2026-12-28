use super::*;
use crate::commands::bundle::fixtures::{fabricate, scratch, sources};
use crate::provider::target::Target;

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
