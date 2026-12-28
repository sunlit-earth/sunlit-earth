//! `cargo xtask dist`: a release binary built in a pristine guest, from the
//! committed tree, with a toolchain the repository pins.
//!
//! The point of the command is the environment it does not run in. A local
//! `cargo build --release` produces whatever this host's environment makes of
//! the tree: the toolchain rustup happens to default to, the LLVM on `PATH`, the
//! Visual Studio that is installed, `RUSTFLAGS` if any are set, and a `target/`
//! directory that has seen every branch this checkout was ever on. Nothing
//! records which of those a given binary came from. Here the answer is written
//! down beside the binary, and the only things that reach the build are the
//! source archive of `HEAD` and the pinned channel's name.
//!
//! Two claims about a release binary are checked on the artifact itself rather
//! than argued about: on Windows that it links the C runtime statically, so a
//! clean Windows 10 needs no redistributable, and on Linux that its glibc floor
//! is 2.35 and its `NEEDED` set is the four libraries the port actually uses.
//! Both come from the builder reading its own output with the tools it has, and
//! both are parsed in `linkage`, where the parsers have tests.
//!
//! The binary is then run in the desktop image of the same target, which is a
//! machine that did not build it: that is what proves it starts and renders
//! somewhere other than in a guest with a compiler in it.

pub mod build_job;
pub mod linkage;
pub mod verify;

use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::commands::bundle::layout::{self, Bundled, Format};
use crate::commands::bundle::{self, archive};
use crate::guest::artifacts;
use crate::guest::builder::{
    BUILD_TIMEOUT, GUEST_TARGET_DIR, TOOLCHAIN_MARKER, archive_path, guest_archive,
    missing_toolchain, toolchain_probe,
};
use crate::guest::job::{self, OutputTail};
use crate::guest::toolchain::Toolchain;
use crate::provider;
use crate::provider::target::{Image, Target};
use crate::release::platform::{Arch, Platform};
use crate::release::record::{
    BUILD_INFO_VERSION, BuildInfo, Builder, BuilderInfo, BundleInfo, GitFacts, dist_dir, git_facts,
};
use crate::release::render::SMOKE_FILE;
use crate::runner::Runner;
use crate::session;
use crate::session::explain::{Prepared, Staging, lifecycle_explainer};
use crate::session::request::BootRequest;
use crate::store::state::StartReason;
use crate::store::{self, Store};
use crate::util;

use self::build_job::{build_job, write_archive};
use self::linkage::{check_linkage, linkage_summary, runtime_requirements};
use self::verify::verify_in_desktop;

/// Which targets a run covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Which {
    Windows,
    Linux,
    All,
}

impl Which {
    /// The targets, in the order a run does them.
    pub fn targets(self) -> Vec<Target> {
        match self {
            Self::Windows => vec![Target::Windows],
            Self::Linux => vec![Target::Linux],
            Self::All => Target::ALL.to_vec(),
        }
    }
}

/// What a run was asked for: which targets, and the flags.
///
/// Flags of one command line rather than a state machine, which is why
/// `struct_excessive_bools` is allowed here: they are independent answers to
/// independent questions and naming them together is the point. Which targets
/// is in here with them because one of the flags is not a property of a target on
/// its own: `--keep` keeps the last guest of the whole run, so deciding it needs
/// to know what else the run is going to boot.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    pub which: Which,
    pub keep: bool,
    /// Whether to run the binary in the desktop image afterwards.
    pub verify: bool,
    pub allow_expired: bool,
    pub allow_dirty: bool,
}

/// One boot of a run, as the keep rule sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Boot {
    pub target: Target,
    /// The builder guest rather than the desktop guest that verifies.
    pub builder: bool,
    /// Whether the work in it failed, which ends the target there and makes its
    /// guest the last one the run booted.
    pub failed: bool,
}

/// Whether the guest a boot created is kept once the run is over.
///
/// `--keep` keeps the last guest the run booted, one per run (decision 13), and
/// the reason it can only be one is decision 16: a guest that is still
/// registered refuses the next boot, so a first target that kept its guest would
/// refuse the second target's build rather than leave two guests behind. Every
/// guest before the last one is therefore torn down whatever the flag says.
pub fn keeps_guest(options: Options, boot: Boot) -> bool {
    if !options.keep {
        return false;
    }
    let targets = options.which.targets();
    if targets.last() != Some(&boot.target) {
        return false;
    }
    // Inside the last target, the builder is the last guest only when nothing
    // follows it: either the verification boot was skipped, or the build failed
    // before it could happen.
    !boot.builder || !options.verify || boot.failed
}

/// The closing line about the one guest a run kept.
pub fn kept_summary(image: Image) -> String {
    format!(
        "the {} guest is still up, because --keep was given; \
         `cargo xtask vm down {image}` ends it",
        image.vm_name()
    )
}

/// The executable's name inside a guest and in the dist directory.
pub fn exe_name(target: Target) -> &'static str {
    match target {
        Target::Windows => "sunlit-earth.exe",
        Target::Linux => "sunlit-earth",
    }
}

/// Why a dirty tree is refused.
///
/// The archive is of `HEAD` whatever the working tree holds, so building a dirty
/// tree produces a binary whose recorded commit does not describe it. That is
/// the one thing a build record must not be wrong about, so it is a refusal
/// rather than a warning, and `--allow-dirty` is the way to say it is understood.
pub fn dirty_refusal() -> String {
    "the working tree has modified or staged files, and a release build is of \
     HEAD: the archive that goes into the guest is the commit, not what is on \
     disk here, so the binary would not be the tree you are looking at.\n\
     Commit or stash them, or pass --allow-dirty to build HEAD anyway and have \
     the record say `dirty: true`."
        .to_owned()
}

/// Run the command.
pub fn run(runner: &dyn Runner, options: Options) -> Result<u8, String> {
    let pinned = crate::guest::toolchain::pinned()?;
    let store = store::store()?;
    let repo = store::repo_root();
    let git = git_facts(runner, &repo)?;
    if git.dirty && !options.allow_dirty {
        return Err(dirty_refusal());
    }

    let targets = options.which.targets();
    let mut summary = Vec::new();
    let mut failed = false;
    // The one guest the run is allowed to leave behind, recorded where it was
    // left rather than inferred afterwards: a target can fail before it boots
    // anything, and a summary claiming a guest that is not there is worse than
    // no summary at all.
    let mut kept = None;
    for target in targets {
        println!();
        println!("== {target}: a release build of {}", git.describe);
        match one_target(
            runner, &store, &repo, target, &pinned, &git, options, &mut kept,
        ) {
            Ok(line) => summary.push(line),
            Err(e) => {
                println!("error: {e}");
                summary.push(format!("{target}: failed"));
                failed = true;
            }
        }
    }

    println!();
    for line in &summary {
        println!("{line}");
    }
    if let Some(image) = kept {
        println!("{}", kept_summary(image));
    }
    Ok(u8::from(failed))
}

/// One target, end to end.
///
/// `kept` is where a guest this target left running records itself, which is the
/// one thing about a target that outlives it.
#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
fn one_target(
    runner: &dyn Runner,
    store: &Store,
    repo: &Path,
    target: Target,
    pinned: &Toolchain,
    git: &GitFacts,
    options: Options,
    kept: &mut Option<Image>,
) -> Result<String, String> {
    let builder = Image::builder(target);
    let desktop = Image::desktop(target);
    let started = Instant::now();

    // Both images are checked before anything boots, so a missing or expired
    // desktop image is refused up front rather than after a twenty-minute build.
    session::check_image(store, builder, options.allow_expired)?;
    if options.verify {
        session::check_image(store, desktop, options.allow_expired)?;
    }
    let builder_info = builder_info(store, builder)?;
    // Read before anything boots too, for the same reason: a bundle is named
    // after it, and a manifest that will not parse is a twenty-minute build
    // wasted on a name that cannot be chosen.
    let version = layout::version(repo)?;

    let archive = archive_path(store, builder);
    let bytes = write_archive(runner, repo, &archive)?;
    println!(
        "  source:  {} of {} ({})",
        util::format_bytes(bytes),
        git.commit,
        if git.dirty {
            "dirty tree"
        } else {
            "clean tree"
        }
    );
    println!("  builder: {builder}, built {}", builder_info.built_utc);

    let results = build_in_builder(runner, store, builder, pinned, &archive, options, kept)?;

    let exe = results.join("artifacts").join(exe_name(target));
    if !exe.is_file() {
        return Err(format!(
            "the build reported success and brought back no {}",
            exe.display()
        ));
    }
    let (built_for, arch) = Arch::of(&exe)?;
    if built_for != Platform::from(target) {
        return Err(format!(
            "the {target} build brought back a {built_for} binary"
        ));
    }
    let deps = std::fs::read_to_string(results.join("artifacts").join("deps.txt"))
        .map_err(|e| format!("the build brought back no readable deps.txt: {e}"))?;
    let linkage = check_linkage(target, &deps)?;
    let toolchain = std::fs::read_to_string(results.join("artifacts").join("toolchain.txt"))
        .unwrap_or_default()
        .trim()
        .to_owned();
    println!("  linkage: {}", linkage_summary(target, &linkage));

    let mut info = BuildInfo {
        format_version: BUILD_INFO_VERSION,
        target: target.slug().to_owned(),
        arch: arch.slug().to_owned(),
        commit: git.commit.clone(),
        describe: git.describe.clone(),
        dirty: git.dirty,
        built_utc: util::format_unix_utc(util::now_unix()),
        duration_secs: started.elapsed().as_secs(),
        channel: pinned.channel.clone(),
        toolchain,
        builder: Builder::Vm(builder_info),
        linkage: Some(linkage),
        bundles: Vec::new(),
        verified_in: None,
        xtask_version: env!("CARGO_PKG_VERSION").to_owned(),
    };

    // Everything from here writes into the bundle scratch, which is run state:
    // it belongs to the guest the bundle is staged into and is worth nothing
    // once this target is done, so it goes whichever way the rest went.
    let scratch = store.bundle_scratch(desktop);
    let _ = std::fs::remove_dir_all(&scratch);
    let outcome = (|| -> Result<String, String> {
        let bundled = assemble_bundle(repo, target, arch, &version, &exe, &scratch, &mut info)?;

        let verified = if options.verify {
            Some(verify_in_desktop(
                runner,
                store,
                desktop,
                &exe,
                bundled.as_ref(),
                options,
                kept,
            )?)
        } else {
            println!("  skipping the verification boot, because --no-verify was given");
            None
        };

        info.verified_in = verified.as_ref().map(|_| desktop.slug().to_owned());
        if let (Some(bundle), Some(verified)) = (info.bundles.first_mut(), verified.as_ref()) {
            bundle.texture_lookup_delta = verified.delta;
        }
        info.duration_secs = started.elapsed().as_secs();

        // Archived after verification, because the record written beside the
        // archive has to carry what verification found.
        let archive = match &bundled {
            Some(bundled) => Some(seal_bundle(bundled, target, &scratch)?),
            None => None,
        };

        let dist = dist_dir(target.into());
        publish(
            &dist,
            &exe,
            &results,
            verified.as_ref().map(|v| v.smoke.as_path()),
            archive.as_deref(),
            &info,
        )?;

        println!();
        println!("{target}: {}", dist.join(exe_name(target)).display());
        println!("  built from {} in the {builder} image", git.describe);
        if let Some(archive) = &archive {
            println!(
                "{}",
                bundle::summary(&dist.join(file_name(archive)), verified.is_some())
            );
        }
        println!("  {}", runtime_requirements(target));
        Ok(format!(
            "{target}: built in {} and {}",
            util::format_duration(started.elapsed()),
            if verified.is_some() {
                format!("rendered in the {desktop} guest")
            } else {
                "not verified".to_owned()
            }
        ))
    })();
    let _ = std::fs::remove_dir_all(&scratch);
    outcome
}

/// Assemble the bundle, unless this checkout holds Git LFS pointers.
///
/// Decision 33: where there is nothing to put in a `textures/` there is no
/// bundle to write and none to verify, so the run falls back to the plan's own
/// verification and one line says why. A bundle without the assets would render
/// the procedural grid under a name that promises a release, which is worse than
/// not writing one.
fn assemble_bundle(
    repo: &Path,
    target: Target,
    arch: Arch,
    version: &str,
    exe: &Path,
    scratch: &Path,
    info: &mut BuildInfo,
) -> Result<Option<Bundled>, String> {
    let textures = match artifacts::textures_present(repo) {
        Ok(dir) => dir,
        Err(why) => {
            println!("  no bundle: {why}");
            println!("  {}", bundle::skipped_note());
            return Ok(None);
        }
    };
    let platform = Platform::from(target);
    let name = layout::bundle_name(version, platform, arch);
    let items = layout::layout(
        platform,
        &layout::Sources {
            repo,
            exe,
            textures: &textures,
        },
    );
    let root = archive::assemble(scratch, &name, &items)?;
    info.bundles = vec![BundleInfo {
        name: name.clone(),
        archive: layout::archive_name(version, platform, arch),
        entries: items.len(),
        texture_lookup_delta: None,
    }];
    println!("  bundle:  {name}/, {}", util::count(items.len(), "file"));
    Ok(Some(Bundled { name, root, items }))
}

/// Archive the assembled bundle and read the archive back with the crate that
/// wrote it.
///
/// The read-back is the cheap half of proving the bundle: that the archive holds
/// exactly what the directory holds, at the sizes the directory has. The
/// expensive half is the two renders in the desktop guest.
fn seal_bundle(bundled: &Bundled, target: Target, scratch: &Path) -> Result<PathBuf, String> {
    let platform = Platform::from(target);
    let format = Format::of(platform);
    let archive = scratch.join(format!("{}.{}", bundled.name, format.extension()));
    let bytes = archive::write(
        format,
        &bundled.root,
        &bundled.name,
        &bundled.items,
        &archive,
    )?;
    let assembled = archive::walk(&bundled.root)?;
    let archived = archive::read_back(format, &archive)?;
    archive::verify(&bundled.name, &assembled, &archived)?;
    println!(
        "  bundle:  {} ({}), {} read back and matched",
        archive
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
        util::format_bytes(bytes),
        util::count(archived.len(), "file")
    );
    Ok(archive)
}

/// What the record says about the image that built it.
fn builder_info(store: &Store, builder: Image) -> Result<BuilderInfo, String> {
    let inventory = crate::store::inventory::scan(store);
    let entry = inventory
        .for_image(builder)
        .ok_or_else(|| format!("nothing is known about the {builder} image"))?;
    let manifest = entry.manifest.as_ref().ok_or_else(|| {
        format!("the {builder} image has no manifest, so nothing could be recorded about it")
    })?;
    Ok(BuilderInfo {
        image: builder.slug().to_owned(),
        template_hash: manifest.template_hash.clone(),
        built_utc: manifest.built_utc.clone(),
        source: manifest.source.clone(),
        parent_checksum: manifest.parent.as_ref().map(|p| p.checksum.clone()),
    })
}

/// Boot the builder, run the build, bring the results back, and take it down.
fn build_in_builder(
    runner: &dyn Runner,
    store: &Store,
    builder: Image,
    pinned: &Toolchain,
    archive: &Path,
    options: Options,
    kept: &mut Option<Image>,
) -> Result<PathBuf, String> {
    let target = builder.target();
    let mut session = session::boot(
        runner,
        store,
        builder,
        StartReason::Dist,
        options.allow_expired,
        BootRequest::PLAIN,
    )?;

    // From here the guest exists, so nothing may return without saying what
    // happened to it.
    let outcome = (|| -> Result<PathBuf, String> {
        let probe = session
            .provider
            .exec(&session.state, &toolchain_probe(target))?;
        if !probe.stdout.contains(TOOLCHAIN_MARKER) {
            return Err(missing_toolchain(builder));
        }

        session
            .provider
            .copy_in(&session.state, archive, &guest_archive(target))?;
        // The guest has it now, so the host's copy is eight megabytes of a
        // commit that `git archive` reproduces in a second. A copy that failed
        // leaves it where `vm status` counts it and `vm down` removes it.
        let _ = std::fs::remove_file(archive);

        println!("  building; cargo's own output follows");
        let scratch = store.job_scratch(builder);
        let mut tail = OutputTail::new();
        let code = job::run_watching(
            session.provider.as_ref(),
            &session.state,
            target,
            &build_job(target, pinned),
            &scratch,
            BUILD_TIMEOUT,
            Some(&mut tail),
        )?;
        let results = store.results_dir(builder);
        session.provider.collect_results(
            &session.state,
            &provider::guest_results(target),
            &results,
        )?;
        if code != 0 {
            return Err(format!(
                "the build exited {code} inside the guest; its output is above and \
                 {} has what it wrote",
                results.display()
            ));
        }

        Ok(results)
    })();

    // The builder is torn down whichever way it went, unless this is the last
    // guest the whole run boots.
    let keep = keeps_guest(
        options,
        Boot {
            target,
            builder: true,
            failed: outcome.is_err(),
        },
    );
    if keep {
        *kept = Some(builder);
    }
    match &outcome {
        Ok(_) if !keep => {
            if let Err(e) = session.tear_down(store) {
                println!(
                    "warning: {} could not be destroyed: {e}",
                    session.state.vm_name
                );
                println!("{}", session.reach_hint());
            }
        }
        Ok(_) => {
            let enhanced = session::hand_over(&mut session, store);
            println!(
                "{}",
                lifecycle_explainer(
                    builder,
                    Prepared {
                        staged: Staging::skipped_for(
                            store,
                            provider::target::HostOs::current(),
                            target
                        ),
                        console: session.provider.kind(),
                        enhanced_session: enhanced,
                    }
                )
            );
            println!("{}", kept_builder_note(builder));
        }
        Err(_) => println!("{}", session::after_failure(&mut session, store, keep)),
    }
    outcome
}

/// What is in a builder that was kept.
pub fn kept_builder_note(builder: Image) -> String {
    format!(
        "The source tree it built is in the guest's own root, with \
         `{GUEST_TARGET_DIR}/release` beside it rather than inside it, so a build \
         can be repeated in there by hand. `cargo xtask vm down {builder}` ends it \
         and takes the overlay with it."
    )
}

/// Replace the dist directory with what this run produced.
///
/// Wholesale, and only on success: a failed rebuild leaves the previous
/// artifact where it was, because half a dist directory is worse than an old one
/// and there is nothing here that says which files came from which run.
fn publish(
    dist: &Path,
    exe: &Path,
    results: &Path,
    smoke: Option<&Path>,
    archive: Option<&Path>,
    info: &BuildInfo,
) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(dist);
    std::fs::create_dir_all(dist).map_err(|e| format!("cannot create {}: {e}", dist.display()))?;

    let name = exe
        .file_name()
        .ok_or_else(|| "the built binary has no file name".to_owned())?;
    copy(exe, &dist.join(name))?;
    // The builder's own log, which is the whole of what cargo said.
    let log = results.join("output.log");
    if log.is_file() {
        copy(&log, &dist.join("build.log"))?;
    }
    if let Some(smoke) = smoke {
        copy(smoke, &dist.join(SMOKE_FILE))?;
    }
    // The bundle moves in rather than being written here, because the scratch it
    // was assembled in is run state and this directory is the artifact.
    if let Some(archive) = archive {
        copy(archive, &dist.join(file_name(archive)))?;
    }
    std::fs::write(dist.join(layout::RECORD), info.to_json())
        .map_err(|e| format!("cannot write {}: {e}", layout::RECORD))
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_default(|n| n.to_string_lossy().into_owned())
}

fn copy(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::copy(from, to)
        .map(|_| ())
        .map_err(|e| format!("cannot copy {} to {}: {e}", from.display(), to.display()))
}

#[cfg(test)]
mod tests;
