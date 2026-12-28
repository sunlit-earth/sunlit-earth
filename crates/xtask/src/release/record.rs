//! The record written beside a release build: what it was built from, where, and
//! what was found in it.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::release::platform::Platform;
use crate::runner::{Cmd, Runner};
use crate::store;
use crate::util;

/// What the git facts of the tree being built are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitFacts {
    pub commit: String,
    /// `git describe --tags --always`, which is the readable name of the commit.
    pub describe: String,
    /// Whether tracked files are modified or staged. Untracked files are not
    /// dirt: they never reach the guest, because the archive is of `HEAD`.
    pub dirty: bool,
}

/// Whether `git status --porcelain --untracked-files=no` reported anything.
pub fn parse_dirty(status: &str) -> bool {
    status.lines().any(|line| !line.trim().is_empty())
}

/// Read the tree's git facts.
pub fn git_facts(runner: &dyn Runner, repo: &Path) -> Result<GitFacts, String> {
    let ask = |args: &[&str]| -> Result<String, String> {
        let cmd = Cmd::new("git")
            .args(args.iter().map(|a| (*a).to_owned()))
            .cwd(repo);
        let out = runner
            .capture(&cmd)
            .map_err(|e| format!("cannot run git: {e}"))?;
        if out.success() {
            Ok(out.stdout.trim().to_owned())
        } else {
            Err(format!(
                "git {} failed: {}",
                args.join(" "),
                out.stderr.trim()
            ))
        }
    };
    let commit = ask(&["rev-parse", "HEAD"])?;
    let describe = ask(&["describe", "--tags", "--always"]).unwrap_or_else(|_| commit.clone());
    let status = ask(&["status", "--porcelain", "--untracked-files=no"])?;
    Ok(GitFacts {
        commit,
        describe,
        dirty: parse_dirty(&status),
    })
}

/// What the builder's own reading of the binary says about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Linkage {
    /// Linux: the `NEEDED` set, in the order the binary lists it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needed: Vec<String>,
    /// Linux: the oldest glibc this binary runs against, as `2.35`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glibc_floor: Option<String>,
    /// Windows: what the binary imports.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imports: Vec<String>,
    /// Windows: whether the C runtime is linked in rather than imported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crt_static: Option<bool>,
}

/// What a release binary was built from, written beside it.
///
/// `Eq` and not only `PartialEq` everywhere but here: the bundle's own section
/// carries a measured difference between two renders, and a float has no total
/// equality to derive.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BuildInfo {
    pub format_version: u32,
    pub target: String,
    /// The instruction set the binary is compiled for, read out of its header.
    #[serde(default)]
    pub arch: String,
    pub commit: String,
    pub describe: String,
    pub dirty: bool,
    pub built_utc: String,
    pub duration_secs: u64,
    /// The channel `rust-toolchain.toml` pins.
    pub channel: String,
    /// `rustc -vV` and `cargo -V` as the guest reported them.
    pub toolchain: String,
    /// What built it: a builder guest on somebody's host, or a hosted runner.
    pub builder: Builder,
    /// What the builder's own reading of the binary found. Absent on a hosted
    /// runner, which has no `readelf` or `dumpbin` step, rather than an empty
    /// set that would read as a check that found nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linkage: Option<Linkage>,
    /// The release bundles this run wrote, empty where the host held Git LFS
    /// pointers rather than the texture assets. A list because macOS ships two
    /// archives of the same binary, each verified on its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bundles: Vec<BundleInfo>,
    /// The desktop image the binary was run in, or `null` where `--no-verify`
    /// skipped that boot.
    ///
    /// Written either way rather than left out, unlike every other optional
    /// field here. The record is read long after the run, and usually by
    /// somebody who did not watch it: a field that is not there reads as one
    /// the writer had no answer for, and "nobody ran this" is an answer.
    #[serde(default)]
    pub verified_in: Option<String>,
    pub xtask_version: String,
}

/// The bundle this run wrote, as its own record describes it.
///
/// What it carries is what the bundle is, and the one measurement that says the
/// textures in it are found rather than assumed. It carries no size for the
/// finished archive.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BundleInfo {
    /// The one directory an unpack produces, which is also the archive's stem.
    pub name: String,
    /// The archive's file name, beside the binary in the dist directory.
    pub archive: String,
    pub entries: usize,
    /// The mean channel difference between the bundle's own render and one made
    /// against an empty textures directory, or `null` where no boot rendered
    /// from this bundle at all. Present either way, for the reason
    /// `verified_in` is.
    #[serde(default)]
    pub texture_lookup_delta: Option<f64>,
}

/// What produced the binary. Tagged rather than flat, because a builder guest
/// and a hosted runner are named by different things and a reader of one flat
/// shape would have to guess which half to believe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Builder {
    /// A pristine builder guest of the VM store, as `cargo xtask dist` boots.
    Vm(BuilderInfo),
    /// A runner the build did not provision, as the release workflow uses.
    Hosted(HostedInfo),
}

/// The runner a hosted build ran on, and where its log is. `run_id` and
/// `run_url` are absent outside a workflow, where there is no run to link to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostedInfo {
    /// What the runner says it is: the image label on GitHub's runners, and
    /// the operating system and architecture otherwise.
    pub runner_image: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_url: Option<String>,
}

/// Which image built it, and which build of that image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuilderInfo {
    pub image: String,
    pub template_hash: String,
    pub built_utc: String,
    pub source: String,
    /// For a layer, the parent's checksum, which is the other half of its
    /// identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_checksum: Option<String>,
}

impl BuildInfo {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    #[cfg(test)]
    pub fn from_json(text: &str) -> Result<Self, String> {
        serde_json::from_str(text).map_err(|e| format!("malformed build-info.json: {e}"))
    }
}

/// The version of the record's own layout.
pub const BUILD_INFO_VERSION: u32 = 4;

/// Where the artifacts land: `<target dir>/dist/<target>/`.
///
/// `CARGO_TARGET_DIR` if it is set, because a developer who moved their target
/// directory moved it for a reason, and `<repo>/target` otherwise.
pub fn dist_dir(platform: Platform) -> PathBuf {
    let base = util::env_var("CARGO_TARGET_DIR")
        .map_or_else(|| store::repo_root().join("target"), PathBuf::from);
    base.join("dist").join(platform.slug())
}

#[cfg(test)]
mod tests;
