use super::*;
use std::path::PathBuf;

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
fn a_bare_binary_beside_a_caskroom_folder_is_an_archive() {
    let exe = Path::new("/Users/me/sunlit-earth-0.6.0-macos-aarch64-terminal/sunlit-earth");
    assert_eq!(
        kind_of("macos", exe, tree(&[CASKROOMS[0]])),
        InstallKind::Archive
    );
}
