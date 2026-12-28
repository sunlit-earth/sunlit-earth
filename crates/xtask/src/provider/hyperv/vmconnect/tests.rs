use super::*;
use crate::test_support::Scratch;

/// The two settings that close the connection dialog, and the shape the file
/// has to have for `vmconnect` to read it at all.
#[test]
fn the_saved_connection_settings_answer_the_dialog() {
    let text = vmconnect_settings("sunlit-e2e-windows", (1920, 1080));
    assert!(text.starts_with("<?xml version="), "{text}");
    assert!(
        text.contains("<Microsoft.Virtualization.Client.RdpOptions>"),
        "{text}"
    );
    for name in ["SavedConfigExists", "SaveButtonChecked"] {
        let setting = format!("<setting name=\"{name}\" type=\"System.Boolean\">");
        let at = text.find(&setting).expect("the setting is there");
        assert!(
            text[at..].starts_with(&format!("{setting}\n            <value>True</value>")),
            "{name} is what stops the dialog opening: {text}"
        );
    }
    assert!(text.contains("<value>1920, 1080</value>"), "{text}");
    assert!(text.contains("<value>sunlit-e2e-windows</value>"), "{text}");
    // The server named in the file is the one vmconnect is started against,
    // rather than a second spelling of the same machine.
    assert!(
        text.contains(&format!("<value>{VMCONNECT_SERVER}</value>")),
        "{text}"
    );
    // Nothing of the host's is handed to a guest that will be discarded.
    for shared in [
        "RedirectedDrives",
        "RedirectedUsbDevices",
        "RedirectedPnpDevices",
    ] {
        let setting = format!("<setting name=\"{shared}\" type=\"System.String\">");
        let at = text.find(&setting).expect("the setting is there");
        assert!(
            text[at..].starts_with(&format!("{setting}\n            <value></value>")),
            "{shared} should be empty: {text}"
        );
    }
}

/// The name is the VM's identifier in upper case, in the roaming profile:
/// all three are what `vmconnect` itself looks for.
///
/// Compared as components rather than as one string. Only a Windows host
/// ever writes this file, but the suite is compiled and run on Linux too,
/// and the separator `Path::join` puts between these five directories is the
/// host's own.
#[test]
fn the_settings_file_is_named_after_the_vm_identifier() {
    let app_data = Path::new(r"C:\Users\me\AppData\Roaming");
    let path = vmconnect_settings_path(app_data, "2333c8fa-26e0-41a5-9023-f95fffcc1c53");
    let expected = ["Microsoft", "Windows", "Hyper-V", "Client", "1.0"]
        .iter()
        .fold(PathBuf::new(), |acc, part| acc.join(part))
        .join("vmconnect.rdp.2333C8FA-26E0-41A5-9023-F95FFFCC1C53.config");
    assert_eq!(path.strip_prefix(app_data), Ok(expected.as_path()));
}

/// The predicate that decides what gets deleted out of the user's roaming
/// profile, against the neighbours it has to leave alone.
#[test]
fn only_a_settings_document_naming_our_vm_is_ours_to_delete() {
    let ours = vmconnect_settings("sunlit-e2e-windows", (1920, 1080));
    assert!(is_our_settings(
        "vmconnect.rdp.2333C8FA-26E0-41A5-9023-F95FFFCC1C53.config",
        &ours,
        "sunlit-e2e-windows"
    ));
    // The same file, asked about the other target's VM.
    assert!(!is_our_settings(
        "vmconnect.rdp.2333C8FA-26E0-41A5-9023-F95FFFCC1C53.config",
        &ours,
        "sunlit-e2e-linux"
    ));
    // Somebody else's guest, with its own settings in the same directory.
    let theirs = vmconnect_settings("dev-box", (1024, 768));
    assert!(!is_our_settings(
        "vmconnect.rdp.9E1B0A77-0000-0000-0000-000000000001.config",
        &theirs,
        "sunlit-e2e-windows"
    ));
    // vmconnect's own settings, which are not per VM and not ours.
    assert!(!looks_like_settings("vmconnect.config"));
    assert!(!is_our_settings(
        "vmconnect.config",
        &ours,
        "sunlit-e2e-windows"
    ));
    // A truncated file that never got as far as naming a VM.
    assert!(!is_our_settings(
        "vmconnect.rdp.2333C8FA-26E0-41A5-9023-F95FFFCC1C53.config",
        "<?xml version=\"1.0\"?>",
        "sunlit-e2e-windows"
    ));
}

/// What the sweep does to a real directory, on both of its call paths.
#[test]
fn the_sweep_takes_our_stale_files_and_leaves_everything_else() {
    let app_data = Scratch::new("vmconnect_settings");
    let dir = vmconnect_settings_dir(&app_data);
    std::fs::create_dir_all(&dir).expect("temp tree");

    let current = vmconnect_settings_path(&app_data, "2333c8fa-0000-0000-0000-000000000001");
    let stale = vmconnect_settings_path(&app_data, "2333c8fa-0000-0000-0000-000000000002");
    let ours = vmconnect_settings("sunlit-e2e-windows", (1920, 1080));
    std::fs::write(&current, &ours).expect("write");
    std::fs::write(&stale, &ours).expect("write");

    let foreign = vmconnect_settings_path(&app_data, "aaaaaaaa-0000-0000-0000-000000000003");
    std::fs::write(&foreign, vmconnect_settings("dev-box", (1024, 768))).expect("write");
    let unrelated = dir.join("vmconnect.config");
    std::fs::write(&unrelated, "<configuration/>").expect("write");

    // Before a console opens: the file about to be used stays.
    forget_settings(&app_data, "sunlit-e2e-windows", Some(&current));
    assert!(current.is_file(), "the file this boot wrote");
    assert!(!stale.exists(), "the file an earlier boot left");
    assert!(foreign.is_file(), "another VM's settings");
    assert!(unrelated.is_file(), "vmconnect's own settings");

    // The name is what identifies the file to keep, on a file system where
    // two spellings of it are one file.
    let lower = dir.join(
        current
            .file_name()
            .and_then(|name| name.to_str())
            .expect("a name")
            .to_lowercase(),
    );
    forget_settings(&app_data, "sunlit-e2e-windows", Some(&lower));
    assert!(current.is_file(), "the same file under another spelling");

    // And when the VM goes, there is nothing left to keep it for.
    forget_settings(&app_data, "sunlit-e2e-windows", None);
    assert!(
        !current.exists(),
        "the VM is gone, so its settings are litter"
    );
    assert!(foreign.is_file(), "another VM's settings");
    assert!(unrelated.is_file(), "vmconnect's own settings");
}
