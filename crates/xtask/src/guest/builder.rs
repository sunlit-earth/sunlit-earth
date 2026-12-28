//! What a build in a builder guest needs to know about that guest: where the
//! source goes, where the toolchain is, and how long a build may take.
//!
//! `dist` builds a release binary in one and `guest::artifacts` the e2e suite.

use std::path::PathBuf;
use std::time::Duration;

use crate::provider::target::{Image, Target};
use crate::store::Store;

/// How long a release build may take inside a guest.
///
/// A build with fat LTO and one codegen unit on eight virtual cores, plus
/// the crate download, lands between fifteen and forty minutes. Two hours is
/// generous on purpose: the cost of a timeout that is too short is a discarded
/// build, and the cost of one too long is waiting. It sits under the three hours
/// the Windows guest's scheduled task allows, which is the real ceiling there.
pub const BUILD_TIMEOUT: Duration = Duration::from_mins(120);

/// Where the archive is written on the host.
///
/// At the run directory's root rather than in a subdirectory of it, because the
/// root is what the inventory scans and what a teardown deletes: a file one
/// level deeper is invisible to `vm status` and survives `vm down`, and this one
/// is eight megabytes per target. It is run state in every other sense too, so
/// this is the shelf it belongs on rather than a place chosen to be seen.
pub fn archive_path(store: &Store, builder: Image) -> PathBuf {
    store.run_dir(builder).join("src.tar")
}

/// Where the archive is copied to inside a guest.
pub fn guest_archive(target: Target) -> String {
    match target {
        Target::Windows => format!(r"{}\src.tar", crate::provider::GUEST_ROOT_WINDOWS),
        Target::Linux => format!("{}/src.tar", crate::provider::GUEST_ROOT_LINUX),
    }
}

/// The command that answers whether the builder has a toolchain in it.
///
/// Asked after the boot and before the source goes in, because a build that
/// fails twenty seconds into its job with "cargo is not recognized" is a worse
/// message than one that names the rebuild.
pub fn toolchain_probe(target: Target) -> String {
    match target {
        Target::Windows => {
            format!(r"if exist %USERPROFILE%\.cargo\bin\cargo.exe echo {TOOLCHAIN_MARKER}")
        }
        Target::Linux => {
            format!("test -x \"$HOME/.cargo/bin/cargo\" && echo {TOOLCHAIN_MARKER} || true")
        }
    }
}

/// What the probe prints when the toolchain is there.
pub const TOOLCHAIN_MARKER: &str = "SUNLIT_TOOLCHAIN_PRESENT";

/// What to say when it is not.
pub fn missing_toolchain(image: Image) -> String {
    format!(
        "the {image} guest booted and has no cargo in it, so there is nothing here \
         to build with. That is an image built before the toolchain was added, or \
         one whose provisioning did not finish.\n\
         Rebuild it: cargo xtask vm build-image {image}"
    )
}

/// Where the guest keeps the build directory.
///
/// Out of the source tree, so the `rm -rf src` and the fresh extraction at the
/// top of every job cannot touch it, and the executable is copied from a path
/// that does not move with the source layout.
pub const GUEST_TARGET_DIR: &str = "cargo-target";

/// Where `toolchain.ps1` puts libclang, and therefore what a build job in the
/// Windows builder points `LIBCLANG_PATH` at.
///
/// A constant rather than a search, because the search is what bindgen would do
/// and what it does badly: with nothing to go on it looks for a clang
/// installation, and this layer deliberately has only the one DLL and the
/// headers beside it. `the_layer_puts_libclang_where_the_job_looks_for_it` reads
/// both scripts and this constant, since nothing else connects them.
pub const LIBCLANG_DIR: &str = r"C:\tools\llvm\bin";

#[cfg(test)]
mod tests;
