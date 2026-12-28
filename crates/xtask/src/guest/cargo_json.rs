//! Reading `cargo --message-format=json`.
//!
//! Plan decision 8: the binaries are built on the host and copied into the
//! guest, so the orchestrator has to know where Cargo put them. Asking Cargo is
//! the only reliable answer; the hashed file name under `target/debug/deps` is
//! not something to reconstruct by hand.

use std::path::PathBuf;

use serde::Deserialize;

/// One built artifact Cargo reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    pub name: String,
    pub kinds: Vec<String>,
    pub executable: PathBuf,
    /// Whether it was built under the test profile, which is what separates
    /// the test harness from the application binary it drives.
    pub is_test: bool,
}

impl Artifact {
    pub fn has_kind(&self, kind: &str) -> bool {
        self.kinds.iter().any(|k| k == kind)
    }
}

#[derive(Deserialize)]
struct RawMessage {
    #[serde(default)]
    reason: String,
    #[serde(default)]
    target: RawTarget,
    #[serde(default)]
    profile: RawProfile,
    #[serde(default)]
    executable: Option<String>,
    #[serde(default)]
    message: Option<RawDiagnostic>,
}

#[derive(Deserialize)]
struct RawDiagnostic {
    #[serde(default)]
    level: String,
    /// What `cargo build` would have printed, arrows and colours and all.
    #[serde(default)]
    rendered: Option<String>,
}

#[derive(Deserialize, Default)]
struct RawTarget {
    #[serde(default)]
    name: String,
    #[serde(default)]
    kind: Vec<String>,
}

#[derive(Deserialize, Default)]
struct RawProfile {
    #[serde(default)]
    test: bool,
}

/// Pull the executables out of a stream of Cargo messages.
///
/// Non-JSON lines are ignored rather than fatal: Cargo interleaves its own
/// progress output on stdout in some configurations, and a warning is not a
/// reason to lose the build.
pub fn parse_artifacts(stdout: &str) -> Vec<Artifact> {
    stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<RawMessage>(line.trim()).ok())
        .filter(|message| message.reason == "compiler-artifact")
        .filter_map(|message| {
            let executable = message.executable?;
            (!executable.is_empty()).then(|| Artifact {
                name: message.target.name,
                kinds: message.target.kind,
                executable: PathBuf::from(executable),
                is_test: message.profile.test,
            })
        })
        .collect()
}

/// What the compiler said, for a build that has just failed.
///
/// `--message-format=json` is what tells this crate where Cargo put the
/// binaries, and it moves the diagnostics with it: rustc's errors arrive as
/// `compiler-message` records on stdout, which is captured, while stderr keeps
/// only the summary. So a failed build printed "could not compile ... due to 1
/// previous error" over a stream that never said what the error was. This is the
/// half that has to be printed by hand, and `rendered` is the same text a plain
/// `cargo build` would have shown.
pub fn rendered_diagnostics(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<RawMessage>(line.trim()).ok())
        .filter(|message| message.reason == "compiler-message")
        .filter_map(|message| message.message)
        .filter(|diagnostic| matches!(diagnostic.level.as_str(), "error" | "warning"))
        .filter_map(|diagnostic| diagnostic.rendered)
        .filter(|rendered| !rendered.trim().is_empty())
        .collect()
}

/// The compiled test harness for one integration test target.
pub fn test_binary<'a>(artifacts: &'a [Artifact], name: &str) -> Option<&'a Artifact> {
    artifacts
        .iter()
        .find(|a| a.is_test && a.name == name && a.has_kind("test"))
}

/// The application binary.
///
/// It is built under the test profile too, as a dependency of the suite, and
/// it is the one the suite spawns, so this is the copy that has to go into the
/// guest.
pub fn bin<'a>(artifacts: &'a [Artifact], name: &str) -> Option<&'a Artifact> {
    artifacts
        .iter()
        .find(|a| a.name == name && a.has_kind("bin"))
}

/// A failed build has to say what the compiler said, and the compiler says it
/// on the stream this module is reading rather than on the terminal.
#[cfg(test)]
mod diagnostic_tests;

#[cfg(test)]
mod tests;
