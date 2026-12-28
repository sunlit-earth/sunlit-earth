use std::path::{Path, PathBuf};

use sunlit_earth::autostart::Autostart;
use sunlit_earth::autostart::macos::*;

const BUNDLE_EXE: &str = "/Applications/Sunlit Earth.app/Contents/MacOS/sunlit-earth";

#[test]
fn a_bundle_is_started_through_open() {
    let arguments = program_arguments(Path::new(BUNDLE_EXE)).expect("an installed bundle");
    assert_eq!(
        arguments,
        [
            "/usr/bin/open",
            "-a",
            "/Applications/Sunlit Earth.app",
            "--args",
            "--tray-start",
            "hidden"
        ]
    );
    assert_eq!(
        plist_state(&plist(&arguments)),
        Autostart::On {
            exe: PathBuf::from("/Applications/Sunlit Earth.app")
        }
    );
    assert_eq!(
        launched_path(Path::new(BUNDLE_EXE)),
        PathBuf::from("/Applications/Sunlit Earth.app"),
        "what this copy writes is what the read compares against"
    );
}

#[test]
fn a_bare_binary_is_started_directly() {
    let exe = Path::new("/opt/homebrew/bin/sunlit-earth");
    let arguments = program_arguments(exe).expect("a bare binary");
    assert_eq!(arguments, [exe.to_str().unwrap(), "--tray-start", "hidden"]);
    assert_eq!(
        plist_state(&plist(&arguments)),
        Autostart::On {
            exe: exe.to_path_buf()
        }
    );
    assert_eq!(bundle_path(exe), None);
}

#[test]
fn a_translocated_bundle_is_refused() {
    let exe = Path::new(
        "/private/var/folders/xy/T/AppTranslocation/0A1B/d/Sunlit Earth.app/Contents/MacOS/sunlit-earth",
    );
    let refusal = program_arguments(exe).expect_err("a path that changes per launch");
    assert!(refusal.contains("Applications folder"), "{refusal}");
}

#[test]
fn markup_in_a_path_is_escaped_and_reads_back() {
    let exe =
        Path::new("/Users/me/Apps & <Tools> \"x\"/Sunlit Earth.app/Contents/MacOS/sunlit-earth");
    let text = plist(&program_arguments(exe).expect("a bundle"));
    assert!(
        text.contains("/Users/me/Apps &amp; &lt;Tools&gt; &quot;x&quot;/Sunlit Earth.app"),
        "{text}"
    );
    assert!(!text.contains("& <"), "{text}");
    assert_eq!(
        plist_state(&text),
        Autostart::On {
            exe: PathBuf::from("/Users/me/Apps & <Tools> \"x\"/Sunlit Earth.app")
        }
    );
}

#[test]
fn the_plist_carries_what_launchd_needs() {
    let text = plist(&program_arguments(Path::new(BUNDLE_EXE)).expect("a bundle"));
    for needed in [
        "<key>Label</key>\n\t<string>earth.sunlit.SunlitEarth</string>",
        "<key>RunAtLoad</key>\n\t<true/>",
        "<key>LimitLoadToSessionType</key>\n\t<string>Aqua</string>",
        "<key>ProcessType</key>\n\t<string>Interactive</string>",
        "<key>AssociatedBundleIdentifiers</key>",
    ] {
        assert!(text.contains(needed), "{needed} missing:\n{text}");
    }
}
