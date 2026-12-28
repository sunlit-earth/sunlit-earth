//! Building the guest's binaries on the host, and getting them in.
//!
//! Plan decision 8: build on the host, copy the artifacts in. A Windows host
//! builds the Windows guest's binaries natively and the Linux guest's through
//! WSL.
//!
//! The WSL distribution is Ubuntu 22.04 and the guest is now Debian 13, so the
//! two are no longer the same userland. What has to hold is only the direction:
//! glibc is backwards compatible, so a binary linked against the older one runs
//! against the newer, and Ubuntu 22.04's glibc 2.35 is comfortably the older of
//! the pair. The reverse would not work, which is why the builder is the old
//! distribution and not the guest.

use std::path::{Path, PathBuf};

use crate::commands::vm::Session;
use crate::guest::cargo_json::{self, Artifact};
use crate::guest::handover;
use crate::provider;
use crate::provider::target::{HostOs, Image, Target};
use crate::runner::{Cmd, Runner};
use crate::store::inventory::ImageCondition;
use crate::store::{self, Store};

/// The Cargo package and test target the suite lives in.
pub const PACKAGE: &str = "sunlit-earth";
pub const TEST_TARGET: &str = "e2e";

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

/// The flat texture files the app resolves, the Moon and the Milky Way, and
/// therefore the ones the guest needs beside the cube.
///
/// `resolve_textures` in the app names these two, and nothing else connects
/// the two crates, so `the_staged_textures_are_the_ones_the_app_asks_for`
/// reads that function and asserts both are still spelled this way.
pub const TEXTURE_FILES: [&str; 2] = ["lroc_color_poles_1k.jxl", "milkyway_2020_4k.jxl"];

/// What an empty texture file is: not a pointer, which has a few hundred bytes
/// to say what it stands for, but a copy that stopped before it wrote anything.
fn empty(name: &str) -> String {
    format!(
        "{name} is empty, which neither an asset nor a Git LFS pointer is; an interrupted copy leaves one"
    )
}

/// Smaller than any real asset here and far larger than a Git LFS pointer.
const TEXTURE_MIN_BYTES: u64 = 64 * 1024;

/// Whether a textures directory holds the assets or something that only looks
/// like them.
///
/// `textures/**` is Git LFS, and a checkout without the objects leaves pointer
/// files of a couple of hundred bytes, which are there as far as anything that
/// only asks whether the file exists is concerned. Staging those would be worse
/// than staging nothing: the app would fail to decode them, and a failed decode
/// leaves the slot without a texture for the rest of the run. Size is what
/// tells the two apart, since the smaller of the two real assets is over
/// 250 KiB.
pub fn textures_verdict(sizes: [Option<u64>; TEXTURE_FILES.len()]) -> Result<(), String> {
    for (name, size) in TEXTURE_FILES.iter().zip(sizes) {
        match size {
            None => return Err(format!("there is no {name} in it")),
            Some(0) => return Err(empty(name)),
            Some(bytes) if bytes < TEXTURE_MIN_BYTES => {
                return Err(format!(
                    "{name} is {bytes} bytes, which is a Git LFS pointer rather than \
                     the asset; `git lfs pull` fetches it"
                ));
            }
            Some(_) => {}
        }
    }
    Ok(())
}

/// The core's spelling of the cube files, compiled into this crate from the
/// core's own source, since the two crates share no dependency.
#[path = "../../../sunlit-core/src/assets/cube_names.rs"]
mod cube_names;

/// The cube files relative to the textures directory: `day/2004MM/<face>.jxl`
/// for the twelve months, then `night/` and `mask/`.
pub fn cube_texture_files() -> Vec<String> {
    cube_names::all_files()
}

/// Everything a bundle carries under `textures/`: the two flat maps and the
/// cube.
pub fn bundle_texture_files() -> Vec<String> {
    TEXTURE_FILES
        .iter()
        .map(|name| (*name).to_owned())
        .chain(cube_texture_files())
        .collect()
}

/// Whether a file is a Git LFS pointer, which no cube face is small enough to
/// be mistaken for by size alone.
fn is_lfs_pointer(path: &Path) -> bool {
    use std::io::Read;
    const PREFIX: &[u8] = b"version https://git-lfs.github.com/spec/v1";
    let mut head = Vec::with_capacity(PREFIX.len());
    std::fs::File::open(path)
        .and_then(|file| file.take(PREFIX.len() as u64).read_to_end(&mut head))
        .is_ok_and(|_| head == PREFIX)
}

/// What is wrong with the cube files in a textures directory, if anything.
pub fn cube_verdict(dir: &Path) -> Result<(), String> {
    for name in cube_texture_files() {
        let path = dir.join(&name);
        match std::fs::metadata(&path) {
            Err(_) => return Err(format!("there is no {name} in it")),
            Ok(meta) if meta.len() == 0 => return Err(empty(&name)),
            Ok(_) if is_lfs_pointer(&path) => {
                return Err(format!(
                    "{name} is a Git LFS pointer rather than the asset; `git lfs pull` fetches it"
                ));
            }
            Ok(_) => {}
        }
    }
    Ok(())
}

/// The repository's textures directory, if it is worth copying in.
///
/// Reports what it decided either way, because the render case samples the
/// Sahara and the Atlantic: with the assets it tests the real map, and without
/// them it tests the procedural grid and says so, which is the same thing that
/// happens to `cargo e2e` on a host in this state.
pub fn host_textures(repo: &Path) -> Option<PathBuf> {
    match textures_present(repo) {
        Ok(dir) => Some(dir),
        Err(why) => {
            println!("not staging {}: {why}", repo.join("textures").display());
            println!("  the guest will render the procedural grid, as this host would");
            None
        }
    }
}

/// The same question without the commentary, for a caller with its own to make:
/// the two flat maps and every cube face.
///
/// `dist` and `bundle` ask it about the release bundle rather than about
/// staging, and what they have to say when the answer is no is decision 33's
/// sentence rather than this one's. The globe is drawn from the cube, so a
/// directory without every face is one the render case would see the
/// procedural grid in.
pub fn textures_present(repo: &Path) -> Result<PathBuf, String> {
    let dir = repo.join("textures");
    // An array rather than a vector, so the sizes and the names cannot get
    // out of step with each other.
    let sizes = TEXTURE_FILES.map(|name| std::fs::metadata(dir.join(name)).ok().map(|m| m.len()));
    textures_verdict(sizes)?;
    cube_verdict(&dir).map(|()| dir)
}

/// The `cargo` invocation that builds the suite without running it.
pub fn build_args() -> Vec<String> {
    vec![
        "test".to_owned(),
        "--no-run".to_owned(),
        "--locked".to_owned(),
        "--message-format=json".to_owned(),
        "-p".to_owned(),
        PACKAGE.to_owned(),
        "--test".to_owned(),
        TEST_TARGET.to_owned(),
    ]
}

/// The command line that builds the Linux binaries inside WSL.
///
/// `CARGO_TARGET_DIR` points into the distribution's own filesystem, which is
/// the arrangement README.md documents: two platforms' artifacts do not collide
/// in a shared `target/`, they accumulate, and the directory ends up holding
/// both.
pub fn wsl_build_command(distro: &str, repo_wsl_path: &str) -> Cmd {
    let script = format!(
        "cd {repo} && CARGO_TARGET_DIR=$HOME/sunlit-target cargo {args}",
        repo = shell_quote(repo_wsl_path),
        args = build_args().join(" ")
    );
    Cmd::new("wsl.exe").args([
        "-d".to_owned(),
        distro.to_owned(),
        "--".to_owned(),
        "bash".to_owned(),
        "-lc".to_owned(),
        script,
    ])
}

/// `wslpath`, which is the only reliable translation between the two path
/// worlds and ships inside the distribution.
pub fn wslpath_command(distro: &str, flag: &str, path: &str) -> Cmd {
    Cmd::new("wsl.exe").args([
        "-d".to_owned(),
        distro.to_owned(),
        "--".to_owned(),
        "wslpath".to_owned(),
        flag.to_owned(),
        wsl_arg(path),
    ])
}

/// Prepare a Windows path to be passed to a program inside WSL.
///
/// `wsl.exe` marshals the Windows command line into a Linux argv and treats a
/// backslash as an escape while doing it, so `C:\Workspace` arrives as
/// `C:Workspace` and `wslpath` then fails on a path that looked correct going
/// in. Both Windows and `wslpath` accept forward slashes, so converting is
/// simpler and less fragile than escaping. Measured on Windows 11 with WSL
/// 2.7.11: forward slashes and doubled backslashes both work, single
/// backslashes do not.
pub fn wsl_arg(path: &str) -> String {
    path.replace('\\', "/")
}

/// Single-quote a value for `sh`.
pub fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

/// What compiles a guest's binaries on this host.
///
/// Every cell of the matrix has an answer, and two of the four are not this
/// host's own toolchain. Cross-compiling is what none of them is: it would mean
/// mingw-w64 or a Windows SDK on one side and a second glibc on the other, a
/// second target triple, and a second set of link-time problems. Compiling on
/// the operating system the binaries are for keeps one triple and one linker,
/// and both sidecars are things `vm setup` and `vm build-image` already make.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Builder {
    /// The host's own cargo.
    Native,
    /// The WSL distribution `vm setup` registered: a Windows host building the
    /// Linux guest's binaries, against an older glibc than the guest's, which
    /// is the direction that works.
    Wsl,
    /// A builder guest of the target's own operating system, booted for the
    /// build and taken down again: a Linux host building the Windows guest's
    /// binaries. The same image `dist` compiles a release binary in.
    Guest(Image),
}

/// Which of the three this host uses for `target`, without asking whether it is
/// ready to be used.
///
/// Asked before anything is created, because the answer does not depend on the
/// VM and finding out afterwards means a booted guest with nothing to run in it.
/// `build` goes through the same function, so the check and the attempt cannot
/// disagree about what is possible.
pub fn builder_for(host: HostOs, target: Target) -> Result<Builder, String> {
    match (host, target) {
        (HostOs::Windows, Target::Windows) | (HostOs::Linux, Target::Linux) => Ok(Builder::Native),
        (HostOs::Windows, Target::Linux) => Ok(Builder::Wsl),
        (HostOs::Linux, Target::Windows) => Ok(Builder::Guest(Image::builder(target))),
        _ => Err(format!(
            "a {} host cannot build binaries for a {target} guest",
            host.name()
        )),
    }
}

/// The same, and whether what it names can be used right now.
///
/// The one thing that can be missing is a builder image, which is a
/// `vm build-image` away rather than a fact about the host, so the refusal names
/// it. What reads this is the caller that has to choose between building and
/// booting a guest with nothing in it, so the error is a sentence about why
/// nothing will be staged rather than a failure.
///
/// `allow_expired` accepts a builder image whose evaluation licence has run
/// out, as `--allow-expired-image` does for the guest the binaries are for.
pub fn usable_builder(
    store: &Store,
    host: HostOs,
    target: Target,
    allow_expired: bool,
) -> Result<Builder, String> {
    let builder = builder_for(host, target)?;
    if let Builder::Guest(image) = builder {
        let inventory = crate::store::inventory::scan(store);
        let condition = inventory
            .for_image(image)
            .map(|entry| entry.condition(crate::util::now_unix()));
        match condition {
            Some(condition) if !condition.blocks_boot() => {}
            Some(ImageCondition::Expired { .. }) if allow_expired => {}
            Some(condition) => {
                let anyway = if matches!(condition, ImageCondition::Expired { .. }) {
                    ", and --allow-expired-image builds in it as it is"
                } else {
                    ""
                };
                return Err(format!(
                    "the {target} guest's binaries are built in the {image} guest on a \
                     {host} host, and that image is {}: {}. \
                     `cargo xtask vm build-image {image}` makes it{anyway}",
                    condition.label(),
                    condition.detail(),
                    host = host.name(),
                ));
            }
            None => {
                return Err(format!(
                    "the {target} guest's binaries are built in the {image} guest on a \
                     {host} host, and nothing is known about that image. \
                     `cargo xtask vm build-image {image}` makes it",
                    host = host.name(),
                ));
            }
        }
    }
    Ok(builder)
}

/// Pick the two executables out of what Cargo reported.
pub fn select(artifacts: &[Artifact]) -> Result<(PathBuf, PathBuf), String> {
    let app = cargo_json::bin(artifacts, PACKAGE)
        .ok_or_else(|| format!("cargo built no {PACKAGE} binary"))?;
    let harness = cargo_json::test_binary(artifacts, TEST_TARGET)
        .ok_or_else(|| format!("cargo built no {TEST_TARGET} test harness"))?;
    Ok((app.executable.clone(), harness.executable.clone()))
}

/// Build the binaries a target's guest needs.
pub fn build(
    runner: &dyn Runner,
    store: &Store,
    target: Target,
    allow_expired: bool,
) -> Result<HostArtifacts, String> {
    let repo = store::repo_root();
    let fixtures = repo
        .join("crates")
        .join("sunlit-app")
        .join("tests")
        .join("fixtures");

    let textures = host_textures(&repo);

    let host = HostOs::current();
    let builder = usable_builder(store, host, target, allow_expired)?;

    match builder {
        Builder::Native => {
            println!("building the e2e suite for the {target} guest (a few minutes if cold)");
            let (app, harness) = build_natively(runner, &repo)?;
            Ok(HostArtifacts {
                app,
                harness,
                fixtures,
                textures,
            })
        }
        Builder::Wsl => build_in_wsl(runner, store, &repo, fixtures, textures),
        Builder::Guest(image) => build_in_guest(
            runner,
            store,
            image,
            &repo,
            fixtures,
            textures,
            allow_expired,
        ),
    }
}

/// Build the suite with the host's own cargo, and answer with the application
/// and the harness.
fn build_natively(runner: &dyn Runner, repo: &Path) -> Result<(PathBuf, PathBuf), String> {
    // stdout is the JSON this parses; stderr is cargo's progress, and that goes
    // to the terminal, because the alternative is several silent minutes that
    // look like a hang.
    let out = runner
        .capture(&Cmd::new("cargo").args(build_args()).cwd(repo).show_stderr())
        .map_err(|e| format!("cannot run cargo: {e}"))?;
    if !out.success() {
        return Err(build_failure(&out.stdout, "building the e2e suite failed"));
    }
    select(&cargo_json::parse_artifacts(&out.stdout))
}

/// The archive of the working tree a builder guest compiles.
///
/// Not `git archive HEAD`, which is what `dist` sends and rightly: a release
/// bundle is a commit, and this is whatever is being edited right now.
/// `git ls-files --cached --others --exclude-standard` is that tree: tracked
/// files with their working-tree content, plus new files that are not ignored,
/// which is what makes an edit that has not been committed reach the guest that
/// compiles it. `.gitignore` keeps `target/` out, and the pathspec keeps the
/// textures out, which are Git LFS and not needed to build.
///
/// `--transform` puts everything under `src/`, the prefix `dist`'s archive uses
/// and the one the job extracts. GNU tar and a pipeline are safe here because
/// this path exists for one host: a Linux one.
pub fn worktree_archive_script(output: &Path) -> String {
    format!(
        "set -euo pipefail\n\
         git ls-files -z --cached --others --exclude-standard -- ':!textures' \
         | tar --null --files-from - --transform 's,^,src/,' --create --file {output}\n",
        output = shell_quote(&output.to_string_lossy())
    )
}

/// The job that builds the suite inside a Windows builder guest.
///
/// The same cargo invocation the host would run, with the JSON on a file in the
/// results directory rather than on a pipe: the host reads it afterwards to
/// learn which two executables to bring back, because the harness carries a
/// hash in its name that only cargo knows. Everything else is what `dist`'s
/// build job does for the same guest, minus the release profile and the linkage
/// checks.
///
/// One difference from that job is load-bearing rather than incidental: the
/// extraction keeps the archive's modification times, where `dist` extracts with
/// `-m` and discards them. Cargo's freshness check for the crates in this
/// workspace is mtime-based, so files stamped with the extraction time are files
/// cargo rebuilds, and that is the expensive tail: `sunlit-core`, the Slint macro
/// expansion, the app and the final link. It costs nothing in a guest that is
/// destroyed afterwards, which is `dist`'s case, and it costs the whole benefit
/// of a build directory that outlives one run, which is this one's.
pub fn guest_build_job(channel: &str) -> String {
    let root = crate::provider::GUEST_ROOT_WINDOWS;
    let target_dir = crate::commands::dist::GUEST_TARGET_DIR;
    let libclang = crate::commands::build_layer::LIBCLANG_DIR;
    let args = build_args().join(" ");
    format!(
        "@echo off\r\n\
         set ROOT={root}\r\n\
         set CARGO_NET_RETRY=5\r\n\
         set CARGO_TERM_COLOR=never\r\n\
         set LIBCLANG_PATH={libclang}\r\n\
         set CARGO_TARGET_DIR=%ROOT%\\{target_dir}\r\n\
         set CARGO=%USERPROFILE%\\.cargo\\bin\\cargo.exe\r\n\
         set RUSTUP=%USERPROFILE%\\.cargo\\bin\\rustup.exe\r\n\
         \"%RUSTUP%\" toolchain install {channel} --profile minimal || exit /b 1\r\n\
         if exist \"%ROOT%\\src\" rmdir /s /q \"%ROOT%\\src\"\r\n\
         tar.exe -xf \"%ROOT%\\src.tar\" -C \"%ROOT%\" || exit /b 1\r\n\
         cd /d \"%ROOT%\\src\" || exit /b 1\r\n\
         \"%CARGO%\" +{channel} {args} > \"%SUNLIT_E2E_ARTIFACTS%\\{CARGO_JSON}\" || exit /b 1\r\n\
         exit /b 0\r\n"
    )
}

/// Where the job leaves cargo's machine-readable output, inside the results
/// directory that comes back to the host.
pub const CARGO_JSON: &str = "cargo.json";

/// What the build found in the store when it went looking for its builder.
///
/// The three cases want three different things done and two different things
/// done afterwards, which is why this is a value rather than a pair of booleans
/// at the call site.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    /// A guest of this image is up: somebody left it that way, and it stays that
    /// way.
    Running,
    /// A guest of this image is stopped, holding the build directory that makes
    /// this build a link rather than a compile. It is resumed and stopped again.
    Stopped,
    /// Nothing usable is recorded: no guest, or one a crash left behind, which
    /// `boot` clears away. What this build boots is left stopped rather than
    /// destroyed, so the next one finds the second case.
    Absent,
}

/// Which of the three a record and its liveness describe (plan decision 6).
///
/// A crashed guest reads as `Absent` on purpose: it is registered, it is not
/// running, and nothing in it can be trusted to be a build directory, which is
/// the opposite treatment from a guest that was stopped deliberately.
pub fn found_from(state: Option<&crate::store::state::RunState>, running: bool) -> Found {
    match state {
        Some(_) if running => Found::Running,
        Some(state) if state.stopped => Found::Stopped,
        _ => Found::Absent,
    }
}

/// Whether the builder is left stopped once the build in it is over.
///
/// Goal 6 in both directions: a guest somebody left running keeps running, and
/// one this command brought up goes to stopped rather than to destroyed, because
/// what it holds by then is the reason the next build is a link. So everything
/// except a guest that was already running ends stopped.
pub fn stop_after_build(found: Found) -> bool {
    found != Found::Running
}

/// Build the guest's binaries in a builder guest of its own operating system,
/// and bring the two executables back.
///
/// The build happens before the desktop guest boots rather than inside `stage`,
/// which used to be forced by the one-VM-at-a-time rule and is now a matter of
/// order: the binaries have to exist before there is a guest to put them in.
fn write_worktree_archive(
    runner: &dyn Runner,
    store: &Store,
    builder: Image,
    repo: &Path,
) -> Result<(PathBuf, u64), String> {
    let archive = crate::commands::dist::archive_path(store, builder);
    if let Some(parent) = archive.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let _ = std::fs::remove_file(&archive);
    let out = runner
        .capture(
            &Cmd::new("bash")
                .args(["-c".to_owned(), worktree_archive_script(&archive)])
                .cwd(repo),
        )
        .map_err(|e| format!("cannot run bash: {e}"))?;
    if !out.success() {
        return Err(format!(
            "archiving the working tree failed: {}",
            out.stderr.trim()
        ));
    }
    let bytes = std::fs::metadata(&archive)
        .map(|meta| meta.len())
        .map_err(|e| format!("no archive at {}: {e}", archive.display()))?;
    Ok((archive, bytes))
}

/// The guest this build runs in, and what it was before the build found it.
///
/// Three ways in, and only one of them creates anything: a guest that is up is
/// taken over, a stopped one is resumed with everything in it, and anything else
/// is a boot. What makes the third case worth telling apart is decision 6, since
/// it is the one whose guest this command has to put somewhere afterwards.
fn builder_session<'a>(
    runner: &'a dyn Runner,
    store: &'a Store,
    builder: Image,
    allow_expired: bool,
) -> Result<(Session<'a>, Found), String> {
    let existing = crate::commands::vm::load_state(store, builder);
    let running = existing.as_ref().is_some_and(|state| {
        crate::provider::for_state(runner, store, state)
            .is_ok_and(|provider| provider.is_running(state))
    });
    let found = found_from(existing.as_ref(), running);
    let session = match (found, existing) {
        (Found::Running, Some(state)) => {
            println!("  the {builder} guest is already up; building in it as it stands");
            crate::commands::vm::adopt(runner, store, builder, state)?
        }
        (Found::Stopped, Some(state)) => {
            println!("  resuming the stopped {builder} guest, with its build directory");
            crate::commands::vm::resume(runner, store, builder, state)?
        }
        _ => crate::commands::vm::boot(
            runner,
            store,
            builder,
            crate::store::state::StartReason::Suite,
            allow_expired,
            crate::commands::vm::BootRequest::PLAIN,
        )?,
    };
    Ok((session, found))
}

fn build_in_guest(
    runner: &dyn Runner,
    store: &Store,
    builder: Image,
    repo: &Path,
    fixtures: PathBuf,
    textures: Option<PathBuf>,
    allow_expired: bool,
) -> Result<HostArtifacts, String> {
    let target = builder.target();
    let pinned = crate::guest::toolchain::pinned()?;
    let (archive, bytes) = write_worktree_archive(runner, store, builder, repo)?;

    println!(
        "building the e2e suite for the {target} guest in the {builder} guest, \
         because this host has no {target} toolchain"
    );
    println!(
        "  the working tree is {} of source, not HEAD: what is staged is what is \
         in the tree now",
        crate::util::format_bytes(bytes)
    );

    let (session, found) = builder_session(runner, store, builder, allow_expired)?;

    // From here the guest exists, so nothing may return without deciding what
    // becomes of it.
    let outcome = (|| -> Result<HostArtifacts, String> {
        let probe = session.provider.exec(
            &session.state,
            &crate::commands::dist::toolchain_probe(target),
        )?;
        if !probe
            .stdout
            .contains(crate::commands::dist::TOOLCHAIN_MARKER)
        {
            return Err(crate::commands::dist::missing_toolchain(builder));
        }
        session.provider.copy_in(
            &session.state,
            &archive,
            &crate::commands::dist::guest_archive(target),
        )?;
        let _ = std::fs::remove_file(&archive);

        println!("  building; cargo's own output follows");
        let mut tail = crate::guest::job::OutputTail::new();
        let code = crate::guest::job::run_watching(
            session.provider.as_ref(),
            &session.state,
            target,
            &guest_build_job(&pinned.channel),
            &store.job_scratch(builder),
            crate::commands::dist::BUILD_TIMEOUT,
            Some(&mut tail),
        )?;
        let results = store.results_dir(builder);
        session.provider.collect_results(
            &session.state,
            &crate::provider::guest_results(target),
            &results,
        )?;
        if code != 0 {
            return Err(guest_build_failure(builder, code, &results));
        }

        // The JSON names guest paths, which is what `copy_out` wants: the two
        // executables are the only things worth bringing back, and the harness
        // is the reason this is read at all, since cargo puts a hash in its
        // name.
        let json = std::fs::read_to_string(results.join("artifacts").join(CARGO_JSON))
            .map_err(|e| format!("the build wrote no {CARGO_JSON}: {e}"))?;
        let (app, harness) = select(&cargo_json::parse_artifacts(&json))?;

        let staging = store.build_dir(builder).join("artifacts");
        std::fs::create_dir_all(&staging)
            .map_err(|e| format!("cannot create {}: {e}", staging.display()))?;
        let mut local = Vec::new();
        for remote in [&app, &harness] {
            let remote = remote.to_string_lossy();
            let to = staging.join(guest_leaf(&remote));
            session.provider.copy_out(&session.state, &remote, &to)?;
            local.push(to);
        }
        println!("  the binaries are back in {}", staging.display());

        Ok(HostArtifacts {
            app: local[0].clone(),
            harness: local[1].clone(),
            fixtures,
            textures,
        })
    })();

    if stop_after_build(found) {
        leave_stopped(store, session, builder);
    }
    outcome
}

/// Put the builder back where the build found it, or one better than it found
/// it: stopped, with everything in it.
///
/// A stop that failed is a warning rather than a failure of the build, whose
/// binaries are already on the host by then. What it costs is a guest still
/// holding memory, so the message names it and how to reach it, the same way
/// every other site that leaves a guest up does.
/// What the build says about the builder it is putting away.
///
/// The stop happens where nobody is looking, at the end of a build whose output
/// the person is reading instead, so the line has to carry the difference on its
/// own: a builder that shut itself down makes the next build a link, and one
/// that was killed makes it a repair pass first. Both keep the build directory,
/// which is why both are worth leaving stopped.
pub fn left_stopped_line(vm_name: &str, how: crate::provider::Stopped) -> String {
    if how == crate::provider::Stopped::Killed {
        return format!(
            "{vm_name} would not shut down and was killed; its build directory is \
             there, but the disk was not closed, so the next build in it repairs \
             the filesystem before it compiles"
        );
    }
    format!(
        "{vm_name} is stopped with its build directory in it; the next build in \
         it resumes rather than compiles"
    )
}

fn leave_stopped(store: &Store, mut session: crate::commands::vm::Session, builder: Image) {
    match session.provider.stop(&session.state) {
        Ok(how) => {
            session.state.stopped = true;
            if let Err(e) = crate::commands::vm::write_state(store, builder, &session.state) {
                println!("warning: the guest is stopped, but its record still says otherwise: {e}");
                return;
            }
            println!("  {}", left_stopped_line(&session.state.vm_name, how));
        }
        Err(e) => {
            println!(
                "warning: {} could not be stopped: {e}",
                session.state.vm_name
            );
            println!("{}", session.reach_hint());
        }
    }
}

/// Print what the compiler said, and say what failed.
///
/// The diagnostics are on stdout as JSON rather than on the terminal, because
/// the build is asked for `--message-format=json` so that the executables can be
/// found afterwards. Without this a failed build says only that it could not
/// compile, over an error count nothing accounts for.
fn build_failure(stdout: &str, what: &str) -> String {
    let diagnostics = cargo_json::rendered_diagnostics(stdout);
    if diagnostics.is_empty() {
        return format!("{what}; the output above says why");
    }
    println!();
    for diagnostic in &diagnostics {
        println!("{}", diagnostic.trim_end());
    }
    format!(
        "{what}: {count} the compiler reported, printed above",
        count = crate::util::count(diagnostics.len(), "diagnostic"),
    )
}

/// The same for a build in a builder guest, whose JSON came back as a file.
fn guest_build_failure(builder: Image, code: i32, results: &Path) -> String {
    let json =
        std::fs::read_to_string(results.join("artifacts").join(CARGO_JSON)).unwrap_or_default();
    let what = format!("building the e2e suite in the {builder} guest exited {code}");
    format!(
        "{}; {} has what the job wrote",
        build_failure(&json, &what),
        results.display()
    )
}

/// Build the Linux binaries in WSL and copy them onto the Windows filesystem.
///
/// Copying inside the distribution rather than reaching into it from Windows
/// avoids the `\\wsl$` share entirely: `/mnt/c` is already the same disk, so a
/// plain `cp` lands the files somewhere the Windows `scp` can read.
fn build_in_wsl(
    runner: &dyn Runner,
    store: &Store,
    repo: &Path,
    fixtures: PathBuf,
    textures: Option<PathBuf>,
) -> Result<HostArtifacts, String> {
    let distro = crate::host::facts::WSL_DISTRO;
    let repo_wsl = wslpath(runner, distro, "-u", &repo.to_string_lossy())?;

    // Says whose userland this is, because the distribution named here is not
    // the guest's and reads as though it were: what makes it the right builder
    // is being older than the guest rather than being the same as it.
    println!(
        "building the e2e suite for the linux guest in {distro}, an older \
         userland than the guest's (a few minutes if cold)"
    );
    let out = runner
        .capture(&wsl_build_command(distro, &repo_wsl).show_stderr())
        .map_err(|e| format!("cannot run wsl.exe: {e}"))?;
    if !out.success() {
        return Err(build_failure(
            &out.stdout,
            &format!("building the Linux e2e suite in {distro} failed"),
        ));
    }
    let (app, harness) = select(&cargo_json::parse_artifacts(&out.stdout))?;

    let staging = store.build_dir(Image::Linux).join("artifacts");
    std::fs::create_dir_all(&staging)
        .map_err(|e| format!("cannot create {}: {e}", staging.display()))?;
    let staging_wsl = wslpath(runner, distro, "-u", &staging.to_string_lossy())?;

    let copy = Cmd::new("wsl.exe").args([
        "-d".to_owned(),
        distro.to_owned(),
        "--".to_owned(),
        "bash".to_owned(),
        "-lc".to_owned(),
        format!(
            "cp {app} {harness} {dest}/",
            app = shell_quote(&app.to_string_lossy()),
            harness = shell_quote(&harness.to_string_lossy()),
            dest = shell_quote(&staging_wsl)
        ),
    ]);
    let out = runner
        .capture(&copy)
        .map_err(|e| format!("cannot run wsl.exe: {e}"))?;
    if !out.success() {
        return Err(format!(
            "copying the Linux binaries out of {distro} failed: {}",
            out.stderr.trim()
        ));
    }

    Ok(HostArtifacts {
        app: staging.join(file_name(&app)),
        harness: staging.join(file_name(&harness)),
        fixtures,
        // The repository half, not the distribution's: `scp` runs on Windows
        // here and reads the same files the Windows host does.
        textures,
    })
}

/// The last component of a path the *guest* spelled.
///
/// `Path::file_name` is the host's answer, and on a Linux host asking it about
/// `C:\\sunlit-e2e\\cargo-target\\debug\\sunlit-earth.exe` returns the whole string:
/// a backslash is an ordinary character there. Nothing that came out of a
/// Windows guest's cargo can go through the host's path rules, so this splits on
/// both separators itself.
fn guest_leaf(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_owned()
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_default(|n| n.to_string_lossy().into_owned())
}

fn wslpath(runner: &dyn Runner, distro: &str, flag: &str, path: &str) -> Result<String, String> {
    let out = runner
        .capture(&wslpath_command(distro, flag, path))
        .map_err(|e| format!("cannot run wsl.exe: {e}"))?;
    if !out.success() {
        return Err(format!(
            "wslpath could not translate {path}: {}",
            out.stderr.trim()
        ));
    }
    Ok(out.trimmed().to_owned())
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
