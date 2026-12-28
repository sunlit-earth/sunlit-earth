//! The VM lifecycle commands: `up`, `ssh`, `view`, `status`, `down`, `purge`,
//! guest-contract smoke test.

use std::time::Duration;

use crate::commands::status;
use crate::commands::teardown::{self, Selection};
use crate::guest::job;
use crate::provider;
use crate::provider::target::{HostOs, Image, Target};
use crate::runner::Runner;
use crate::session::explain::{Prepared, Staging, keep_command, lifecycle_explainer};
use crate::session::request::BootRequest;
use crate::session::{
    after_failure, boot, hand_over, load_state, record_kept, resume, write_state,
};
use crate::store;
use crate::store::inventory;
use crate::store::state::{RunState, StartReason};
use crate::util;

/// Why `vm start` and `vm stop` are for the builder images only (decision 5).
///
/// The refusal quotes the reason rather than hiding behind "unsupported": every
/// boot of a desktop guest is a pristine overlay, and that is what makes a
/// result from one worth having. A resumed overlay is not pristine.
pub fn persistence_refusal(image: Image) -> String {
    format!(
        "the {image} image is one the e2e suite runs in, and every guest of one is \
         a pristine overlay: that is what makes a result from it worth having, and \
         a guest resumed from where it was left is not that. It is the same \
         argument that keeps a compiler out of this image.\n\
         `cargo xtask vm down {image}` ends it and the next `cargo xtask vm up \
         {image}` boots a clean one. The builders are what `vm stop` and \
         `vm start` are for, because what a builder keeps is a build directory."
    )
}

/// `vm stop`: end a builder guest and keep everything in it.
pub fn stop(runner: &dyn Runner, image: Image) -> Result<u8, String> {
    if !image.is_builder() {
        return Err(persistence_refusal(image));
    }
    let store = store::store()?;
    let mut state = load_state(&store, image).ok_or_else(|| no_record(image))?;
    let provider = provider::for_state(runner, &store, &state)?;

    let stopped = provider.stop(&state)?;
    state.stopped = true;
    write_state(&store, image, &state)?;
    println!(
        "{}",
        stopped_line(
            image,
            &state.vm_name,
            stopped,
            std::fs::metadata(&state.overlay).ok().map(|m| m.len())
        )
    );
    Ok(0)
}

/// `vm start`: resume a stopped builder guest.
pub fn start(runner: &dyn Runner, image: Image) -> Result<u8, String> {
    if !image.is_builder() {
        return Err(persistence_refusal(image));
    }
    let store = store::store()?;
    let state = load_state(&store, image).ok_or_else(|| no_record(image))?;
    let provider = provider::for_state(runner, &store, &state)?;
    if provider.is_running(&state) {
        println!(
            "{} is already running; `cargo xtask vm ssh {image}` is a shell in it",
            state.vm_name
        );
        return Ok(0);
    }
    let session = resume(runner, &store, image, state)?;
    println!(
        "{} is up again, with what it was holding; `cargo xtask vm stop {image}` \
         puts it back",
        session.state.vm_name
    );
    Ok(0)
}

/// What `vm stop` and `vm start` say when there is nothing recorded to act on.
fn no_record(image: Image) -> String {
    format!(
        "no {image} VM is recorded, so there is nothing to stop or resume. \
         `cargo xtask vm up {image}` boots one."
    )
}

/// The one line a stop prints.
///
/// It says what the stop kept as well as what it freed, because a kept overlay
/// is gigabytes and the command that reclaims it is the one thing a person who
/// never runs it will wish they had been told.
fn stopped_line(
    image: Image,
    vm_name: &str,
    stopped: provider::Stopped,
    overlay_bytes: Option<u64>,
) -> String {
    let overlay = overlay_bytes.map_or_else(
        || "its overlay stays".to_owned(),
        |bytes| format!("its overlay stays, {} of it", util::format_bytes(bytes)),
    );
    let what = match stopped {
        provider::Stopped::ShutDown => "is stopped: the memory is back and",
        // Worth its own sentence rather than a shrug: the overlay this kept is
        // the reason the command exists, and the next start of it opens with a
        // repair pass that nobody asked for and nothing else would explain.
        provider::Stopped::Killed => "would not shut down and was killed: the memory is back and",
        provider::Stopped::WasNotRunning => "was not running; it is recorded as stopped and",
    };
    let repair = if stopped == provider::Stopped::Killed {
        " Its filesystem was not closed, so the next start begins with a repair pass."
    } else {
        ""
    };
    format!(
        "{vm_name} {what} {overlay}.{repair} \
         `cargo xtask vm start {image}` resumes it, `cargo xtask vm down {image}` \
         frees it."
    )
}

/// What to say about a guest that is recorded and not running.
///
/// The two cases want opposite advice, which is why the record says which is
/// which: a stopped builder is resumed, and a crashed guest is cleared away.
fn not_running_hint(image: Image, state: &RunState) -> String {
    if state.stopped {
        format!(
            "{} is stopped. `cargo xtask vm start {image}` resumes it with what \
             it was holding.",
            state.vm_name
        )
    } else {
        format!(
            "{} is recorded but not running. `cargo xtask vm down {image}` clears \
             it and `cargo xtask vm up {image}` starts a fresh one.",
            state.vm_name
        )
    }
}

/// Whether a boot of this image puts the current binaries in the guest.
///
/// Every image the suite runs in, and no builder. A builder is not a guest the
/// suite runs in, and on a host that compiles the suite in this very image the
/// build would leave a stopped guest that the boot then discards to make its
/// pristine overlay: ten minutes spent putting a test harness where nothing
/// runs it, and the build directory thrown away with the guest.
pub fn stages_binaries(image: Image) -> bool {
    !image.is_builder()
}

/// `vm up`.
pub fn up(
    runner: &dyn Runner,
    image: Image,
    allow_expired: bool,
    request: BootRequest,
) -> Result<u8, String> {
    // A usage error is answered before the build it would otherwise waste.
    request.check(image)?;
    let store = store::store()?;
    // Built before anything is created, because it decides what this boot is: a
    // guest carrying the current binaries, or the golden image itself to look
    // at. A compile error therefore costs no boot at all.
    //
    // A host that cannot build them still boots: `vm up` is for looking at a
    // guest, and a Linux host that has just spent an hour building the Windows
    // image has every reason to boot it. `e2e` refuses that case instead,
    // because a suite with nothing to run is not a run.
    let built = if stages_binaries(image) {
        match crate::guest::artifacts::usable_builder(
            &store,
            HostOs::current(),
            image.target(),
            allow_expired,
        ) {
            Ok(_) => Some(crate::guest::artifacts::build(
                runner,
                &store,
                image.target(),
                allow_expired,
            )?),
            Err(reason) => {
                println!("nothing of ours goes into this guest: {reason}");
                println!("it boots as the image built it");
                None
            }
        }
    } else {
        None
    };

    let mut session = boot(
        runner,
        &store,
        image,
        StartReason::Up,
        allow_expired,
        request,
    )?;
    // Decision 14: an interactive guest carries the current binaries, exactly
    // as a test run would, so `vm up` and `e2e --keep` land in the same place.
    let staged = match &built {
        Some(built) => {
            if let Err(e) = crate::guest::artifacts::stage(&store, &session, built) {
                // Keep the guest: `vm up` is for looking at one, and a guest
                // that booted is still worth having even if the binaries did
                // not arrive.
                println!("{}", after_failure(&mut session, &store, true));
                return Err(e);
            }
            Staging::Done
        }
        None if !stages_binaries(image) => Staging::Skipped,
        None => Staging::Impossible,
    };
    let enhanced_session = hand_over(&mut session, &store);
    println!(
        "{}",
        lifecycle_explainer(
            session.image,
            Prepared {
                staged,
                console: session.provider.kind(),
                enhanced_session
            }
        )
    );
    Ok(0)
}

/// `vm ssh`.
pub fn ssh(runner: &dyn Runner, image: Image, extra: &[String]) -> Result<u8, String> {
    let store = store::store()?;
    let state = load_state(&store, image).ok_or_else(|| {
        format!("no {image} VM is recorded. `cargo xtask vm up {image}` starts one.")
    })?;
    let provider = provider::for_state(runner, &store, &state)?;
    if !provider.is_running(&state) {
        return Err(not_running_hint(image, &state));
    }
    let remote = if extra.is_empty() {
        None
    } else {
        Some(extra.join(" "))
    };
    let ssh_target = provider.ssh_target(&state);
    // Without this the child gets a closed stdin, and `vm ssh` is then a shell
    // nobody can type into: the keystrokes sit unread in the terminal's own
    // buffer, unechoed, and only appear once the process finally exits. That is
    // what it looked like when this was reported, and the appearance of a
    // frozen terminal was the symptom.
    let cmd = crate::guest::ssh::ssh_command(&ssh_target, remote.as_deref()).interactive();
    if remote.is_none() {
        println!(
            "opening a shell on {} ({}:{}); `exit` or Ctrl-D leaves it",
            state.vm_name, ssh_target.host, ssh_target.port
        );
    }
    let code = runner
        .stream(&cmd)
        .map_err(|e| format!("cannot run ssh: {e}"))?;
    Ok(u8::try_from(code).unwrap_or(1))
}

/// `vm view`.
pub fn view(runner: &dyn Runner, image: Image) -> Result<u8, String> {
    let store = store::store()?;
    let state = load_state(&store, image).ok_or_else(|| {
        format!(
            "no {image} VM is running. `cargo xtask vm up {image}` starts one, \
             and `{keep}` leaves the aftermath of a run to look at.",
            keep = keep_command(image),
        )
    })?;
    let provider = provider::for_state(runner, &store, &state)?;
    if !provider.is_running(&state) {
        return Err(format!(
            "there is no console to attach to: {}",
            not_running_hint(image, &state)
        ));
    }
    // The advice about how to use a console belongs to whichever provider
    // opened it: none of the enhanced-session warning means anything to
    // somebody looking at a VNC framebuffer.
    println!("{}", provider.view(&state)?);
    Ok(0)
}

/// `vm status`, with liveness filled in from the providers.
pub fn status(runner: &dyn Runner) -> Result<u8, String> {
    let store = store::store()?;
    let mut inventory = inventory::scan(&store);
    for entry in &mut inventory.images {
        if let Some(state) = &entry.state {
            entry.running = provider::for_state(runner, &store, state)
                .ok()
                .map(|p| p.is_running(state));
        }
    }
    print!("{}", status::render(&inventory, util::now_unix()));
    Ok(0)
}

/// `vm down`: end the guest, keep everything that took time to build.
pub fn down(runner: &dyn Runner, selection: Selection) -> Result<u8, String> {
    tear_down(runner, selection, teardown::Scope::RUN_STATE, true)
}

/// `vm purge`: delete what is on disk, after asking.
pub fn purge(
    runner: &dyn Runner,
    selection: Selection,
    scope: teardown::Scope,
    force: bool,
) -> Result<u8, String> {
    tear_down(runner, selection, scope, force)
}

/// The shared half. `confirmed` is what `--force` sets and what `down` is
/// always allowed to assume: it deletes only state the next boot recreates.
fn tear_down(
    runner: &dyn Runner,
    selection: Selection,
    scope: teardown::Scope,
    confirmed: bool,
) -> Result<u8, String> {
    let store = store::store()?;
    let inventory = inventory::scan(&store);
    let plan = teardown::plan(&store, &inventory, selection, scope);
    print!("{}", plan.render());
    if plan.is_empty() {
        return Ok(0);
    }
    if !confirmed && !teardown::confirm(&teardown::confirmation_prompt(&plan)) {
        println!("nothing was deleted");
        return Ok(0);
    }
    // Asked unconditionally. Whether there is anything to stop is the
    // provider's question to answer, and answering it here by consulting
    // `is_running` first is what let a registered but powered-off Hyper-V VM
    // keep its registration while its disk was deleted out from under it.
    let outcome = teardown::execute(&plan, &|state| {
        provider::for_state(runner, &store, state)?.destroy(state)
    });
    print!("{}", teardown::render_outcome(&outcome, scope));
    Ok(u8::from(!outcome.problems.is_empty()))
}

/// The guest-contract smoke test: boot, run a trivial job, collect it, destroy.
///
/// This is where the contract is proved and where boot and poll timings get
/// calibrated, deliberately separate from the e2e suite so that a failure here
/// means the plumbing and a failure there means the product.
pub fn smoke(
    runner: &dyn Runner,
    image: Image,
    keep: bool,
    request: BootRequest,
) -> Result<u8, String> {
    let store = store::store()?;
    let started = std::time::Instant::now();
    let mut session = boot(runner, &store, image, StartReason::Run, false, request)?;

    let script = smoke_script(image);

    println!("running a trivial job through the guest contract");
    let scratch = store.job_scratch(image);
    // From here on the VM exists, so `?` would leave it running unannounced.
    let code = match job::run(
        session.provider.as_ref(),
        &session.state,
        image.target(),
        &script,
        &scratch,
        Duration::from_mins(5),
    ) {
        Ok(code) => code,
        Err(e) => {
            println!("{}", after_failure(&mut session, &store, keep));
            return Err(e);
        }
    };

    let results = store.results_dir(image);
    if let Err(e) = session.provider.collect_results(
        &session.state,
        &provider::guest_results(image.target()),
        &results,
    ) {
        println!("{}", after_failure(&mut session, &store, keep));
        return Err(e);
    }

    println!();
    println!(
        "the job exited {code} after {:.0}s total",
        started.elapsed().as_secs_f64()
    );
    println!("results are in {}", results.display());
    if let Ok(log) = std::fs::read_to_string(results.join("output.log")) {
        println!("--- output.log ---");
        print!("{log}");
        println!("--- end ---");
    }

    if keep {
        // Nothing was staged in this guest and nothing was handed over: the
        // smoke test proves the guest contract and leaves the guest as it found
        // it, so the text says what is actually in there.
        record_kept(&mut session, &store);
        println!(
            "{}",
            lifecycle_explainer(
                image,
                Prepared::bare(&store, session.provider.kind(), image.target())
            )
        );
    } else if let Err(e) = session.tear_down(&store) {
        // The same shape as the other three teardown sites: name the VM and
        // say how to reach it, because it is still there.
        println!(
            "warning: {} could not be destroyed: {e}",
            session.state.vm_name
        );
        println!("{}", session.reach_hint());
    } else {
        println!(
            "{} is destroyed and the overlay is gone",
            session.state.vm_name
        );
    }
    Ok(u8::from(code != 0))
}

/// The trivial job the smoke test runs.
///
/// What it asks the guest differs by what the guest has. A builder of either
/// target is asked for its toolchain, which is the thing that makes it one and
/// the thing a `dist` run refuses without. The Debian desktop image is asked to
/// prove there is an X server the job can reach, which is the half of the
/// contract a builder cannot have; the Windows desktop image is asked neither,
/// because its job runs from the console session or it does not run at all, so
/// getting this far is the proof. Asking a question of the wrong image prints a
/// command-not-found line that reads as a defect in the image.
pub fn smoke_script(image: Image) -> String {
    match image.target() {
        Target::Windows => format!(
            "@echo off\r\n\
             echo sunlit-e2e smoke\r\n\
             hostname\r\n\
             whoami\r\n\
             echo %SUNLIT_E2E_ARTIFACTS%\r\n\
             {probe}\
             echo smoke > %SUNLIT_E2E_ARTIFACTS%\\smoke.txt\r\n",
            probe = if image.is_builder() {
                "\"%USERPROFILE%\\.cargo\\bin\\cargo.exe\" -V || exit /b 1\r\n"
            } else {
                ""
            },
        ),
        Target::Linux => format!(
            "#!/usr/bin/env bash\n\
             set -eux\n\
             echo 'sunlit-e2e smoke'\n\
             hostname\n\
             id\n\
             echo \"DISPLAY=$DISPLAY\"\n\
             {probe}\
             echo smoke > \"$SUNLIT_E2E_ARTIFACTS/smoke.txt\"\n",
            probe = if image.is_builder() {
                "\"$HOME/.cargo/bin/cargo\" -V\n"
            } else {
                "xdpyinfo -display \"$DISPLAY\" | head -3\n"
            },
        ),
    }
}

#[cfg(test)]
mod tests;
