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
    let UpdateHelp::Archive { step } = update_help(InstallKind::Installer, "windows", false) else {
        panic!("the installer is a download");
    };
    assert!(step.contains("run the installer"), "{step}");
    assert!(!step.contains("copy the files"), "{step}");
}

/// The installer's script closes the app and removes its startup entry and
/// data folder by names it cannot import.
#[test]
fn the_installers_script_uses_the_apps_own_names() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/windows/sunlit-earth.iss");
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
    let exe = Path::new("/home/linuxbrew/.linuxbrew/Cellar/sunlit-earth/0.6.0/bin/sunlit-earth");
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
        let UpdateHelp::Archive { step } = update_help(InstallKind::Archive, os, bundled) else {
            panic!("an archive has a step");
        };
        assert!(step.starts_with("Quit Sunlit Earth"), "{os}");
    }
    let UpdateHelp::Archive { step } = update_help(InstallKind::Archive, "macos", true) else {
        unreachable!()
    };
    assert!(step.contains("Sunlit Earth.app"));
}
