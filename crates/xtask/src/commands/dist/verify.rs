//! Running what was built in the desktop guest of the same target, which is a
//! machine that did not build it.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::commands::bundle::layout::Bundled;
use crate::guest::artifacts;
use crate::guest::job;
use crate::provider;
use crate::provider::target::{Image, Target};
use crate::release::render::{
    EMPTY_TEXTURES, GRID_FILE, SMOKE_FILE, SMOKE_HEIGHT, SMOKE_WIDTH, TEXTURE_LOOKUP_FLOOR,
    grid_refusal, read_render, render_difference,
};
use crate::runner::Runner;
use crate::session;
use crate::session::explain::{Prepared, Staging, lifecycle_explainer};
use crate::session::request::BootRequest;
use crate::store::Store;
use crate::store::state::StartReason;
use crate::util;

use super::{Boot, Options, exe_name, keeps_guest};

/// How long the verification render may take.
pub const VERIFY_TIMEOUT: Duration = Duration::from_mins(15);

/// What the verification boot is asked to prove.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verification<'a> {
    /// The bundle, as a user would have it. Two renders of the same scene: one
    /// with `SUNLIT_EARTH_TEXTURES` pointed at a directory the job creates and
    /// leaves empty, which is the procedural grid by construction, and one with
    /// the variable unset, which is the lookup a user's machine does.
    Bundle {
        /// The binary inside the staged bundle.
        exe: &'a str,
        /// The empty directory, which the job makes and nothing fills.
        empty: &'a str,
    },
    /// The loose binary, which is what a run whose checkout holds Git LFS
    /// pointers falls back to (decision 33). There is no second render to
    /// compare against, because there are no textures to find, so this is the
    /// plan's own verification: one render, measured from its own header.
    Loose { exe: &'a str },
}

/// The verification job.
///
/// The same smoke test `ci.yml` runs, for the same reason and with the same
/// check on the result: it asserts the output is a PNG of the size asked for
/// rather than merely a file of non-trivial size. What the bundle adds is the
/// second render, because the first check cannot tell a globe from a grid.
///
/// The job changes directory to the guest root before it runs anything, and that
/// is load-bearing rather than tidiness: `resolve_textures_dir` tries a
/// working-directory-relative `textures` before it walks up from the executable,
/// so a job that ran from inside the bundle would answer with the first branch
/// and leave the walk-up, which is the one a bundle depends on, untested. The
/// guest root has no `textures/` in it, because a bundle run stages none of its
/// own and every boot is a fresh overlay of a golden disk.
pub fn verify_job(target: Target, verification: &Verification) -> String {
    match target {
        Target::Linux => {
            let mut script = format!(
                "#!/usr/bin/env bash\nset -uo pipefail\nexport RUST_BACKTRACE=1\ncd {root}\n",
                root = crate::provider::GUEST_ROOT_LINUX,
            );
            if let Verification::Bundle { empty, .. } = verification {
                let empty = artifacts::shell_quote(empty);
                let _ = write!(script, "rm -rf {empty}\nmkdir -p {empty}\n");
            }
            let exe = artifacts::shell_quote(match verification {
                Verification::Bundle { exe, .. } | Verification::Loose { exe } => exe,
            });
            let _ = writeln!(script, "{exe} --version || exit 1");
            if let Verification::Bundle { empty, .. } = verification {
                let _ = writeln!(
                    script,
                    "SUNLIT_EARTH_TEXTURES={empty} {exe} render \
                     --output \"$SUNLIT_E2E_ARTIFACTS/{GRID_FILE}\" \
                     --width {SMOKE_WIDTH} --height {SMOKE_HEIGHT} || exit 1",
                    empty = artifacts::shell_quote(empty),
                );
            }
            let _ = writeln!(
                script,
                "{exe} render --output \"$SUNLIT_E2E_ARTIFACTS/{SMOKE_FILE}\" \
                 --width {SMOKE_WIDTH} --height {SMOKE_HEIGHT} || exit 1"
            );
            script
        }
        Target::Windows => {
            let mut script = format!(
                "@echo off\r\nset RUST_BACKTRACE=1\r\ncd /d \"{root}\" || exit /b 1\r\n",
                root = crate::provider::GUEST_ROOT_WINDOWS,
            );
            if let Verification::Bundle { empty, .. } = verification {
                let _ = write!(
                    script,
                    "if exist \"{empty}\" rmdir /s /q \"{empty}\"\r\n\
                     mkdir \"{empty}\" || exit /b 1\r\n"
                );
            }
            let exe = match verification {
                Verification::Bundle { exe, .. } | Verification::Loose { exe } => exe,
            };
            let _ = write!(script, "\"{exe}\" --version || exit /b 1\r\n");
            if let Verification::Bundle { empty, .. } = verification {
                let _ = write!(
                    script,
                    "set SUNLIT_EARTH_TEXTURES={empty}\r\n\
                     \"{exe}\" render --output \"%SUNLIT_E2E_ARTIFACTS%\\{GRID_FILE}\" \
                     --width {SMOKE_WIDTH} --height {SMOKE_HEIGHT} || exit /b 1\r\n\
                     set SUNLIT_EARTH_TEXTURES=\r\n"
                );
            }
            let _ = write!(
                script,
                "\"{exe}\" render --output \"%SUNLIT_E2E_ARTIFACTS%\\{SMOKE_FILE}\" \
                 --width {SMOKE_WIDTH} --height {SMOKE_HEIGHT} || exit /b 1\r\n\
                 exit /b 0\r\n"
            );
            script
        }
    }
}

/// What the verification boot found.
#[derive(Debug, Clone)]
pub struct Verified {
    /// The render that goes into the dist directory: the bundle's own, when
    /// there was a bundle.
    pub smoke: PathBuf,
    /// How far it is from the render made against an empty textures directory,
    /// when there was a bundle to compare.
    pub delta: Option<f64>,
}

/// Boot the desktop image, stage what is to be proved, render, and take it down.
#[allow(clippy::too_many_lines)]
pub fn verify_in_desktop(
    runner: &dyn Runner,
    store: &Store,
    desktop: Image,
    exe: &Path,
    bundled: Option<&Bundled>,
    options: Options,
    kept: &mut Option<Image>,
) -> Result<Verified, String> {
    let target = desktop.target();
    println!();
    println!("  verifying it in the {desktop} guest, which did not build it");
    let mut session = session::boot(
        runner,
        store,
        desktop,
        StartReason::Dist,
        options.allow_expired,
        BootRequest::PLAIN,
    )?;

    let outcome = (|| -> Result<Verified, String> {
        let root = provider::guest_root(target);
        let empty = guest_join(target, root, EMPTY_TEXTURES);
        let guest_exe = if let Some(bundled) = bundled {
            println!("  staging the bundle, and nothing else");
            session
                .provider
                .copy_in(&session.state, &bundled.root, &format!("{root}/"))?;
            let staged = guest_join(target, root, &bundled.name);
            let guest_exe = guest_join(target, &staged, exe_name(target));
            if target == Target::Linux {
                // scp carries a file's mode, and the tarball's header is what a
                // user's own unpack reads; this is belt and braces over a
                // directory copy rather than a fix for something observed.
                let _ = session.provider.exec(
                    &session.state,
                    &format!("chmod +x {guest_exe} {staged}/assets/linux/install-user.sh"),
                );
            }
            guest_exe
        } else {
            let bin_dir = provider::guest_bin(target);
            session.provider.copy_in(&session.state, exe, &bin_dir)?;
            let guest_exe = guest_join(target, &bin_dir, exe_name(target));
            if target == Target::Linux {
                let _ = session
                    .provider
                    .exec(&session.state, &format!("chmod +x {guest_exe}"));
            }
            guest_exe
        };
        let verification = if bundled.is_some() {
            Verification::Bundle {
                exe: &guest_exe,
                empty: &empty,
            }
        } else {
            Verification::Loose { exe: &guest_exe }
        };

        let scratch = store.job_scratch(desktop);
        let code = job::run(
            session.provider.as_ref(),
            &session.state,
            target,
            &verify_job(target, &verification),
            &scratch,
            VERIFY_TIMEOUT,
        )?;
        let results = store.results_dir(desktop);
        session.provider.collect_results(
            &session.state,
            &provider::guest_results(target),
            &results,
        )?;
        if let Ok(log) = std::fs::read_to_string(results.join("output.log")) {
            for line in log.lines() {
                println!("    {line}");
            }
        }
        if code != 0 {
            return Err(format!(
                "the binary exited {code} in the {desktop} guest, so it does not run \
                 on a machine that did not build it"
            ));
        }

        let smoke = results.join("artifacts").join(SMOKE_FILE);
        let bytes = read_render(&smoke)?;
        println!(
            "  rendered {SMOKE_WIDTH}x{SMOKE_HEIGHT}, {}",
            util::format_bytes(bytes.len() as u64)
        );

        // Decision 32: a render that never found the textures still produces a
        // 640x360 PNG, so the header check above cannot tell a globe from a
        // grid. This can, and it is what makes the bundle's own texture lookup
        // a tested claim rather than an assumed one.
        let delta = if bundled.is_some() {
            let grid = read_render(&results.join("artifacts").join(GRID_FILE))?;
            let delta = render_difference(&grid, &bytes)?;
            if delta < TEXTURE_LOOKUP_FLOOR {
                return Err(grid_refusal(delta, &results.join("artifacts")));
            }
            println!(
                "  the bundle's own render is {delta:.1} of a channel step from the \
                 grid, so its textures were found"
            );
            Some(delta)
        } else {
            None
        };
        Ok(Verified { smoke, delta })
    })();

    let keep = keeps_guest(
        options,
        Boot {
            target,
            builder: false,
            failed: outcome.is_err(),
        },
    );
    if keep {
        *kept = Some(desktop);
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
                    desktop,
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
            println!("{}", kept_desktop_note(bundled.is_some()));
        }
        Err(_) => println!("{}", session::after_failure(&mut session, store, keep)),
    }
    outcome
}

/// What a kept verification guest has in it.
pub fn kept_desktop_note(bundled: bool) -> String {
    if bundled {
        "The bundle this run wrote is unpacked in the guest's own root, which is \
         what the render was made from."
            .to_owned()
    } else {
        "The binary this run built is in the guest's own bin directory.".to_owned()
    }
}

/// Join two guest path components with the separator that guest's shell wants.
pub fn guest_join(target: Target, base: &str, leaf: &str) -> String {
    match target {
        Target::Windows => format!(r"{base}\{leaf}"),
        Target::Linux => format!("{base}/{leaf}"),
    }
}

#[cfg(test)]
mod tests;
