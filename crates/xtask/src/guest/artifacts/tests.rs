use super::*;

#[test]
fn shell_quoting_survives_an_apostrophe_in_a_path() {
    assert_eq!(
        shell_quote("/mnt/c/Users/o'brien"),
        r"'/mnt/c/Users/o'\''brien'"
    );
    assert_eq!(shell_quote("/plain"), "'/plain'");
}

#[test]
fn guest_paths_follow_each_operating_systems_separator() {
    let linux = guest_paths(Target::Linux, "sunlit-earth", "e2e-1a2b", true);
    assert_eq!(linux.app, "/var/lib/sunlit-e2e/bin/sunlit-earth");
    assert_eq!(linux.harness, "/var/lib/sunlit-e2e/bin/e2e-1a2b");
    assert_eq!(linux.fixtures, "/var/lib/sunlit-e2e/fixtures");
    assert_eq!(
        linux.textures.as_deref(),
        Some("/var/lib/sunlit-e2e/textures")
    );

    let windows = guest_paths(Target::Windows, "sunlit-earth.exe", "e2e-1a2b.exe", true);
    assert_eq!(windows.app, r"C:\sunlit-e2e\bin\sunlit-earth.exe");
    assert_eq!(windows.harness, r"C:\sunlit-e2e\bin\e2e-1a2b.exe");
    assert_eq!(windows.fixtures, r"C:\sunlit-e2e\fixtures");
    assert_eq!(windows.textures.as_deref(), Some(r"C:\sunlit-e2e\textures"));

    // Nothing staged, nothing named.
    for target in Target::ALL {
        assert_eq!(guest_paths(target, "a", "h", false).textures, None);
    }
}
