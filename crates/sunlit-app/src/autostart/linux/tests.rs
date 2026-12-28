use super::*;

#[test]
fn exec_arguments_survive_the_specifications_reading() {
    for exe in [
        "/usr/bin/sunlit-earth",
        "/opt/Sunlit Earth/sunlit-earth",
        "/home/me/$HOME/sunlit-earth",
        "/home/me/`id`/sunlit-earth",
        "/home/me/\"quoted\"/sunlit-earth",
        "/home/me/back\\slash/sunlit-earth",
        "/home/me/100%/sunlit-earth",
        "/home/me/%f %u/sunlit earth",
    ] {
        let value = exec_value(Path::new(exe));
        let mut expected = vec![exe.to_owned()];
        expected.extend(ARGS.iter().map(|arg| (*arg).to_owned()));
        assert_eq!(parse_exec(&value), expected, "Exec={value}");
        let lone_percent = value.replace("%%", "");
        assert!(
            !lone_percent.contains('%'),
            "a % that is not doubled is a field code: Exec={value}"
        );
    }
}

#[test]
fn a_plain_path_is_not_quoted() {
    assert_eq!(
        exec_value(Path::new("/usr/bin/sunlit-earth")),
        "/usr/bin/sunlit-earth --tray-start hidden"
    );
}

#[test]
fn the_parser_reads_the_specifications_examples() {
    assert_eq!(parse_exec(r#""/a b/c" d"#), ["/a b/c", "d"]);
    assert_eq!(
        parse_exec(r#""a \\\\ b \\$ c \\` d \\" e""#),
        [r#"a \ b $ c ` d " e"#],
        "a literal backslash is four in the file"
    );
    assert_eq!(
        parse_exec("a\\sb c"),
        ["a", "b", "c"],
        "an escaped space is still a space between arguments"
    );
    assert_eq!(parse_exec("x 100%%"), ["x", "100%"]);
}

#[test]
fn the_entry_written_reads_back_as_on_for_its_executable() {
    let exe = Path::new("/opt/Sunlit Earth/sunlit-earth");
    assert_eq!(
        entry_state(&entry(exe)),
        Autostart::On {
            exe: exe.to_path_buf()
        }
    );
}

#[test]
fn the_desktops_switch_offs_read_as_off() {
    let base = entry(Path::new("/usr/bin/sunlit-earth"));
    let exe = PathBuf::from("/usr/bin/sunlit-earth");
    let on = Autostart::On { exe: exe.clone() };
    let off = Autostart::TurnedOffBySystem { exe };
    assert_eq!(entry_state(&format!("{base}Hidden=true\n")), off);
    assert_eq!(entry_state(&format!("{base}Hidden=false\n")), on);
    assert_eq!(
        entry_state(&base.replace(
            "X-GNOME-Autostart-enabled=true",
            "X-GNOME-Autostart-enabled=false"
        )),
        off
    );
    assert_eq!(
        entry_state(&format!(
            "{}Hidden=true\n",
            base.replace(
                "X-GNOME-Autostart-enabled=true",
                "X-GNOME-Autostart-enabled=false"
            )
        )),
        off
    );
}

#[test]
fn an_entry_another_tool_wrote_is_read_from_its_own_group() {
    let text = "# written by a settings tool\n\
                [Desktop Entry]\n\
                Name=Sunlit Earth\n\
                Name[de]=Sonnige Erde\n\
                Exec=\"/opt/Other Copy/sunlit-earth\" --tray-start hidden\n\
                X-KDE-AutostartScript=false\n\
                \n\
                [Desktop Action Hide]\n\
                Hidden=true\n";
    assert_eq!(
        entry_state(text),
        Autostart::On {
            exe: PathBuf::from("/opt/Other Copy/sunlit-earth")
        }
    );
}

#[test]
fn a_missing_file_is_off_and_the_switch_round_trips_in_a_folder() {
    let dir = crate::test_support::ScratchDir::new("autostart_linux");
    let autostart = dir.join("autostart");
    assert_eq!(read(&autostart), Autostart::Off);

    let exe = Path::new("/opt/sunlit earth/sunlit-earth");
    enable(&autostart, exe).expect("the entry is written");
    assert_eq!(
        read(&autostart),
        Autostart::On {
            exe: exe.to_path_buf()
        }
    );

    std::fs::write(
        autostart.join(FILE_NAME),
        format!("{}Hidden=true\n", entry(exe)),
    )
    .expect("the desktop's switch-off");
    enable(&autostart, exe).expect("the entry is written again");
    assert!(read(&autostart).is_on(), "a whole write drops Hidden=true");

    disable(&autostart).expect("the entry is removed");
    assert_eq!(read(&autostart), Autostart::Off);
    disable(&autostart).expect("removing what is not there is not an error");
}

#[test]
fn the_folder_follows_xdg_config_home_when_it_is_usable() {
    let home = Path::new("/home/me");
    let config = std::env::temp_dir().join("me-config");
    assert_eq!(
        autostart_dir(config.to_str(), Some(home)),
        Some(config.join("autostart"))
    );
    for unset in [None, Some(""), Some("   "), Some("relative/config")] {
        assert_eq!(
            autostart_dir(unset, Some(home)),
            Some(PathBuf::from("/home/me/.config/autostart")),
            "{unset:?}"
        );
    }
    assert_eq!(autostart_dir(None, None), None);
}

#[test]
fn the_sessions_that_start_nothing_from_the_folder_are_recognized() {
    let exe = Path::new("/usr/bin/sunlit-earth");
    for (desktop, line) in [
        ("sway", "`exec /usr/bin/sunlit-earth --tray-start hidden`"),
        ("SWAY", "`exec /usr/bin/sunlit-earth --tray-start hidden`"),
        (
            "wlroots:sway",
            "`exec /usr/bin/sunlit-earth --tray-start hidden`",
        ),
        ("i3", "`exec /usr/bin/sunlit-earth --tray-start hidden`"),
        (
            "Hyprland",
            "`exec-once = /usr/bin/sunlit-earth --tray-start hidden`",
        ),
        (
            "hyprland",
            "`exec-once = /usr/bin/sunlit-earth --tray-start hidden`",
        ),
    ] {
        let reason = unsupported_session(Some(desktop), Some(exe))
            .unwrap_or_else(|| panic!("{desktop} starts nothing from the folder"));
        assert!(reason.contains(line), "{desktop}: {reason}");
    }
    for desktop in [Some("ubuntu:GNOME"), Some("KDE"), Some(""), None] {
        assert_eq!(unsupported_session(desktop, Some(exe)), None, "{desktop:?}");
    }
}

#[test]
fn a_path_outside_the_cellar_has_no_homebrew_alias() {
    assert_eq!(homebrew_alias(Path::new("/usr/bin/sunlit-earth")), None);
    assert_eq!(
        homebrew_alias(Path::new("/opt/Cellar/other/1.0/bin/other")),
        None
    );
    assert_eq!(
        homebrew_alias(Path::new(
            "/home/linuxbrew/.linuxbrew/Cellar/sunlit-earth/0.5.0/libexec/sunlit-earth"
        )),
        Some(PathBuf::from(
            "/home/linuxbrew/.linuxbrew/opt/sunlit-earth/bin/sunlit-earth"
        ))
    );
    let plain = Path::new("/usr/bin/sunlit-earth");
    assert_eq!(stable_path(plain), plain);
}

/// A fabricated prefix with a `Cellar` and an `opt` in a temporary folder.
struct Prefix {
    dir: crate::test_support::ScratchDir,
    exe: PathBuf,
    alias: PathBuf,
}

impl Prefix {
    fn new(case: &str) -> Self {
        let dir = crate::test_support::ScratchDir::new(case);
        let root = dir.path();
        let keg = root.join("Cellar").join("sunlit-earth").join("0.5.0");
        std::fs::create_dir_all(keg.join("libexec")).expect("keg");
        let exe = keg.join("libexec").join("sunlit-earth");
        std::fs::write(&exe, b"binary").expect("exe");
        let alias = root
            .join("opt")
            .join("sunlit-earth")
            .join("bin")
            .join("sunlit-earth");
        Self { dir, exe, alias }
    }
}

#[test]
fn the_cellar_path_stays_when_the_alias_is_missing_or_another_file() {
    let prefix = Prefix::new("homebrew_other");
    assert_eq!(stable_path(&prefix.exe), prefix.exe, "no opt at all");

    std::fs::create_dir_all(prefix.alias.parent().expect("bin")).expect("opt");
    std::fs::write(&prefix.alias, b"another binary").expect("another file");
    assert_eq!(stable_path(&prefix.exe), prefix.exe, "opt is not this file");
}

#[cfg(unix)]
#[test]
fn the_alias_is_used_when_it_resolves_to_the_same_file() {
    use std::os::unix::fs::symlink;

    let prefix = Prefix::new("homebrew_same");
    let keg = prefix.exe.parent().and_then(Path::parent).expect("keg");
    std::fs::create_dir_all(keg.join("bin")).expect("bin");
    symlink(
        "../libexec/sunlit-earth",
        keg.join("bin").join("sunlit-earth"),
    )
    .expect("bin link");
    std::fs::create_dir_all(prefix.dir.join("opt")).expect("opt");
    symlink(keg, prefix.dir.join("opt").join("sunlit-earth")).expect("opt link");

    assert_eq!(stable_path(&prefix.exe), prefix.alias);
}
