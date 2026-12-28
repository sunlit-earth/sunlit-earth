use super::*;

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
