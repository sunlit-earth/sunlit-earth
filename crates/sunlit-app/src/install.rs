//! How this copy of the app was installed, and what the update window tells
//! its user to do.
//!
//! Read from where the executable is, never from a record of the install,
//! since none of the ways of installing leaves one the app could trust.
//! A wrong answer costs little: a command where a button would have fit, or
//! the other way round, and the release notes link to the downloads either way.

use std::path::Path;

use crate::autostart;

/// How this copy got where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallKind {
    Scoop,
    /// A Homebrew formula, which is how Homebrew installs it on Linux.
    HomebrewFormula,
    /// A Homebrew cask, which is how Homebrew installs it on macOS.
    HomebrewCask,
    /// Installed by the Windows installer, `assets/windows/sunlit-earth.iss`.
    Installer,
    /// Unpacked from a release archive, or built from source.
    Archive,
}

/// The two places Homebrew keeps its casks: Apple silicon, then Intel.
const CASKROOMS: [&str; 2] = [
    "/opt/homebrew/Caskroom/sunlit-earth",
    "/usr/local/Caskroom/sunlit-earth",
];

/// What the Windows installer leaves beside the executable.
const UNINSTALLER: [&str; 2] = ["unins000.exe", "unins000.dat"];

/// How the executable at `exe` on `os` was installed, with `exists` answering
/// whether a path is there.
///
/// - Scoop keeps an app at `<root>/apps/<name>/<version>/` with its
///   `install.json` and `manifest.json` beside the executable, and `current`
///   is a junction to the newest version folder. The root can be anywhere, so
///   the word `scoop` is not looked for.
/// - A formula runs from `Cellar`, which [`autostart::linux::homebrew_alias`]
///   already recognizes.
/// - A cask puts the `.app` in Applications and keeps its own record in a
///   `Caskroom` folder.
/// - The Windows installer puts its uninstaller beside the executable.
pub fn kind_of(os: &str, exe: &Path, exists: impl Fn(&Path) -> bool) -> InstallKind {
    match os {
        "windows" if is_scoop(exe, &exists) => InstallKind::Scoop,
        "windows" if has_uninstaller(exe, &exists) => InstallKind::Installer,
        "linux" if autostart::linux::homebrew_alias(exe).is_some() => InstallKind::HomebrewFormula,
        "macos"
            if autostart::macos::bundle_path(exe).is_some()
                && CASKROOMS.iter().any(|root| exists(Path::new(root))) =>
        {
            InstallKind::HomebrewCask
        }
        _ => InstallKind::Archive,
    }
}

fn is_scoop(exe: &Path, exists: &impl Fn(&Path) -> bool) -> bool {
    let Some(version) = exe.parent() else {
        return false;
    };
    let named = |path: Option<&Path>, name: &str| {
        path.and_then(Path::file_name)
            .is_some_and(|found| found.eq_ignore_ascii_case(name))
    };
    let app = version.parent();
    exists(&version.join("install.json"))
        && exists(&version.join("manifest.json"))
        && named(app, "sunlit-earth")
        && named(app.and_then(Path::parent), "apps")
}

fn has_uninstaller(exe: &Path, exists: &impl Fn(&Path) -> bool) -> bool {
    exe.parent()
        .is_some_and(|dir| UNINSTALLER.iter().all(|name| exists(&dir.join(name))))
}

/// How the running copy was installed.
pub fn kind() -> InstallKind {
    match std::env::current_exe() {
        Ok(exe) => kind_of(std::env::consts::OS, &exe, Path::exists),
        Err(error) => {
            tracing::warn!("could not tell where the app runs from: {error}");
            InstallKind::Archive
        }
    }
}

/// Whether the running copy is inside a macOS `.app`.
pub fn bundled() -> bool {
    std::env::current_exe().is_ok_and(|exe| autostart::macos::bundle_path(&exe).is_some())
}

/// What the update window says about getting the new version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateHelp {
    /// Quit, then run `command`; `hint` is for a package manager whose own
    /// list is older than the release.
    Command {
        command: &'static str,
        hint: &'static str,
    },
    /// Download the archive or the installer, then do as `step` says.
    Archive { step: &'static str },
}

const COPY_OVER: &str = "Quit Sunlit Earth, unpack the download, and copy the files in its folder over those in the folder Sunlit Earth runs from.";

/// The update window's instructions for a copy installed as `kind` on `os`,
/// `bundled` saying whether a macOS copy is the `.app`.
pub fn update_help(kind: InstallKind, os: &str, bundled: bool) -> UpdateHelp {
    match kind {
        InstallKind::Scoop => UpdateHelp::Command {
            command: "scoop update sunlit-earth",
            hint: "If Scoop reports the old version as current, run \"scoop update\" first.",
        },
        InstallKind::HomebrewFormula => UpdateHelp::Command {
            command: "brew upgrade sunlit-earth",
            hint: "If Homebrew reports the old version as current, run \"brew update\" first.",
        },
        InstallKind::HomebrewCask => UpdateHelp::Command {
            command: "brew upgrade --cask sunlit-earth",
            hint: "If Homebrew reports the old version as current, run \"brew update\" first.",
        },
        InstallKind::Installer => UpdateHelp::Archive {
            step: "Download and run the installer. It closes Sunlit Earth and replaces this version.",
        },
        InstallKind::Archive => UpdateHelp::Archive {
            step: if os == "macos" && bundled {
                "Quit Sunlit Earth, unzip the download, and move the new Sunlit Earth.app to Applications in place of the old one."
            } else {
                COPY_OVER
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn tree(paths: &[&str]) -> impl Fn(&Path) -> bool {
        let present: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
        move |path| present.iter().any(|found| found == path)
    }

    const SCOOP_DIR: &str = "D:/tools/scoop/apps/sunlit-earth/current";

    fn scoop_tree() -> impl Fn(&Path) -> bool {
        tree(&[
            "D:/tools/scoop/apps/sunlit-earth/current/install.json",
            "D:/tools/scoop/apps/sunlit-earth/current/manifest.json",
        ])
    }

    #[test]
    fn a_scoop_tree_is_scoop_wherever_its_root_is() {
        let exe = Path::new(SCOOP_DIR).join("sunlit-earth.exe");
        assert_eq!(kind_of("windows", &exe, scoop_tree()), InstallKind::Scoop);
    }

    #[test]
    fn a_scoop_tree_without_its_two_files_is_an_archive() {
        let exe = Path::new(SCOOP_DIR).join("sunlit-earth.exe");
        assert_eq!(kind_of("windows", &exe, tree(&[])), InstallKind::Archive);
        let one = tree(&["D:/tools/scoop/apps/sunlit-earth/current/install.json"]);
        assert_eq!(kind_of("windows", &exe, one), InstallKind::Archive);
    }

    #[test]
    fn the_two_files_outside_scoops_layout_are_an_archive() {
        let exe = Path::new("D:/tools/sunlit-earth/current/sunlit-earth.exe");
        let present = tree(&[
            "D:/tools/sunlit-earth/current/install.json",
            "D:/tools/sunlit-earth/current/manifest.json",
        ]);
        assert_eq!(kind_of("windows", exe, present), InstallKind::Archive);
    }

    const INSTALL_DIR: &str = "C:/Users/me/AppData/Local/Programs/Sunlit Earth";

    #[test]
    fn a_folder_with_the_uninstaller_is_an_installed_copy() {
        let exe = Path::new(INSTALL_DIR).join("sunlit-earth.exe");
        let program = format!("{INSTALL_DIR}/unins000.exe");
        let record = format!("{INSTALL_DIR}/unins000.dat");
        let both = [program.as_str(), record.as_str()];
        assert_eq!(
            kind_of("windows", &exe, tree(&both)),
            InstallKind::Installer
        );
        assert_eq!(kind_of("linux", &exe, tree(&both)), InstallKind::Archive);
        for one in both {
            assert_eq!(kind_of("windows", &exe, tree(&[one])), InstallKind::Archive);
        }
        assert_eq!(kind_of("windows", &exe, tree(&[])), InstallKind::Archive);
    }

    #[test]
    fn a_scoop_copy_stays_scoop_beside_an_uninstaller() {
        let exe = Path::new(SCOOP_DIR).join("sunlit-earth.exe");
        let present = |path: &Path| {
            scoop_tree()(path)
                || UNINSTALLER
                    .iter()
                    .any(|name| path == Path::new(SCOOP_DIR).join(name))
        };
        assert_eq!(kind_of("windows", &exe, present), InstallKind::Scoop);
    }

    #[test]
    fn an_installed_copy_is_told_to_run_the_installer() {
        let UpdateHelp::Archive { step } = update_help(InstallKind::Installer, "windows", false)
        else {
            panic!("the installer is a download");
        };
        assert!(step.contains("run the installer"), "{step}");
        assert!(!step.contains("copy the files"), "{step}");
    }

    /// The installer's script closes the app and removes its startup entry and
    /// data folder by names it cannot import.
    #[test]
    fn the_installers_script_uses_the_apps_own_names() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/windows/sunlit-earth.iss");
        let script = std::fs::read_to_string(&path).expect("the installer's script");
        for (name, value) in [
            ("AppMutex", crate::tray::APP_INSTANCE),
            ("SessionEndClass", crate::session_end::CLASS_NAME),
            ("RunKey", autostart::windows::RUN_KEY),
            ("ApprovedKey", autostart::windows::APPROVED_KEY),
            ("RunValue", autostart::windows::VALUE_NAME),
            ("DataFolder", sunlit_core::user_state::APP_FOLDER),
        ] {
            let line = format!("#define {name} \"{value}\"");
            assert!(script.lines().any(|found| found == line), "no `{line}`");
            assert!(
                script.contains(&format!("{{#{name}}}")),
                "the script defines {name} and does not use it"
            );
        }
        let message = format!(
            "WM_ENDSESSION = ${:04X};",
            crate::session_end::WM_ENDSESSION
        );
        assert!(script.contains(&message), "no `{message}`");
    }

    #[test]
    fn a_cellar_path_is_a_formula() {
        let exe =
            Path::new("/home/linuxbrew/.linuxbrew/Cellar/sunlit-earth/0.6.0/bin/sunlit-earth");
        assert_eq!(
            kind_of("linux", exe, tree(&[])),
            InstallKind::HomebrewFormula
        );
    }

    #[test]
    fn a_bundle_with_a_caskroom_folder_is_a_cask() {
        let exe = Path::new("/Applications/Sunlit Earth.app/Contents/MacOS/sunlit-earth");
        for root in CASKROOMS {
            assert_eq!(
                kind_of("macos", exe, tree(&[root])),
                InstallKind::HomebrewCask
            );
        }
    }

    #[test]
    fn a_bundle_without_a_caskroom_folder_is_an_archive() {
        let exe = Path::new("/Applications/Sunlit Earth.app/Contents/MacOS/sunlit-earth");
        assert_eq!(kind_of("macos", exe, tree(&[])), InstallKind::Archive);
    }

    #[test]
    fn a_bare_binary_beside_a_caskroom_folder_is_an_archive() {
        let exe = Path::new("/Users/me/sunlit-earth-0.6.0-macos-aarch64-terminal/sunlit-earth");
        assert_eq!(
            kind_of("macos", exe, tree(&[CASKROOMS[0]])),
            InstallKind::Archive
        );
    }

    #[test]
    fn a_plain_folder_is_an_archive_everywhere() {
        let exe = Path::new("/home/me/sunlit-earth-0.6.0-linux-x86_64/sunlit-earth");
        for os in ["windows", "linux", "macos"] {
            assert_eq!(kind_of(os, exe, tree(&[])), InstallKind::Archive);
        }
    }

    #[test]
    fn each_package_manager_names_its_own_command_and_hint() {
        for (kind, tool, command) in [
            (InstallKind::Scoop, "scoop", "scoop update sunlit-earth"),
            (
                InstallKind::HomebrewFormula,
                "brew",
                "brew upgrade sunlit-earth",
            ),
            (
                InstallKind::HomebrewCask,
                "brew",
                "brew upgrade --cask sunlit-earth",
            ),
        ] {
            let UpdateHelp::Command {
                command: given,
                hint,
            } = update_help(kind, "any", false)
            else {
                panic!("{kind:?} has no command");
            };
            assert_eq!(given, command);
            assert!(hint.contains(&format!("\"{tool} update\"")), "{hint}");
        }
    }

    #[test]
    fn every_archive_says_to_quit_first() {
        for (os, bundled) in [
            ("windows", false),
            ("linux", false),
            ("macos", true),
            ("macos", false),
        ] {
            let UpdateHelp::Archive { step } = update_help(InstallKind::Archive, os, bundled)
            else {
                panic!("an archive has a step");
            };
            assert!(step.starts_with("Quit Sunlit Earth"), "{os}");
        }
        let UpdateHelp::Archive { step } = update_help(InstallKind::Archive, "macos", true) else {
            unreachable!()
        };
        assert!(step.contains("Sunlit Earth.app"));
    }
}
