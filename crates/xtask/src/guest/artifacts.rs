//! What a guest is given, and getting it in there: the app, the test harness,
//! the fixtures and the textures.

use std::path::{Path, PathBuf};

use crate::guest::handover;
use crate::provider;
use crate::provider::target::Target;
use crate::session::Session;
use crate::store::Store;

/// What the guest needs, on the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostArtifacts {
    pub app: PathBuf,
    pub harness: PathBuf,
    pub fixtures: PathBuf,
    /// The repository's texture directory, when it holds the real assets.
    ///
    /// `None` is not a failure: the suite then runs in the guest exactly as it
    /// runs on a host that has never fetched them, with the render case looking
    /// at the procedural grid.
    pub textures: Option<PathBuf>,
}

/// Single-quote a value for `sh`.
pub fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

pub(super) fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_default(|n| n.to_string_lossy().into_owned())
}

/// Where each artifact lands inside the guest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuestPaths {
    pub app: String,
    pub harness: String,
    pub fixtures: String,
    /// Where the textures landed, when there were any to stage. The job script
    /// points `SUNLIT_EARTH_TEXTURES` at this, and omits the variable
    /// altogether when it is `None` rather than naming a directory the guest
    /// does not have.
    pub textures: Option<String>,
}

/// The guest-side paths for a target, given the host file names.
pub fn guest_paths(target: Target, app: &str, harness: &str, textures: bool) -> GuestPaths {
    match target {
        Target::Windows => GuestPaths {
            app: format!(r"{}\{app}", provider::guest_bin(target)),
            harness: format!(r"{}\{harness}", provider::guest_bin(target)),
            fixtures: format!(r"{}\fixtures", provider::GUEST_ROOT_WINDOWS),
            textures: textures.then(|| provider::guest_textures(target)),
        },
        Target::Linux => GuestPaths {
            app: format!("{}/{app}", provider::guest_bin(target)),
            harness: format!("{}/{harness}", provider::guest_bin(target)),
            fixtures: format!("{}/fixtures", provider::GUEST_ROOT_LINUX),
            textures: textures.then(|| provider::guest_textures(target)),
        },
    }
}

/// Build for a guest and copy everything in.
pub fn stage(
    store: &Store,
    session: &Session,
    built: &HostArtifacts,
) -> Result<GuestPaths, String> {
    let target = session.image.target();

    println!("copying the binaries into the guest");
    let bin_dir = provider::guest_bin(target);
    session
        .provider
        .copy_in(&session.state, &built.app, &bin_dir)?;
    session
        .provider
        .copy_in(&session.state, &built.harness, &bin_dir)?;
    session.provider.copy_in(
        &session.state,
        &built.fixtures,
        &format!("{}/", provider::guest_root(target)),
    )?;
    if let Some(textures) = &built.textures {
        println!("copying the textures into the guest");
        session.provider.copy_in(
            &session.state,
            textures,
            &format!("{}/", provider::guest_root(target)),
        )?;
    }

    let paths = guest_paths(
        target,
        &file_name(&built.app),
        &file_name(&built.harness),
        built.textures.is_some(),
    );
    if target == Target::Linux {
        // scp does not carry the executable bit onto every filesystem, and a
        // harness that cannot be executed fails in a way that looks like a
        // missing file.
        let _ = session.provider.exec(
            &session.state,
            &format!("chmod +x {} {}", paths.app, paths.harness),
        );
    }

    // Every guest is one somebody may end up looking at: `vm up` is for that,
    // `e2e --keep` leaves the same thing behind, and watching a run through
    // `vm view` is supported. So the launcher and the shortcuts are staged
    // alongside the binaries rather than only on the interactive path. A
    // failure here is a warning: it costs convenience, not the run.
    if let Err(e) = handover::prepare(
        session.provider.as_ref(),
        &session.state,
        store,
        session.image,
        &paths,
    ) {
        println!("warning: {e}");
    }
    Ok(paths)
}

#[cfg(test)]
mod tests;
