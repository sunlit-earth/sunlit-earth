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
mod tests;
