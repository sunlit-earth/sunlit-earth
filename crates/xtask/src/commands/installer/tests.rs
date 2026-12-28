use super::*;
use crate::runner::CommandOutput;
use crate::runner::fake::FakeRunner;
use crate::test_support::Scratch;

fn script() -> String {
    std::fs::read_to_string(store::repo_root().join(SCRIPT)).expect("the installer script")
}

fn installed_at(dir: &str, version: &str) -> Registration {
    Registration {
        entry: Some(Entry {
            version: Some(version.to_owned()),
            location: Some(format!("{dir}\\")),
        }),
        shortcut: Some(format!("{dir}\\sunlit-earth.exe")),
    }
}

#[test]
fn the_version_comes_out_of_the_archives_name() {
    for version in ["0.6.0", "0.6.0-beta.1"] {
        let name = layout::archive_name(version, Platform::Windows, Arch::X86_64);
        assert_eq!(archive_version(&name), Some(version));
    }
    for other in [
        "sunlit-earth-0.6.0-linux-x86_64.tar.gz",
        "sunlit-earth-0.6.0-windows-aarch64.zip",
        "sunlit-earth-windows-x86_64.zip",
        "something-0.6.0-windows-x86_64.zip",
    ] {
        assert_eq!(archive_version(other), None, "{other}");
    }
}

#[test]
fn the_version_resource_has_no_suffix() {
    assert_eq!(numeric_version("0.6.0-beta.1"), "0.6.0");
    assert_eq!(numeric_version("0.6.0+build"), "0.6.0");
    assert_eq!(numeric_version("0.6.0"), "0.6.0");
}

#[test]
fn the_installers_name_does_not_match_the_archive_pattern() {
    let name = format!("{}.exe", installer_stem("0.6.0"));
    assert_eq!(name, "sunlit-earth-0.6.0-windows-x86_64-setup.exe");
    assert!(!name.ends_with("-windows-x86_64.zip"));
}

#[test]
fn a_define_is_found_by_its_whole_name() {
    let text = "#define AppNameLong \"no\"\n  #define AppName \"yes\"\n#define Flag\n";
    assert_eq!(define(text, "AppName"), Some("yes"));
    assert_eq!(define(text, "Flag"), None);
    assert_eq!(define(text, "Missing"), None);
}

#[test]
fn the_script_names_what_the_command_looks_for() {
    let places = Places::of(&script()).expect("the script's names");
    let guid = define(&script(), "AppGuid").expect("a GUID").to_owned();
    assert_eq!(guid.len(), 36, "{guid}");
    assert!(places.key.contains(&format!("{{{guid}}}_is1")));
    assert_eq!(
        define(&script(), "AppExe"),
        Some(layout::exe_name(Platform::Windows))
    );
}

#[test]
fn the_compiler_on_the_path_wins_over_its_own_folder() {
    let env = |name: &str| (name == "ProgramFiles(x86)").then(|| "C:/x86".to_owned());
    let own = Path::new("C:/x86").join(COMPILER_DIR).join(COMPILER);
    assert_eq!(find_compiler(None, env, |p| p == own), Some(own.clone()));
    assert_eq!(find_compiler(None, env, |_| false), None);
    let on_path = PathBuf::from("D:/tools/ISCC.exe");
    assert_eq!(
        find_compiler(Some(on_path.clone()), env, |_| true),
        Some(on_path)
    );
}

#[test]
fn the_compiler_gets_both_versions_and_absolute_paths() {
    let cmd = compile_command(
        Path::new("ISCC.exe"),
        Path::new("C:/repo/a.iss"),
        Path::new("C:/out dir/stage"),
        "0.6.0-beta.1",
        Path::new("C:/out dir"),
    );
    assert_eq!(
        cmd.args,
        [
            "/DAppVersion=0.6.0-beta.1",
            "/DNumericVersion=0.6.0",
            "/DSourceDir=C:/out dir/stage",
            "/OC:/out dir",
            "/Fsunlit-earth-0.6.0-beta.1-windows-x86_64-setup",
            "C:/repo/a.iss",
        ]
    );
}

#[test]
fn a_path_is_within_a_folder_only_at_a_separator() {
    let dir = Path::new(r"C:\Work\installed");
    assert!(is_within(r"c:\work\Installed\", dir));
    assert!(is_within(r"C:\Work\installed\sunlit-earth.exe", dir));
    assert!(!is_within(r"C:\Work\installed-too\sunlit-earth.exe", dir));
    assert!(!is_within(r"C:\Work", dir));
    assert!(!is_within("", dir));
}

#[test]
fn an_installed_copy_or_its_shortcut_refuses_a_verification() {
    assert_eq!(refusal(&Registration::default()), None);
    let why = refusal(&installed_at(r"C:\Users\me\app", "0.5.0")).expect("a refusal");
    assert!(
        why.contains("0.5.0") && why.contains(r"C:\Users\me\app"),
        "{why}"
    );
    let shortcut = Registration {
        entry: None,
        shortcut: Some(r"D:\mine\sunlit-earth.exe".to_owned()),
    };
    assert!(refusal(&shortcut).is_some_and(|why| why.contains(r"D:\mine")));
}

#[test]
fn a_running_copy_refuses_a_verification() {
    let check = |running: &str| {
        let runner = FakeRunner::new()
            .on(
                "ConvertTo-Json",
                CommandOutput::ok(r#"{"entry":null,"shortcut":null}"#),
            )
            .on("Get-Process", CommandOutput::ok(running));
        check_untouched(&runner, &Places::of(&script()).unwrap(), &script())
    };
    assert_eq!(check(""), Ok(()));
    assert_eq!(check("\r\n"), Ok(()));
    let why = check("D:\\apps\\sunlit-earth.exe\r\n").expect_err("a refusal");
    assert!(
        why.contains("is running") && why.contains(r"D:\apps\sunlit-earth.exe"),
        "{why}"
    );
}

/// The default VM store is inside the folder the uninstaller offers to
/// delete.
#[test]
fn the_uninstaller_keeps_the_vm_store() {
    let script = script();
    assert_eq!(define(&script, "DataFolder"), Some(store::DATA_FOLDER));
    assert_eq!(define(&script, "VmFolder"), Some(store::STORE_FOLDER));
    assert!(script.contains("CompareText(Found.Name, '{#VmFolder}') <> 0"));
}

#[test]
fn nothing_is_deleted_before_the_new_files_are_in_place() {
    let script = script();
    assert!(!script.contains("[InstallDelete]"));
    assert!(script.contains("AllowCancelDuringInstall=no"));
}

#[test]
fn only_this_install_passes_the_registration_check() {
    let dir = Path::new(r"C:\out\installed");
    let check = |found: &Registration| check_registration(found, "0.6.0", dir);
    assert_eq!(check(&installed_at(r"C:\out\installed", "0.6.0")), Ok(()));
    assert!(check(&installed_at(r"C:\out\installed", "0.5.0")).is_err());
    assert!(check(&installed_at(r"C:\other", "0.6.0")).is_err());
    assert!(check(&Registration::default()).is_err());
    let mut no_shortcut = installed_at(r"C:\out\installed", "0.6.0");
    no_shortcut.shortcut = None;
    assert!(check(&no_shortcut).is_err());
}

#[test]
fn the_installed_files_are_the_archives_and_the_uninstaller() {
    let file = |path: &str, bytes| (path.to_owned(), bytes);
    let archived = [file("sunlit-earth.exe", 10), file("textures/a.jxl", 3)];
    let mut installed = archived.to_vec();
    installed.extend(UNINSTALLER_FILES.map(|name| file(name, 1)));
    assert_eq!(check_files(&archived, &installed), Ok(()));

    assert!(check_files(&archived, &installed[1..]).is_err(), "missing");
    let mut truncated = installed.clone();
    truncated[1].1 = 2;
    assert!(check_files(&archived, &truncated).is_err(), "truncated");
    installed.push(file("stray.txt", 1));
    assert!(check_files(&archived, &installed).is_err(), "extra");
}

#[test]
fn the_query_reads_back_as_a_registration() {
    let read = |json: &str| {
        let runner = FakeRunner::new().on("ConvertTo-Json", CommandOutput::ok(json));
        Places::of(&script()).unwrap().read(&runner).unwrap()
    };
    assert_eq!(
        read(r#"{"entry":null,"shortcut":null}"#),
        Registration::default()
    );
    assert_eq!(
        read(
            r#"{"shortcut":"C:\\a\\sunlit-earth.exe","entry":{"version":"0.6.0","location":"C:\\a\\"}}"#
        ),
        installed_at(r"C:\a", "0.6.0")
    );
}

/// A verification over a scratch directory holding an install without its
/// uninstaller, which is what a setup that died halfway leaves. Answers with
/// the number of commands run beside the two queries.
fn taken_back(found: impl Fn(&Path) -> Registration) -> (Result<(), String>, usize) {
    let work = Scratch::new(&format!("installer_{:?}", std::thread::current().id()));
    let dir = work.join("installed");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("sunlit-earth.exe"), b"MZ").unwrap();

    let answer = |found: &Registration| {
        let entry = found
            .entry
            .as_ref()
            .map(|e| serde_json::json!({ "version": e.version, "location": e.location }));
        CommandOutput::ok(
            serde_json::json!({ "entry": entry, "shortcut": found.shortcut }).to_string(),
        )
    };
    let before = found(&dir);
    let foreign = refusal(&before).is_some_and(|why| why.contains("elsewhere"));
    let after = if foreign {
        before.clone()
    } else {
        Registration::default()
    };
    let runner = FakeRunner::new()
        .on_each("ConvertTo-Json", [answer(&before), answer(&after)])
        .on("Remove-Item", CommandOutput::ok(""));
    let result = Verification {
        runner: &runner,
        places: Places::of(&script()).unwrap(),
        setup: Path::new("setup.exe"),
        version: "0.6.0",
        archived: &[],
        work: work.to_path_buf(),
    }
    .take_back();
    assert!(!work.exists(), "the scratch directory goes either way");
    let removals = runner.calls.borrow().len() - 2;
    (result, removals)
}

#[test]
fn a_failed_verification_takes_its_own_entry_and_shortcut_back() {
    let (result, removals) = taken_back(|dir| installed_at(&dir.to_string_lossy(), "0.6.0"));
    assert_eq!(result, Ok(()));
    assert_eq!(removals, 2);
}

#[test]
fn a_failed_verification_leaves_another_copy_alone() {
    let (result, removals) = taken_back(|_| installed_at(r"C:\elsewhere", "0.5.0"));
    assert!(result.is_err());
    assert_eq!(removals, 0);
}
