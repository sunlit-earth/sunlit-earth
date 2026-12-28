use super::*;
use crate::test_support::ScratchDir;

const UNCLAIMED: &str = "has not claimed user state";

#[test]
#[should_panic(expected = "has not claimed user state")]
fn the_data_folder_is_refused_unclaimed() {
    let _ = data_dir();
}

#[test]
#[should_panic(expected = "has not claimed user state")]
fn the_config_file_is_refused_unclaimed() {
    let _ = config_file();
}

#[test]
#[should_panic(expected = "has not claimed user state")]
fn the_cache_folder_is_refused_unclaimed() {
    let _ = cache_dir();
}

#[test]
#[should_panic(expected = "has not claimed user state")]
fn the_metrics_folder_is_refused_unclaimed() {
    let _ = metrics_dir();
}

#[test]
#[should_panic(expected = "has not claimed user state")]
fn the_pictures_folder_is_refused_unclaimed() {
    let _ = pictures_dir();
}

#[test]
#[should_panic(expected = "the startup entry belongs to the user")]
fn state_that_is_not_a_path_is_refused_unclaimed() {
    require("the startup entry");
}

#[test]
#[should_panic(expected = "the desktop wallpaper belongs to the user")]
fn state_that_is_not_a_path_is_refused_under_a_scratch_folder() {
    let scratch = ScratchDir::new("user_state_require");
    let _guard = scratch_for_this_thread(scratch.path());
    require("the desktop wallpaper");
}

#[test]
fn every_location_resolves_under_the_scratch_folder() {
    let scratch = ScratchDir::new("user_state_scratch");
    let _guard = scratch_for_this_thread(scratch.path());
    let root = scratch.path();
    assert_eq!(data_dir().as_deref(), Some(root));
    assert_eq!(config_file(), Some(root.join(CONFIG_FILE_NAME)));
    assert_eq!(cache_dir().as_deref(), Some(root));
    assert_eq!(metrics_dir().as_deref(), Some(root));
    assert_eq!(pictures_dir().as_deref(), Some(root));
}

#[test]
fn a_scratch_folder_reads_no_override() {
    let root = Path::new("/scratch");
    let scratch = Sources::scratch(root);
    assert!(scratch.config_file.is_none() && scratch.cache_dir.is_none());
    assert!(scratch.metrics_dir.is_none() && scratch.local_data.is_none());
    assert!(scratch.pictures.is_none());
    assert_eq!(scratch.data_dir().as_deref(), Some(root));
}

#[test]
fn the_scratch_folder_belongs_to_one_thread() {
    let scratch = ScratchDir::new("user_state_thread");
    let _guard = scratch_for_this_thread(scratch.path());
    let other = std::thread::spawn(|| std::panic::catch_unwind(data_dir))
        .join()
        .expect("the thread itself ends");
    let message = other.expect_err("another thread resolved without a claim");
    let message = message
        .downcast_ref::<String>()
        .expect("a formatted panic message");
    assert!(message.contains(UNCLAIMED), "{message}");
}

#[test]
fn dropping_a_guard_restores_the_one_before() {
    let outer = ScratchDir::new("user_state_outer");
    let inner = ScratchDir::new("user_state_inner");
    let _outer = scratch_for_this_thread(outer.path());
    {
        let _inner = scratch_for_this_thread(inner.path());
        assert_eq!(data_dir().as_deref(), Some(inner.path()));
    }
    assert_eq!(data_dir().as_deref(), Some(outer.path()));
}

#[test]
fn the_data_folder_is_the_app_folder_under_local_data() {
    let sources = Sources {
        local_data: Some(PathBuf::from("/local")),
        ..Sources::default()
    };
    let data = Path::new("/local").join(APP_FOLDER);
    assert_eq!(sources.data_dir().as_deref(), Some(data.as_path()));
    assert_eq!(sources.config_file(), Some(data.join(CONFIG_FILE_NAME)));
    assert_eq!(sources.cache_dir().as_deref(), Some(data.as_path()));
    assert_eq!(sources.metrics_dir().as_deref(), Some(data.as_path()));
}

#[test]
fn the_data_override_moves_everything_without_its_own() {
    let sources = Sources {
        data_dir: Some(PathBuf::from("/moved")),
        local_data: Some(PathBuf::from("/local")),
        ..Sources::default()
    };
    let moved = Path::new("/moved");
    assert_eq!(sources.data_dir().as_deref(), Some(moved));
    assert_eq!(sources.config_file(), Some(moved.join(CONFIG_FILE_NAME)));
    assert_eq!(sources.cache_dir().as_deref(), Some(moved));
    assert_eq!(sources.metrics_dir().as_deref(), Some(moved));
}

#[test]
fn each_override_wins_for_its_own_location() {
    let sources = Sources {
        data_dir: Some(PathBuf::from("/moved")),
        config_file: Some(PathBuf::from("/elsewhere/custom.toml")),
        cache_dir: Some(PathBuf::from("/cache")),
        metrics_dir: Some(PathBuf::from("/metrics")),
        local_data: Some(PathBuf::from("/local")),
        ..Sources::default()
    };
    assert_eq!(
        sources.config_file().as_deref(),
        Some(Path::new("/elsewhere/custom.toml"))
    );
    assert_eq!(sources.cache_dir().as_deref(), Some(Path::new("/cache")));
    assert_eq!(
        sources.metrics_dir().as_deref(),
        Some(Path::new("/metrics"))
    );
    assert_eq!(sources.data_dir().as_deref(), Some(Path::new("/moved")));
}

#[test]
fn no_local_data_directory_leaves_only_the_overrides() {
    let sources = Sources::default();
    assert_eq!(sources.data_dir(), None);
    assert_eq!(sources.config_file(), None);
    assert_eq!(sources.cache_dir(), None);
    let sources = Sources {
        config_file: Some(PathBuf::from("/custom.toml")),
        ..Sources::default()
    };
    assert_eq!(
        sources.config_file().as_deref(),
        Some(Path::new("/custom.toml"))
    );
}

#[test]
fn pictures_fall_back_to_home_where_the_folder_is_missing() {
    let scratch = ScratchDir::new("user_state_pictures");
    let pictures = scratch.join("Pictures");
    let sources = Sources {
        pictures: Some(pictures.clone()),
        home: Some(scratch.path().to_path_buf()),
        ..Sources::default()
    };
    assert_eq!(sources.pictures_dir().as_deref(), Some(scratch.path()));
    std::fs::create_dir(&pictures).expect("create the pictures folder");
    assert_eq!(sources.pictures_dir(), Some(pictures));
    assert_eq!(Sources::default().pictures_dir(), None);
}

/// What reaches the user's state other than through this module.
const TOKENS: [&str; 8] = [
    "dirs::",
    "env::home_dir",
    "\"HOME\"",
    "\"XDG_CONFIG_HOME\"",
    "\"APPDATA\"",
    "\"LOCALAPPDATA\"",
    "\"USERPROFILE\"",
    "HKEY_CURRENT_USER",
];

/// The files that may name a token, and why.
const ALLOWED: [(&str, &str, &str); 5] = [
    (
        "sunlit-app/src/autostart/windows.rs",
        "HKEY_CURRENT_USER",
        "Location::system() calls require, and the tests use scratch keys",
    ),
    (
        "sunlit-app/src/autostart/linux.rs",
        "\"XDG_CONFIG_HOME\"",
        "system_dir() calls require before reading it",
    ),
    (
        "sunlit-app/src/autostart/linux.rs",
        "\"HOME\"",
        "system_dir() calls require before reading it",
    ),
    (
        "sunlit-app/src/autostart/macos.rs",
        "\"HOME\"",
        "system_dir() calls require before reading it",
    ),
    (
        "sunlit-platform/src/wallpaper/windows.rs",
        "HKEY_CURRENT_USER",
        "only a publish writes it, and SystemWallpaper's publish calls require",
    ),
];

/// The one file that may name the app binary, so every spawn of it goes
/// through `app_command()`. `binary()` is private to it as well; naming it
/// elsewhere means another function of that name.
const SPAWNER: &str = "sunlit-app/tests/common/process.rs";
const BINARY: [&str; 3] = ["CARGO_BIN_EXE_sunlit-earth", "SUNLIT_EARTH_BIN", "binary()"];

/// This module and its tests, which may name every token.
const THIS_MODULE: [&str; 2] = [
    "sunlit-platform/src/user_state.rs",
    "sunlit-platform/src/user_state/tests.rs",
];

/// The developer tool, which is not part of the app and has a store of its own.
const UNSCANNED: &str = "xtask";

/// The one file that may claim user state.
const CLAIMANT: &str = "sunlit-app/src/main.rs";

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether `text` calls or imports this module's `claim`: a path to it, a
/// `use` of it from this module, or a free call `claim()` with no
/// arguments. A method `.claim(..)` and a local `fn claim(..)` with
/// arguments are other functions.
fn reaches_claim(text: &str) -> bool {
    let uses = text.split(';').any(|statement| {
        let keyword = statement
            .match_indices("use ")
            .map(|(at, _)| at)
            .filter(|&at| !statement[..at].ends_with(is_ident))
            .last();
        keyword.is_some_and(|start| {
            let statement = &statement[start..];
            statement.contains("user_state")
                && statement
                    .split(|c: char| !is_ident(c))
                    .any(|word| word == "claim")
        })
    });
    uses || text.match_indices("claim").any(|(at, _)| {
        let before = text[..at].trim_end();
        let after = text[at + "claim".len()..].trim_start();
        let word =
            !text[..at].ends_with(is_ident) && !text[at + "claim".len()..].starts_with(is_ident);
        word && (before.ends_with("user_state::")
            || (after.starts_with("()") && !before.ends_with('.') && !before.ends_with("fn")))
    })
}

/// `text` with every comment and the contents of every string and
/// character literal blanked, lines kept, so a scan reads only code.
fn code_only(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let blank = |c: char| if c == '\n' { '\n' } else { ' ' };
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '/' && next == Some('/') {
            while i < chars.len() && chars[i] != '\n' {
                out.push(' ');
                i += 1;
            }
        } else if c == '/' && next == Some('*') {
            let mut depth = 0;
            while i < chars.len() {
                if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                    depth += 1;
                    out.push_str("  ");
                    i += 2;
                } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    out.push_str("  ");
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    out.push(blank(chars[i]));
                    i += 1;
                }
            }
        } else if c == '"' {
            out.push('"');
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' {
                    out.push(' ');
                    i += 1;
                }
                if i < chars.len() {
                    out.push(blank(chars[i]));
                    i += 1;
                }
            }
            out.push('"');
            i += 1;
        } else if c == '\'' && next == Some('\\') {
            out.push_str("' ");
            i += 2;
            while i < chars.len() && chars[i] != '\'' {
                out.push(' ');
                i += 1;
            }
            out.push('\'');
            i += 1;
        } else if c == '\'' && chars.get(i + 2) == Some(&'\'') {
            out.push_str("' '");
            i += 3;
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

/// Whether `text` names the app binary: one of [`BINARY`], with
/// `binary()` only as a whole name.
fn names_binary(text: &str) -> bool {
    BINARY.iter().any(|binary| {
        text.match_indices(binary)
            .any(|(at, _)| !binary.ends_with("()") || !text[..at].ends_with(is_ident))
    })
}

#[test]
fn a_scan_reads_code_and_not_what_it_says() {
    let text = "let a = \"claim() \\\" user_state::claim\"; // claim()\n\
                /* use user_state::{claim}; /* claim() */ */ let c = '\\''; let d = 'x';\n\
                user_state::claim();";
    let code = code_only(text);
    assert_eq!(code.lines().count(), 3, "{code}");
    assert!(
        !code.lines().take(2).any(|line| line.contains("claim")),
        "{code}"
    );
    assert!(reaches_claim(&code));
    assert!(!reaches_claim(&code_only(
        "use sunlit_core::user_state; // so claim nothing; claim() is main's"
    )));
    assert!(names_binary("let exe = binary();"));
    assert!(!names_binary("if path.is_binary() {}"));
}

#[test]
fn the_claim_is_found_however_it_is_reached() {
    for text in [
        "sunlit_core::user_state::claim();",
        "use sunlit_core::user_state::claim;
fn f() { claim(); }",
        "use sunlit_core::user_state::{self, claim as take};",
        "use sunlit_core::{user_state::{claim}, wallpaper};",
        "let f = user_state::claim;",
        "fn f() {
    claim ();
}",
    ] {
        assert!(reaches_claim(text), "{text}");
    }
    for text in [
        "layers.claim(id, None)",
        "slot.claim()",
        "fn claim(name: &str) -> Claim {}
claim(name, &mut held);",
        "fn claim() {}",
        "// a claim that the image is fresh",
        "use sunlit_core::user_state;
fn a_second_claim() {}",
        "use crate::renderer::tiles::claim;",
        "// because user_state panics, claim nothing here",
    ] {
        assert!(!reaches_claim(text), "{text}");
    }
}

fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .map(|entry| entry.expect("a directory entry").path());
    for path in entries {
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

/// Every crate of the workspace but [`UNSCANNED`], so a new one is scanned
/// from the start.
fn scanned_crates(crates: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(crates)
        .unwrap_or_else(|e| panic!("read {}: {e}", crates.display()))
        .map(|entry| entry.expect("a directory entry").path())
        .filter(|path| path.join("Cargo.toml").is_file() && !path.ends_with(UNSCANNED))
        .collect()
}

#[test]
fn nothing_reaches_user_state_around_this_module() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    for krate in scanned_crates(&crates) {
        for part in ["src", "tests"] {
            let dir = krate.join(part);
            if dir.is_dir() {
                rust_files(&dir, &mut files);
            }
        }
    }
    assert!(
        files.len() > 50,
        "the scan found only {} files",
        files.len()
    );

    let mut found = Vec::new();
    for path in &files {
        let name = path
            .strip_prefix(&crates)
            .expect("under the crates folder")
            .to_string_lossy()
            .replace('\\', "/");
        let text = std::fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        if reaches_claim(&code_only(&text)) && name != CLAIMANT {
            found.push(format!(
                "{name} claims user state, which only {CLAIMANT} does"
            ));
        }
        if THIS_MODULE.contains(&name.as_str()) {
            continue;
        }
        for token in TOKENS {
            let allowed = ALLOWED
                .iter()
                .any(|&(file, allowed, _)| file == name && allowed == token);
            if text.contains(token) && !allowed {
                found.push(format!("{name} names {token}"));
            }
        }
        if names_binary(&text) && name != SPAWNER {
            found.push(format!(
                "{name} names the app binary; spawn it through app_command() in {SPAWNER}"
            ));
        }
    }
    assert!(
        found.is_empty(),
        "user state reached around sunlit_platform::user_state (see docs/testing.md, \
         \"User state\"):\n{}",
        found.join("\n")
    );
}

#[test]
fn every_allowance_is_still_needed() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let claimant = std::fs::read_to_string(crates.join(CLAIMANT))
        .unwrap_or_else(|e| panic!("read {CLAIMANT}: {e}"));
    assert!(
        reaches_claim(&code_only(&claimant)),
        "{CLAIMANT} no longer claims user state, so the scan looks for its claim in the wrong place"
    );
    for (file, token, reason) in ALLOWED {
        let text = std::fs::read_to_string(crates.join(file))
            .unwrap_or_else(|e| panic!("read {file}: {e}"));
        assert!(
            text.contains(token),
            "{file} no longer names {token}, so its allowance ({reason}) can go"
        );
    }
}
