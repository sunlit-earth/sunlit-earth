//! The release bundle: the binary with everything it needs to run, in the
//! archive format the target's own users open without a tool.
//!
//! Amendment decisions 29 to 31. A bare binary is not something anyone can be
//! handed: the app reads its four surface textures from disk, and those are the
//! Git LFS assets the source archive deliberately leaves out, so an artifact on
//! its own renders the procedural grid on any machine but one with a checkout
//! beside it. The bundle carries them at the layout
//! `assets::texture_loader::resolve_textures_dir` already looks for, which is a
//! `textures/` directory beside the executable.
//!
//! One assembled directory, two writers. The layout exists in one place and the
//! format question is the last thing that happens to it, which is what keeps
//! the file-mode question out of the Windows path entirely: a tar header has a
//! mode field, so 0755 on the binary is an ordinary value rather than a
//! convention somebody has to remember, and a zip's external attributes mean
//! nothing to the extractor Windows ships.
//!
//! Both archives are written with fixed timestamps, so a bundle is a function
//! of what is in it. The zip epoch is 1980 and cannot say otherwise; the
//! tarball uses the Unix epoch for the same reason rather than for that one.

pub mod archive;
#[cfg(test)]
mod fixtures;
pub mod layout;

use std::path::{Path, PathBuf};

use crate::guest::artifacts;
use crate::guest::toolchain;
use crate::release::platform::{Arch, Package, Platform};
use crate::release::record::{
    BUILD_INFO_VERSION, BuildInfo, Builder, BundleInfo, HostedInfo, dist_dir, git_facts,
};
use crate::release::render::{
    EMPTY_TEXTURES, GRID_FILE, SMOKE_FILE, SMOKE_HEIGHT, SMOKE_WIDTH, TEXTURE_LOOKUP_FLOOR,
    grid_refusal, png_size, render_difference,
};
use crate::runner::{Cmd, Runner};
use crate::store;
use crate::util;

use self::archive::{
    Archived, assemble, ditto_pack, ditto_unpack, is_apple_metadata, read_back, sign, tool, unpack,
    verify, walk, write,
};
use self::layout::{
    APP_DIR, PACKAGE, RECORD, Sources, app_archive_name, app_bundle_name, app_package_layout,
    archive_format, archive_name, bundle_name, exe_name, layout, version,
};

/// What the closing summary prints about a bundle that was written.
///
/// A bundle nothing ran carries the caveat on the same line that names it,
/// rather than leaving it to the run summary underneath: `--no-verify` writes
/// the archive like any other run, and the one thing that separates it from a
/// verified one is a sentence somebody has to still be reading to see.
pub fn summary(archive: &Path, verified: bool) -> String {
    let mut text = format!("  and {}, which holds {HOLDS}", archive.display());
    if !verified {
        text.push('\n');
        text.push_str(UNVERIFIED);
    }
    text
}

/// What every archive holds, wherever it is said.
const HOLDS: &str =
    "the binary with its textures beside it, the readme, the record and the licence";

/// What a run that skipped the verification has to say about the bundle it
/// therefore never ran.
const UNVERIFIED: &str = "  nothing has run this bundle: --no-verify skipped the boot that \
                          renders from it, so nothing has shown that its textures are found \
                          where it puts them, and its record says so with a null verified_in";

/// Why there is no bundle, said after the verdict on the textures, which names
/// what is wrong and, where it is a Git LFS pointer, how to fetch the asset.
///
/// A bundle without the textures would be a bundle that renders a grid under a
/// name promising a release, which is worse than not writing one.
pub fn skipped_note() -> String {
    "a bundle without its textures would render the procedural grid under a \
     name that promises a release, so there is none; the loose binary and its \
     record are in the dist directory either way."
        .to_owned()
}

/// What one `cargo xtask bundle` run was asked for.
///
/// Declared here rather than in `main.rs`, as `Platform` already is.
#[derive(Debug, Clone, clap::Args)]
pub struct Options {
    /// Which platform's layout and archive format.
    #[arg(long)]
    pub platform: Platform,
    /// The release binary to put in it. Not built here.
    #[arg(long, value_name = "PATH")]
    pub exe: PathBuf,
    /// Where the archives and their record go. The dist directory by default,
    /// so a bundle written by hand lands where `dist` puts one.
    #[arg(long, value_name = "DIR")]
    pub out: Option<PathBuf>,
    /// Unpack each archive and render from it twice, which is what proves the
    /// binary finds the textures beside it. This host's own platform only.
    #[arg(long)]
    pub verify: bool,
}

/// Where a bundle is assembled before it is archived, under the output
/// directory and removed when the run ends.
const STAGE_DIR: &str = ".stage";

/// Where an archive is unpacked to be rendered from.
const VERIFY_DIR: &str = ".verify";

/// Everything one package of one run needs.
struct Run<'a> {
    runner: &'a dyn Runner,
    repo: &'a Path,
    exe: &'a Path,
    textures: &'a Path,
    out: &'a Path,
    version: &'a str,
    platform: Platform,
    arch: Arch,
    verify: bool,
}

impl Run<'_> {
    fn sources(&self) -> Sources<'_> {
        Sources {
            repo: self.repo,
            exe: self.exe,
            textures: self.textures,
        }
    }
}

/// Assemble every package this platform ships, archive each, read each back,
/// optionally render from each, and write one record beside them.
///
/// The verification is the two renders `dist` runs in a desktop guest, for the
/// same reason: a binary that found no textures still writes a 640x360 PNG, and
/// only the comparison against one rendered against an empty directory tells a
/// globe from a grid. A runner is not a pristine guest, and the record says
/// which of the two it was.
pub fn run(runner: &dyn Runner, options: &Options) -> Result<u8, String> {
    let started = std::time::Instant::now();
    let repo = store::repo_root();
    let version = version(&repo)?;
    let platform = options.platform;

    if !options.exe.is_file() {
        return Err(format!(
            "there is no binary at {}, and this command bundles one rather than \
             building it: `cargo build --release -p sunlit-earth` writes it under \
             the target directory",
            options.exe.display()
        ));
    }
    let (built_for, arch) = Arch::of(&options.exe)?;
    if built_for != platform {
        return Err(format!(
            "{} is a {built_for} binary, and this is a {platform} bundle",
            options.exe.display()
        ));
    }
    println!("binary: {platform} {arch}");
    // Not the skip `dist` falls back to: that run has a loose binary to publish
    // instead, and this command has nothing else to produce.
    let textures = artifacts::textures_present(&repo).map_err(|why| {
        format!(
            "{why}\nwithout its textures a bundle would render the procedural grid \
             under a name that promises a release."
        )
    })?;

    // Absolute before anything is derived from it: `--verify` runs the binary
    // from a working directory of its own, and every path derived here reaches
    // that child.
    let out = std::path::absolute(options.out.clone().unwrap_or_else(|| dist_dir(platform)))
        .map_err(|e| format!("cannot resolve the output directory: {e}"))?;
    std::fs::create_dir_all(&out).map_err(|e| format!("cannot create {}: {e}", out.display()))?;

    let run = Run {
        runner,
        repo: &repo,
        exe: &options.exe,
        textures: &textures,
        out: &out,
        version: &version,
        platform,
        arch,
        verify: options.verify,
    };

    let mut bundles = Vec::new();
    let outcome = (|| -> Result<(), String> {
        for package in platform.packages() {
            if *package == Package::App && Platform::host() != Some(Platform::MacOs) {
                println!(
                    "  no {APP_DIR}: `codesign` and `ditto` are macOS's own tools and \
                     this host is not one, so only the tarball was written. Its binary \
                     is the same one the bundle would hold."
                );
                continue;
            }
            bundles.push(one_package(&run, *package)?);
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(out.join(STAGE_DIR));
    outcome?;

    let record = record(runner, &repo, platform, arch, bundles, started)?;
    std::fs::write(out.join(RECORD), record.to_json())
        .map_err(|e| format!("cannot write {}: {e}", out.join(RECORD).display()))?;

    println!();
    for bundle in &record.bundles {
        let archive = out.join(&bundle.archive);
        println!("{platform}: {}, which holds {HOLDS}", archive.display());
        if bundle.texture_lookup_delta.is_none() {
            println!("{UNVERIFIED}");
        }
    }
    Ok(0)
}

/// Assemble, archive, read back and verify one package.
fn one_package(run: &Run, package: Package) -> Result<BundleInfo, String> {
    let (name, archive_file) = match package {
        Package::Plain => (
            bundle_name(run.version, run.platform, run.arch),
            archive_name(run.version, run.platform, run.arch),
        ),
        Package::App => (
            app_bundle_name(run.version, run.arch),
            app_archive_name(run.version, run.arch),
        ),
    };
    let items = match package {
        Package::Plain => layout(run.platform, &run.sources()),
        Package::App => app_package_layout(&run.sources(), run.version)?,
    };
    let stage = run.out.join(STAGE_DIR);
    let root = assemble(&stage, &name, &items)?;
    println!("bundle: {name}, {}", util::count(items.len(), "file"));

    let archive = run.out.join(&archive_file);
    let bytes = match package {
        Package::Plain => write(
            archive_format(run.platform, package),
            &root,
            &name,
            &items,
            &archive,
        )?,
        Package::App => {
            // The linker's ad-hoc seal covers the raw executable only, and a
            // bundle around it reports itself damaged until the bundle too is
            // sealed. No `--deep`: it is deprecated, and there is no nested
            // code here for it to reach.
            sign(run.runner, &root.join(APP_DIR))?;
            ditto_pack(run.runner, &root, &archive)?
        }
    };

    // Walked after signing, because `codesign` writes `_CodeSignature` into the
    // bundle and that is part of what the archive has to carry.
    let assembled = walk(&root)?;
    let archived: Vec<Archived> = read_back(archive_format(run.platform, package), &archive)?
        .into_iter()
        .filter(|entry| !is_apple_metadata(&entry.path))
        .collect();
    verify(&name, &assembled, &archived)?;
    println!(
        "  {archive_file} ({}), {} read back and matched",
        util::format_bytes(bytes),
        util::count(archived.len(), "file")
    );

    let delta = verify_here(run, package, &archive, &name)?;
    Ok(BundleInfo {
        name,
        archive: archive_file,
        entries: assembled.len(),
        texture_lookup_delta: delta,
    })
}

/// Unpack the archive and render from it twice, and answer how far apart the
/// two renders are.
///
/// `None` when nothing ran it, which is what the record carries too, and the
/// reason this takes the flag rather than being called behind one.
fn verify_here(
    run: &Run,
    package: Package,
    archive: &Path,
    name: &str,
) -> Result<Option<f64>, String> {
    if !run.verify {
        println!("  nothing has run this bundle: --verify was not given");
        return Ok(None);
    }
    if Platform::host() != Some(run.platform) {
        return Err(format!(
            "--verify runs the bundle, and this host is not {}: a {} bundle is \
             verified on a {} machine, which for the release pipeline is the \
             runner that built it",
            run.platform, run.platform, run.platform
        ));
    }
    let work = run.out.join(VERIFY_DIR);
    let _ = std::fs::remove_dir_all(&work);
    match package {
        Package::Plain => unpack(archive_format(run.platform, package), archive, &work)?,
        Package::App => ditto_unpack(run.runner, archive, &work)?,
    }
    let root = work.join(name);
    if !root.is_dir() {
        return Err(format!(
            "the archive unpacked to something other than {}, so it does not hold the \
             one directory a bundle is",
            root.display()
        ));
    }
    if package == Package::App {
        // The seal survived the archive and the unpack, which is the whole
        // reason this format is `ditto`'s and not the zip crate's.
        tool(
            run.runner,
            &Cmd::new("codesign").args([
                "--verify".to_owned(),
                "--strict".to_owned(),
                root.join(APP_DIR).to_string_lossy().into_owned(),
            ]),
        )?;
        println!("  codesign --verify --strict passed on the unpacked bundle");
    }

    let exe = match package {
        Package::Plain => root.join(exe_name(run.platform)),
        Package::App => root
            .join(APP_DIR)
            .join("Contents")
            .join("MacOS")
            .join(PACKAGE),
    };
    let delta = render_comparison(run.runner, &exe, &work)?;
    // The render the bundle made travels with it, the way `dist` publishes one,
    // and the unpacked copy does not: a runner uploads this directory whole.
    std::fs::copy(work.join(SMOKE_FILE), run.out.join(SMOKE_FILE))
        .map_err(|e| format!("cannot keep the bundle's own render: {e}"))?;
    let _ = std::fs::remove_dir_all(&work);
    println!("  verified here: the two renders differ by {delta:.2} of a channel step");
    Ok(Some(delta))
}

/// Render from `exe` twice with `work` as the working directory, once against
/// an empty textures directory, and return how far apart the two are.
///
/// The working directory is outside the install on purpose:
/// `resolve_textures_dir` tries a `textures` beside it before walking up from
/// the executable, and it is the walk-up this has to test. A difference under
/// [`TEXTURE_LOOKUP_FLOOR`] is refused, and both renders stay in `work` for
/// whoever reads the refusal.
pub fn render_comparison(runner: &dyn Runner, exe: &Path, work: &Path) -> Result<f64, String> {
    // The empty directory is what makes the grid render a grid: the loader takes
    // the variable's directory when it is one and finds no files in it.
    let empty = work.join(EMPTY_TEXTURES);
    std::fs::create_dir_all(&empty)
        .map_err(|e| format!("cannot create {}: {e}", empty.display()))?;

    let at = |cmd: Cmd| -> Result<(), String> { tool(runner, &cmd).map(|_| ()) };
    let render = |output: &Path| {
        vec![
            "render".to_owned(),
            "--output".to_owned(),
            output.to_string_lossy().into_owned(),
            "--width".to_owned(),
            SMOKE_WIDTH.to_string(),
            "--height".to_owned(),
            SMOKE_HEIGHT.to_string(),
        ]
    };
    let state = work.join("state");
    let base = || {
        Cmd::new(exe.to_string_lossy().into_owned())
            .cwd(work)
            .env("SUNLIT_EARTH_DATA_DIR", state.to_string_lossy())
    };
    at(base().arg("--version"))?;

    let grid = work.join(GRID_FILE);
    at(base()
        .args(render(&grid))
        .env("SUNLIT_EARTH_TEXTURES", empty.to_string_lossy()))?;

    let smoke = work.join(SMOKE_FILE);
    at(base().args(render(&smoke)).unset("SUNLIT_EARTH_TEXTURES"))?;

    let read = |path: &Path| -> Result<Vec<u8>, String> {
        let bytes = std::fs::read(path)
            .map_err(|e| format!("the render left no {}: {e}", path.display()))?;
        match png_size(&bytes) {
            Some((SMOKE_WIDTH, SMOKE_HEIGHT)) => Ok(bytes),
            Some((w, h)) => Err(format!(
                "{} is {w}x{h}, and the render was asked for {SMOKE_WIDTH}x{SMOKE_HEIGHT}",
                path.display()
            )),
            None => Err(format!("{} is not a PNG", path.display())),
        }
    };
    let delta = render_difference(&read(&grid)?, &read(&smoke)?)?;
    if delta < TEXTURE_LOOKUP_FLOOR {
        return Err(grid_refusal(delta, work));
    }
    Ok(delta)
}

/// The record written beside the archives.
fn record(
    runner: &dyn Runner,
    repo: &Path,
    platform: Platform,
    arch: Arch,
    bundles: Vec<BundleInfo>,
    started: std::time::Instant,
) -> Result<BuildInfo, String> {
    let git = git_facts(runner, repo)?;
    let hosted = hosted_info();
    let verified = bundles
        .iter()
        .any(|bundle| bundle.texture_lookup_delta.is_some());
    Ok(BuildInfo {
        format_version: BUILD_INFO_VERSION,
        target: platform.slug().to_owned(),
        arch: arch.slug().to_owned(),
        commit: git.commit,
        describe: git.describe,
        dirty: git.dirty,
        built_utc: util::format_unix_utc(util::now_unix()),
        duration_secs: started.elapsed().as_secs(),
        channel: toolchain::read(repo).map_or_default(|t| t.channel),
        toolchain: host_toolchain(runner),
        verified_in: verified.then(|| hosted.runner_image.clone()),
        builder: Builder::Hosted(hosted),
        linkage: None,
        bundles,
        xtask_version: env!("CARGO_PKG_VERSION").to_owned(),
    })
}

/// What the runner this ran on is, and where its log is.
///
/// The GitHub variables or nothing: run by hand there is no run to link to.
pub fn hosted_info() -> HostedInfo {
    let runner_image = util::env_var("ImageOS").map_or_else(
        || format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        |image| match util::env_var("ImageVersion") {
            Some(version) => format!("{image} {version}"),
            None => image,
        },
    );
    let run_id = util::env_var("GITHUB_RUN_ID");
    let run_url = match (
        util::env_var("GITHUB_SERVER_URL"),
        util::env_var("GITHUB_REPOSITORY"),
        run_id.as_ref(),
    ) {
        (Some(server), Some(repo), Some(id)) => Some(format!("{server}/{repo}/actions/runs/{id}")),
        _ => None,
    };
    HostedInfo {
        runner_image,
        run_id,
        run_url,
    }
}

/// `rustc -vV` and `cargo -V` as this host reports them, in the shape the
/// builder guests write into the same field.
fn host_toolchain(runner: &dyn Runner) -> String {
    let ask = |program: &str, arg: &str| {
        runner
            .capture(&Cmd::new(program).arg(arg))
            .ok()
            .filter(crate::runner::CommandOutput::success)
            .map_or_default(|out| out.stdout.trim().to_owned())
    };
    format!("{}\n{}", ask("rustc", "-vV"), ask("cargo", "-V"))
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests;
