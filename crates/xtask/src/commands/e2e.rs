//! `cargo xtask e2e --target <host|windows|linux>`.
//!
//! One command for the desktop suite wherever it runs. `--target host` is what
//! `cargo e2e` already does, kept as the same command so the manual real-GPU
//! run and the VM runs are not two different things (retrospective 8.4).

use std::time::Duration;

use clap::ValueEnum;

use crate::guest::artifacts::{self, GuestPaths};
use crate::guest::job;
use crate::provider;
use crate::provider::target::{Image, Target};
use crate::runner::{Cmd, Runner};
use crate::session;
use crate::session::explain::{Prepared, Staging, lifecycle_explainer};
use crate::session::request::BootRequest;
use crate::store;
use crate::store::state::StartReason;

/// Where to run the suite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Where {
    /// This desktop, with its real GPU. What `cargo e2e` does.
    Host,
    /// The Windows guest: the whole suite.
    Windows,
    /// The Linux guest: the whole suite, minus the cases its session cannot exercise.
    Linux,
}

impl Where {
    pub fn guest(self) -> Option<Target> {
        match self {
            Self::Host => None,
            Self::Windows => Some(Target::Windows),
            Self::Linux => Some(Target::Linux),
        }
    }
}

/// How long the suite may take inside a guest.
///
/// Above the suite's own budget, which is what makes a stuck case report the
/// signal it was waiting for rather than the job reporting that it ran out of
/// time. Adding up every wait in `tests/e2e.rs` at its full budget comes to
/// about 82 minutes on Linux and 60 on Windows, against a real Windows guest
/// run of 519 seconds: the sum is an upper bound no run approaches, and the
/// margin over it is deliberate, because the cost of a timeout that is too
/// short is a false failure and the cost of one too long is waiting.
pub fn job_timeout(target: Target) -> Duration {
    match target {
        Target::Windows => Duration::from_mins(75),
        Target::Linux => Duration::from_mins(90),
    }
}

/// The Slint backend the Windows guest runs the app with.
///
/// A Hyper-V guest's synthetic display adapter offers no OpenGL, and Windows
/// ships no software implementation of it, so Slint's default winit renderer
/// (femtovg, which is GL) has nothing to initialize: the app dies with
/// "Could not locate glCreateShader symbol" before its event loop starts, and
/// every windowed case then times out waiting for the first frame. WARP covers
/// wgpu and not this, because WARP is a Direct3D adapter and Slint asks for GL.
///
/// `winit-software` keeps the winit event loop, which is what the windowed cases
/// are about, and swaps the renderer for Slint's CPU one: the same choice for
/// Slint that WARP already is for wgpu in this guest. Slint parses the value as
/// `<event loop>-<renderer>`, so this selects the software renderer by name
/// rather than falling back to it; `renderer-software` is one of the crate's
/// default features, so the renderer is compiled in.
///
/// The Linux guest needs no equivalent: Mesa is a software GL implementation
/// and llvmpipe answers there, which is the same reason that guest has a GPU
/// story for wgpu at all.
pub const WINDOWS_SLINT_BACKEND: &str = "winit-software";

/// The job script that runs the suite inside a guest.
///
/// `--test-threads=1` on top of the suite's own `#[serial]` attributes: a guest
/// has one desktop session, and two windowed tests sharing it is not a race
/// worth having.
///
/// Both jobs opt the wallpaper case in. That case replaces the desktop wallpaper
/// of whatever machine runs it, which is the whole reason it is opt-in: a
/// throwaway guest is the one place where doing so costs nothing. The Linux job
/// used to leave it out because there was no Linux setter to exercise; there is
/// one now, per desktop, and the guest boots one of the four the setter table
/// covers, which is what makes those four observed rather than reviewed.
///
/// `SUNLIT_EARTH_TEXTURES` appears only when the textures were staged. The
/// render case samples the Sahara and the Atlantic, so it needs the real map;
/// pointing the app at a directory that is not there would make it fall back to
/// the procedural grid anyway, and saying so would then be a lie in the script.
pub fn job_script(target: Target, paths: &GuestPaths) -> String {
    match target {
        Target::Linux => format!(
            "#!/usr/bin/env bash\n\
             set -uo pipefail\n\
             {swaysock}\
             export SUNLIT_EARTH_BIN={app}\n\
             export SUNLIT_EARTH_E2E_FIXTURES={fixtures}\n\
             export SUNLIT_EARTH_E2E_WALLPAPER=1\n\
             export SUNLIT_EARTH_E2E_AUTOSTART=1\n\
             {textures}\
             export RUST_BACKTRACE=1\n\
             {harness} --ignored --test-threads=1 --nocapture\n",
            app = artifacts::shell_quote(&paths.app),
            fixtures = artifacts::shell_quote(&paths.fixtures),
            textures = paths.textures.as_ref().map_or_else(String::new, |dir| {
                format!(
                    "export SUNLIT_EARTH_TEXTURES={}\n",
                    artifacts::shell_quote(dir)
                )
            }),
            harness = artifacts::shell_quote(&paths.harness),
            swaysock = LINUX_SWAYSOCK,
        ),
        Target::Windows => format!(
            "@echo off\r\n\
             set SUNLIT_EARTH_BIN={app}\r\n\
             set SUNLIT_EARTH_E2E_FIXTURES={fixtures}\r\n\
             set SUNLIT_EARTH_E2E_WALLPAPER=1\r\n\
             set SUNLIT_EARTH_E2E_AUTOSTART=1\r\n\
             {textures}\
             set SLINT_BACKEND={backend}\r\n\
             set RUST_BACKTRACE=1\r\n\
             \"{harness}\" --ignored --test-threads=1 --nocapture\r\n\
             exit /b %ERRORLEVEL%\r\n",
            app = paths.app,
            fixtures = paths.fixtures,
            textures = paths.textures.as_ref().map_or_else(String::new, |dir| {
                format!("set SUNLIT_EARTH_TEXTURES={dir}\r\n")
            }),
            backend = WINDOWS_SLINT_BACKEND,
            harness = paths.harness,
        ),
    }
}

/// sway's IPC socket, for a suite started over SSH under a sway session.
///
/// A process sway starts inherits `SWAYSOCK`; the suite is started by the job
/// runner from `session.env`, which the image's session marker writes without
/// it, so `swaymsg` in the app would find no sway to talk to. The socket is
/// `sway-ipc.<uid>.<pid>.sock` in the runtime directory, and a session other
/// than sway has none, which leaves the variable unset.
const LINUX_SWAYSOCK: &str = "if [ -z \"${SWAYSOCK:-}\" ]; then\n  \
     for sock in \"${XDG_RUNTIME_DIR:-/run/user/$(id -u)}\"/sway-ipc.*.sock; do\n    \
     [ -S \"${sock}\" ] && export SWAYSOCK=\"${sock}\"\n  \
     done\n\
     fi\n";

/// The app's variables a guest run passes on from the host's environment, so
/// that one run can steer the app the way a user of that session could:
/// `SUNLIT_EARTH_WALLPAPER_SETTER=swaybg cargo xtask e2e --target linux
/// --desktop sway` runs the suite with the setter forced.
pub const FORWARDED: [&str; 1] = ["SUNLIT_EARTH_WALLPAPER_SETTER"];

/// `script` with every [`FORWARDED`] variable `lookup` has a value for set
/// before the suite starts. Blank is unset, as everywhere else.
pub fn forward(target: Target, script: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let lines: String = FORWARDED
        .iter()
        .filter_map(|name| {
            let value = lookup(name).filter(|value| !value.trim().is_empty())?;
            Some(match target {
                Target::Linux => format!("export {name}={}\n", artifacts::shell_quote(&value)),
                Target::Windows => format!("set {name}={value}\r\n"),
            })
        })
        .collect();
    let before = match target {
        Target::Linux => "export RUST_BACKTRACE=1\n",
        Target::Windows => "set RUST_BACKTRACE=1\r\n",
    };
    script.replacen(before, &format!("{lines}{before}"), 1)
}

/// Run the suite.
pub fn run(
    runner: &dyn Runner,
    location: Where,
    keep: bool,
    allow_expired: bool,
    request: BootRequest,
) -> Result<u8, String> {
    match location.guest() {
        None if request.desktop.is_some() => Err(
            "--desktop chooses a session in the Linux guest; a run on this host \
             uses the desktop you are sitting in front of"
                .to_owned(),
        ),
        None if request.session_type.is_some() => Err(
            "--session-type chooses a session in the Linux guest; a run on this \
             host uses the session you are sitting in"
                .to_owned(),
        ),
        None if request.screens != 1 => Err(
            "--screens chooses how many screens the Linux guest gets; a run on \
             this host uses the monitors you are sitting in front of"
                .to_owned(),
        ),
        None => run_on_host(runner),
        Some(target) => run_in_guest(runner, target, keep, allow_expired, request),
    }
}

/// The desktop run, which is `cargo e2e` under another name.
fn run_on_host(runner: &dyn Runner) -> Result<u8, String> {
    println!("running the desktop e2e suite on this host");
    println!("windows will open and close; leave the desktop alone while it runs");
    let cmd = Cmd::new("cargo")
        // The same arguments the guest job uses, so that a case behaving
        // differently in the two places is the guest's doing rather than the
        // command line's. --nocapture matters: several cases print the figures
        // that are the reason for running them.
        .args([
            "test",
            "--test",
            "e2e",
            "--",
            "--ignored",
            "--test-threads=1",
            "--nocapture",
        ])
        .cwd(store::repo_root());
    let code = runner
        .stream(&cmd)
        .map_err(|e| format!("cannot run cargo: {e}"))?;
    Ok(u8::try_from(code).unwrap_or(1))
}

/// The VM run: boot a pristine overlay, copy the binaries in, run the suite in
/// the console session, pull the results back, and destroy it.
fn run_in_guest(
    runner: &dyn Runner,
    target: Target,
    keep: bool,
    allow_expired: bool,
    request: BootRequest,
) -> Result<u8, String> {
    // The suite runs in the desktop image of that operating system, which is
    // the only one of its two images with a session to run windowed tests in.
    let image = Image::desktop(target);

    // Both are usage errors, and both are answered before anything is built,
    // created or even looked up. `boot` checks them again, which is where they
    // belong for every other caller, but that is on the far side of the build
    // below: `--target windows --screens 2` used to compile the workspace for
    // minutes before saying that guest has one head.
    request.check(image)?;

    let store = store::store()?;
    let started = std::time::Instant::now();
    // Built before anything is created. The provider matrix has a hypervisor for
    // every cell, which is not the same as this host being able to produce the
    // binaries to put in one, and finding that out after a boot means a guest
    // running with nothing to run in it. On a host whose builder is a guest of
    // its own this is also the only order that works, because only one guest
    // runs at a time.
    let built = artifacts::build(runner, &store, target, allow_expired)?;

    let mut session = session::boot(
        runner,
        &store,
        image,
        StartReason::Run,
        allow_expired,
        request,
    )?;

    // From here on the VM exists, so no failure may return without saying what
    // happened to it.
    let paths = match artifacts::stage(&store, &session, &built) {
        Ok(paths) => paths,
        Err(e) => {
            println!("{}", session::after_failure(&mut session, &store, keep));
            return Err(e);
        }
    };

    println!("running the suite in the guest's console session");
    let script = forward(target, &job_script(target, &paths), |name| {
        std::env::var(name).ok()
    });
    for name in FORWARDED {
        if let Ok(value) = std::env::var(name)
            && !value.trim().is_empty()
        {
            println!("passing {name}={value} to the suite");
        }
    }
    let scratch = store.job_scratch(image);
    let code = job::run(
        session.provider.as_ref(),
        &session.state,
        target,
        &script,
        &scratch,
        job_timeout(target),
    );

    let results = store.results_dir(image);
    let collected = session.provider.collect_results(
        &session.state,
        &provider::guest_results(target),
        &results,
    );

    if let Ok(log) = std::fs::read_to_string(results.join("output.log")) {
        println!("--- the guest's output ---");
        print!("{log}");
        println!("--- end ---");
    }

    // Diagnose before tearing down, while the guest can still answer. An
    // expired evaluation is the failure that otherwise reads as flakiness, so
    // it gets to name itself.
    if code.is_err()
        && image.has_eval_expiry()
        && let Ok(out) = session.provider.exec(&session.state, "slmgr /xpr")
    {
        println!("licence state in the guest: {}", out.stdout.trim());
    }

    if keep {
        // The run is over, so the console session is nobody's any more and the
        // guest can offer the enhanced session that would have taken it.
        let enhanced_session = session::hand_over(&mut session, &store);
        println!(
            "{}",
            lifecycle_explainer(
                image,
                Prepared {
                    staged: Staging::Done,
                    console: session.provider.kind(),
                    enhanced_session
                }
            )
        );
    } else if let Err(e) = session.tear_down(&store) {
        // Reported with the way out, not as a bare warning: a VM that would
        // not go away holds its memory and the ports the next run needs.
        println!(
            "warning: {} could not be destroyed: {e}",
            session.state.vm_name
        );
        println!("{}", session.reach_hint());
    }

    if let Err(e) = collected {
        println!("warning: the results could not be collected: {e}");
    }

    let code = code?;
    println!();
    println!(
        "the {target} guest finished the suite with exit code {code} after {:.0}s",
        started.elapsed().as_secs_f64()
    );
    println!("results: {}", results.display());
    Ok(u8::from(code != 0))
}

#[cfg(test)]
mod tests;
