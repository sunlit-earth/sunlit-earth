//! A guest from boot to teardown: the checks before one, the wait until it can
//! be used, the record of it, and what happens to it when something fails.
//!
//! `vm up`, `e2e --target <t>`, `dist` and the build of the suite in a builder
//! guest all come through here, which is what makes an interactive guest and a
//! test guest the same guest.

pub mod explain;
#[cfg(test)]
pub mod fake;
pub mod request;
pub mod screens;

use std::time::Duration;

use crate::guest::job;
use crate::provider::desktop::{Login, SessionType};
use crate::provider::target::{Image, Target};
use crate::provider::{self, Provider};
use crate::runner::Runner;
use crate::store::Store;
use crate::store::inventory::{self, ImageCondition};
use crate::store::manifest::EvalState;
use crate::store::state::{RunState, StartReason};
use crate::util;

use self::request::BootRequest;
use self::screens::place_screens;

/// How long a cold boot may take before the SSH server answers.
pub const BOOT_TIMEOUT: Duration = Duration::from_mins(10);

/// How long the desktop session may take after that.
pub const SESSION_TIMEOUT: Duration = Duration::from_mins(5);

/// A booted guest and the provider that owns it.
pub struct Session<'a> {
    pub provider: Box<dyn Provider + 'a>,
    pub state: RunState,
    pub image: Image,
}

impl Session<'_> {
    /// The operating system in the guest, which is what the guest contract and
    /// the job scripts are written against.
    pub fn target(&self) -> Target {
        self.image.target()
    }

    /// Stop the VM and remove the run state it left behind.
    ///
    /// The record goes only after the teardown succeeded, and a file that
    /// could not be removed is reported rather than swallowed: a leaked
    /// overlay is not cosmetic, because the next boot creates its child with
    /// `New-VHD -Path <existing>` or `qemu-img create <existing>` and both
    /// refuse.
    pub fn tear_down(&self, store: &Store) -> Result<(), String> {
        self.provider.destroy(&self.state)?;

        let problems = remove_run_state(&run_state_paths(store, self.image, &self.state));
        if problems.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "the VM was stopped, but {} could not be removed. The next boot \
                 will refuse to create its overlay until they are gone.",
                problems.join("; ")
            ))
        }
    }

    /// Record the VM, start it, and wait until it can be used.
    ///
    /// Split out of `boot` so that every step from "the VM exists" onwards is
    /// behind one `?`-free boundary: the caller turns any error here into a
    /// teardown or a message, and none of these steps can return quietly.
    ///
    /// The record is written before the VM is started and again afterwards.
    /// Before, because a running VM with no state file is invisible to status
    /// and destroy, and `teardown::plan` would then see an overlay with no VM
    /// behind it and unlink the disk of a live guest. Afterwards, because that
    /// is when the process id and the address exist to record.
    fn bring_up(&mut self, store: &Store) -> Result<(), String> {
        write_state(store, self.image, &self.state)?;

        println!(
            "starting {} on {}",
            self.state.vm_name,
            self.provider.kind().name()
        );
        self.provider.start(&mut self.state)?;
        write_state(store, self.image, &self.state)?;

        println!("waiting for the guest to answer on SSH");
        let elapsed = self.provider.wait_ssh(&self.state, BOOT_TIMEOUT)?;
        println!("  SSH answered after {:.0}s", elapsed.as_secs_f64());

        println!("{}", readiness_wait_line(self.image));
        let elapsed = job::wait_for_session(
            self.provider.as_ref(),
            &self.state,
            self.target(),
            SESSION_TIMEOUT,
        )?;
        println!("{}", readiness_ready_line(self.image, elapsed));
        if self.image == Image::Linux {
            println!("{}", self.check_login()?);
        }
        // Only a Linux guest can have a second screen, and only a Linux guest
        // has the xrandr the placement is written in, so the target is asked
        // rather than inferred from the count.
        let screens = self.state.screen_count();
        if screens > 1 && self.target() == Target::Linux {
            println!(
                "{}",
                place_screens(self.provider.as_ref(), &self.state, screens)
            );
        }
        Ok(())
    }

    /// Whether the session that came up is the one this guest was asked for.
    ///
    /// Read from the `session.env` the session wrote before its ready marker,
    /// which carries `XDG_SESSION_TYPE` and `XDG_CURRENT_DESKTOP` as the session
    /// itself set them. A boot that named nothing is held to the image default,
    /// which is as true there and costs the same.
    fn check_login(&self) -> Result<String, String> {
        let expected = self.state.login().unwrap_or(Login::IMAGE_DEFAULT);
        let path = format!("{}/session.env", provider::GUEST_ROOT_LINUX);
        let unreadable = |why: &str| {
            format!(
                "the session came up, but its {path} could not be read to check \
                 which session it is: {why}"
            )
        };
        let out = self
            .provider
            .exec(&self.state, &format!("cat {path}"))
            .map_err(|e| unreadable(&e))?;
        if !out.success() {
            return Err(unreadable(out.stderr.trim()));
        }
        expected.check_session_env(&out.stdout)?;
        Ok(format!("  the session is {}", expected.label()))
    }

    /// How to reach and get rid of this guest, for when something has gone
    /// wrong and it is still running.
    pub fn reach_hint(&self) -> String {
        let image = self.image;
        format!(
            "  ssh:     cargo xtask vm ssh {image}\n  \
             {console}: cargo xtask vm view {image}\n  \
             down:    cargo xtask vm down {image}",
            console = image.console_label()
        )
    }
}

/// Everything in the store that belongs to the guest a session owns, which is
/// what a teardown removes and the whole of what it removes.
///
/// The overlay comes from the record rather than from the image, because the two
/// providers give it different names and the record is what says which one this
/// guest got. The other three are all the same case: a boot writes them, nothing
/// reads them once the guest that took a copy is gone, and a green run that left
/// one behind left run state under an image with nothing running. The job
/// scratch is the script a command copied into the guest, the hand-over scratch
/// is the Windows launcher staging writes for every guest it stages, and the
/// firmware variables are the per-VM copy a QEMU boot makes, which is every
/// Linux guest and a Windows one under the QEMU cell of the provider matrix.
/// `vm.log` is deliberately not in the list: a failed boot's message quotes its
/// tail and names its path, and deleting it here would make that path a lie.
pub fn run_state_paths(store: &Store, image: Image, state: &RunState) -> [std::path::PathBuf; 5] {
    [
        store.state_file(image),
        state.overlay.clone(),
        store.job_scratch(image),
        store.handover_scratch(image),
        store.firmware_vars(image),
    ]
}

/// Remove them, whether each is a file or a directory, and report what would not
/// go. A path that is not there is not a problem: a teardown of a guest that ran
/// no job is the ordinary case.
fn remove_run_state(paths: &[std::path::PathBuf]) -> Vec<String> {
    let mut problems = Vec::new();
    for path in paths {
        let removed = if path.is_dir() {
            std::fs::remove_dir_all(path)
        } else {
            std::fs::remove_file(path)
        };
        if let Err(e) = removed
            && e.kind() != std::io::ErrorKind::NotFound
        {
            problems.push(format!("{}: {e}", path.display()));
        }
    }
    problems
}

/// What the wait after SSH is waiting for, per image.
///
/// One marker, and what writes it differs: an image with a session writes it
/// from the session that logs on, and the Linux builder from a oneshot unit at
/// boot, because it has no session to write it from and no X server to have one
/// in. Naming a desktop there describes an image nobody built, and a wait that
/// returns in no time at all then reads as a broken guest rather than as the
/// marker being in place before SSH was. The Windows builder is on the other
/// side of that line and says so: it is a differencing child of the desktop
/// image, the marker comes from the logon it inherited, and the six seconds a
/// boot of it spends here are six seconds of a session starting.
pub fn readiness_wait_line(image: Image) -> &'static str {
    if image.has_desktop() {
        "waiting for the desktop session"
    } else {
        "waiting for the guest to be ready for a job"
    }
}

/// The line that closes that wait, with what it cost.
pub fn readiness_ready_line(image: Image, elapsed: Duration) -> String {
    format!(
        "  {} was ready after {:.0}s",
        if image.has_desktop() {
            "the desktop"
        } else {
            "the guest"
        },
        elapsed.as_secs_f64()
    )
}

/// Deal with a guest after something went wrong with it.
///
/// A failure after the boot used to leave a VM running with no message and no
/// hint, which is the worst of both: it holds its memory, it blocks the next
/// run's ports, and nothing said it was there. Either it goes, or it is named
/// along with the command that removes it.
///
/// A guest kept here is kept for the same reason a guest kept after a green run
/// is, so its record goes through [`record_kept`] too: the work it was booted
/// for is over, and a record that still names a run or a build in progress makes
/// `vm down` warn about ending something that stopped when the failure did.
pub fn after_failure(session: &mut Session, store: &Store, keep: bool) -> String {
    if keep {
        record_kept(session, store);
        return format!(
            "{} is still running, because --keep was given.\n{}",
            session.state.vm_name,
            session.reach_hint()
        );
    }
    match session.tear_down(store) {
        Ok(()) => format!("{} was destroyed.", session.state.vm_name),
        Err(e) => format!(
            "{} could not be destroyed ({e}), and is still running.\n{}",
            session.state.vm_name,
            session.reach_hint()
        ),
    }
}

/// The help text an expired evaluation image gets (plan decision 5).
///
/// Expiry is not a hard refusal anywhere else, and it is not one here either:
/// it stops before booting and says how to proceed anyway, because the failure
/// it prevents is flakiness rather than an error.
pub fn expired_help(image: Image, state: EvalState) -> String {
    format!(
        "The {image} golden image's evaluation has expired.\n\n{}\n\n\
         An expired evaluation does not refuse to boot. Windows starts shutting \
         itself down about once an hour, so a run inside it fails in the middle \
         of whatever it was doing rather than failing cleanly. That is why this \
         is checked before booting instead of diagnosed afterwards.\n\n\
         Rebuild it:  cargo xtask vm build-image {image}\n\
         Boot anyway: add --allow-expired-image",
        state.summary()
    )
}

/// The help text a layer whose parent moved gets (plan decision 3).
///
/// Named separately from the other refusals because this is the one that has to
/// say what a layer is: the disk is intact, its own checksum matches, and it is
/// still unreadable, which reads as a bug in the check unless the text explains
/// that a differencing child holds only what its own build changed.
pub fn detached_help(image: Image, detail: &str) -> String {
    format!(
        "the {image} layer is detached from its parent: {detail}.\n\n\
         A layer holds only what its own build changed, so it cannot be read \
         without the disk it was built over. Hyper-V refuses to attach a child \
         whose parent's identifier moved, and qcow2 reads garbage without \
         saying so, which is why this is checked here rather than left to the \
         hypervisor. Nothing can be repaired in place: the blocks the parent \
         used to hold are the ones that are gone.\n\n\
         Rebuild it over the parent that is there now: \
         cargo xtask vm build-image {image}"
    )
}

/// Refuse to boot from an image that cannot produce a trustworthy run.
pub fn check_image(store: &Store, image: Image, allow_expired: bool) -> Result<(), String> {
    let inventory = inventory::scan(store);
    let Some(entry) = inventory.for_image(image) else {
        return Err(format!("nothing is known about the {image} image"));
    };
    let condition = entry.condition(util::now_unix());
    if !condition.blocks_boot() {
        // Every non-blocking condition that is not simply "fine" says so.
        // Passing in silence is what let an image whose age nobody could read
        // boot as though it had been checked.
        match &condition {
            ImageCondition::Ok => {}
            ImageCondition::Stale { .. } => {
                println!(
                    "warning: the {image} image is stale: {}",
                    condition.detail()
                );
                println!(
                    "it still runs; `cargo xtask vm build-image {image}` brings it up to date"
                );
            }
            other => println!(
                "warning: the {image} image is {}: {}",
                other.label(),
                other.detail()
            ),
        }
        return Ok(());
    }
    match condition {
        ImageCondition::Expired { state } if allow_expired => {
            println!("warning: {}", state.summary());
            println!("proceeding because --allow-expired-image was given");
            Ok(())
        }
        ImageCondition::Expired { state } => Err(expired_help(image, state)),
        ImageCondition::Missing => Err(format!(
            "no {image} golden image yet. `cargo xtask vm build-image {image}` builds one."
        )),
        ImageCondition::Unmanifested { detail, .. } => Err(format!(
            "the {image} image has no usable manifest: {detail}.\n\n\
             The manifest is where the build timestamp lives, and that is the \
             only record of when the evaluation licence started running. \
             Without it there is no telling an image with two months left from \
             one that will start shutting itself down mid-run, which is the \
             failure this check exists to prevent.\n\n\
             Rebuild it: cargo xtask vm build-image {image}"
        )),
        ImageCondition::Corrupt { detail } => Err(format!(
            "the {image} golden image does not match its manifest: {detail}. \
             `cargo xtask vm build-image {image}` rebuilds it."
        )),
        ImageCondition::Detached { detail } => Err(detached_help(image, &detail)),
        // Everything else returned above, where `blocks_boot` said so.
        other => Err(format!(
            "the {image} image is not usable: {}",
            other.detail()
        )),
    }
}

/// Refuse to start a second VM (plan decision 7: one at a time), unless one of
/// the two is a builder.
///
/// What the rule protects is a host oversubscribed by two guests each sized for
/// the whole of it, which is a number rather than a principle, so the exemption
/// comes with the number: a boot that proceeds beside another guest names it and
/// says what the two hold together. Two desktop guests are still refused,
/// because that is the pair the rule was written about.
pub fn check_no_other_vm(runner: &dyn Runner, store: &Store, image: Image) -> Result<(), String> {
    let inventory = inventory::scan(store);
    for entry in &inventory.images {
        let Some(state) = &entry.state else { continue };
        let Some(other) = entry.image else { continue };
        if other == image {
            continue;
        }
        let running = provider::for_state(runner, store, state)
            .is_ok_and(|provider| provider.is_running(state));
        if !running {
            continue;
        }
        if may_run_beside(image, other) {
            println!("{}", beside_line(image, other));
            continue;
        }
        let cost = state
            .cost_of_ending()
            .map_or_else(String::new, |cost| format!(", which {cost}"));
        return Err(format!(
            "{} is already running, and this phase runs one VM at a time \
             (plan decision 7: every guest assumes the whole host's memory \
             and cores).\n\
             `cargo xtask vm down {other}` frees it{cost}.",
            state.vm_name
        ));
    }
    Ok(())
}

/// Whether these two images may hold guests at the same time.
///
/// A builder compiles for a guest under test and is not one, so the pair is a
/// compiler beside the thing it compiles for: that is the arrangement a Windows
/// host has had since WSL, where the compiler is a persistent environment beside
/// a guest that is not. Two desktop guests are the pair that oversubscribes a
/// host, and neither of them is holding anything the other needs.
pub fn may_run_beside(booting: Image, other: Image) -> bool {
    booting.is_builder() || other.is_builder()
}

/// The one line a boot prints when it is not the only guest on this host.
///
/// The figures rather than a reassurance, because the host this was measured on
/// is not every host: what makes two guests fine here is 60 GiB, and a smaller
/// machine is the case that breaks. Both come from
/// [`provider::resources_for`](crate::provider::resources_for), so the line
/// cannot drift from what the two guests are given.
pub fn beside_line(booting: Image, other: Image) -> String {
    let total =
        u64::from(provider::resources_for(booting).0) + u64::from(provider::resources_for(other).0);
    format!(
        "{} is up as well, which a builder may be: the two hold {} of this host's \
         memory between them",
        other.vm_name(),
        util::format_bytes(total * 1024 * 1024)
    )
}

/// Save the state file. Called as soon as the VM exists, so that a crash from
/// here on still leaves something `vm status` can see and `vm down` can
/// clean up.
pub fn write_state(store: &Store, image: Image, state: &RunState) -> Result<(), String> {
    let path = store.state_file(image);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    std::fs::write(&path, state.to_json())
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Read the state file, if there is one for a VM of ours.
pub fn load_state(store: &Store, image: Image) -> Option<RunState> {
    let text = std::fs::read_to_string(store.state_file(image)).ok()?;
    RunState::from_json(&text).ok().filter(RunState::is_ours)
}

/// Boot a pristine overlay and wait for it to be usable.
pub fn boot<'a>(
    runner: &'a dyn Runner,
    store: &'a Store,
    image: Image,
    reason: StartReason,
    allow_expired: bool,
    request: BootRequest,
) -> Result<Session<'a>, String> {
    let (login, screens) = request.check(image)?;
    check_image(store, image, allow_expired)?;
    check_no_other_vm(runner, store, image)?;
    clear_stale_state(runner, store, image)?;
    // Whatever the last guest at this address was, its host key is not this
    // guest's: the Linux image generates a fresh set on every boot, and under
    // QEMU both guests answer on the same loopback port. An entry left behind is
    // a remote-host-identification-changed banner on every connection of this
    // run, which is noise that reads like a break-in.
    crate::guest::ssh::forget_host_keys(store);

    let provider = provider::for_image(runner, store, image)?;
    println!("creating a throwaway overlay of the {image} golden image");
    let mut state = provider.create_from_golden(image, reason)?;
    // Recorded before the VM is started, because the provider builds the guest's
    // fw_cfg argument, and its consoles, out of the record rather than out of a
    // parameter. One screen is recorded as no answer, which is what every record
    // written before a guest could have two already carries.
    state.desktop = login.map(|l| l.desktop().flag().to_owned());
    state.session_type = login
        .map(Login::session_type)
        .filter(|t| *t != SessionType::X11)
        .map(|t| t.flag().to_owned());
    state.screens = (screens > 1).then_some(screens);

    // From here the VM exists: for Hyper-V it is registered, for QEMU its
    // overlay is on disk. Everything after this point goes through
    // `after_failure`, so no failure can return while leaving one running.
    let mut session = Session {
        provider,
        state,
        image,
    };
    match session.bring_up(store) {
        Ok(()) => Ok(session),
        Err(e) => {
            println!("{}", after_failure(&mut session, store, false));
            Err(e)
        }
    }
}

/// Take a session over a guest that is already up, without touching it.
///
/// What a build reusing a running builder needs: the record is on disk, the
/// guest is answering, and the only thing missing is the provider that goes with
/// it. Nothing here checks that SSH answers, because the first thing every
/// caller does is ask the guest a question and that answer is the check.
pub fn adopt<'a>(
    runner: &'a dyn Runner,
    store: &'a Store,
    image: Image,
    state: RunState,
) -> Result<Session<'a>, String> {
    let provider = provider::for_state(runner, store, &state)?;
    Ok(Session {
        provider,
        state,
        image,
    })
}

/// Resume a stopped guest: the same overlay, a fresh address, and the wait a
/// boot performs.
///
/// The overlay is deliberately not recreated, which is the whole difference from
/// [`boot`]: what a stopped builder holds is a cargo build directory, and it is
/// the reason the guest was kept rather than destroyed. The address is picked
/// again because a builder may have been stopped for hours, and decision 1 lets
/// other guests take its ports while it was down.
pub fn resume<'a>(
    runner: &'a dyn Runner,
    store: &'a Store,
    image: Image,
    mut state: RunState,
) -> Result<Session<'a>, String> {
    check_no_other_vm(runner, store, image)?;
    // The host key at the port this guest is about to take belongs to whatever
    // was there last, which is the same reason `boot` forgets them.
    crate::guest::ssh::forget_host_keys(store);

    let provider = provider::for_state(runner, store, &state)?;
    provider.readdress(&mut state)?;
    state.stopped = false;
    let mut session = Session {
        provider,
        state,
        image,
    };
    match session.bring_up(store) {
        Ok(()) => Ok(session),
        Err(e) => {
            println!("{}", after_failed_resume(&mut session, store));
            Err(e)
        }
    }
}

/// What a failed resume does, which is nothing destructive.
///
/// [`boot`] tears its guest down on the way out, which is right for an overlay
/// it created three lines earlier and wrong for one it was called to preserve.
/// The failure this exists for is the one the risk section names: decision 2's
/// kill left the guest's filesystem unclean, the resumed guest is running a
/// repair pass, and it has not answered inside [`BOOT_TIMEOUT`]. Powering that
/// off and unlinking the disk throws away the build directory the guest was kept
/// for and starts the repair over, so the guest is left as the failure found it
/// and the message says how to look at it, put it back, or give it up. Deleting
/// a builder's overlay takes the person asking for it.
///
/// The record is the one thing this writes, and only for a guest that is not
/// running: a resume can also fail before the guest exists, at a port the
/// provider could not bind, and a record left saying `stopped: false` would
/// have `vm status` call a resumable builder a crashed one and point at
/// `vm down`, which is the deletion this whole path is avoiding.
fn after_failed_resume(session: &mut Session, store: &Store) -> String {
    let image = session.image;
    let vm_name = session.state.vm_name.clone();
    if session.provider.is_running(&session.state) {
        return resume_left_running(image, &vm_name);
    }
    session.state.stopped = true;
    match write_state(store, image, &session.state) {
        Ok(()) => resume_left_stopped(image, &vm_name),
        Err(e) => format!(
            "{vm_name} did not come back and is not running. Its overlay is \
             untouched, but the record could not be put back to stopped ({e}), so \
             `cargo xtask vm status` will call it crashed. Mind that before \
             running `cargo xtask vm down {image}`, which is what deletes the \
             build directory."
        ),
    }
}

/// A resume whose guest is up and did not answer.
fn resume_left_running(image: Image, vm_name: &str) -> String {
    format!(
        "{vm_name} did not answer, and nothing in it was deleted: it is still \
         running and its overlay is untouched, build directory and all. A resume \
         that takes longer than a cold boot is usually a guest still doing \
         something to itself.\n  \
         ssh:     cargo xtask vm ssh {image}\n  \
         {console}: cargo xtask vm view {image}\n  \
         stop:    cargo xtask vm stop {image} puts it back, and `cargo xtask vm \
         start {image}` tries again\n  \
         down:    cargo xtask vm down {image} gives it up, and the build directory with it",
        console = image.console_label()
    )
}

/// A resume whose guest never came up, put back the way it was found.
fn resume_left_stopped(image: Image, vm_name: &str) -> String {
    format!(
        "{vm_name} did not come up, and it is recorded as stopped again with its \
         overlay untouched. `cargo xtask vm start {image}` tries again, \
         `cargo xtask vm down {image}` gives it up and frees the build directory \
         with it."
    )
}

/// Whether a recorded VM may be taken down to make room for a new one.
///
/// Everything else the xtask boots holds nothing worth keeping, which is the
/// whole of decision 14's lifecycle. An image build is the exception: it is tens
/// of minutes of install whose disk is not an image yet, so taking it down means
/// starting again from the media. A build that is recorded and no longer running
/// is a crashed one, and clearing that away is exactly what clearing is for.
pub fn may_clear(image: Image, reason: StartReason, running: bool) -> Result<(), String> {
    if reason == StartReason::Build && running {
        return Err(format!(
            "an image build is running in the {image} VM, and clearing it away \
             would throw away the install it is partway through.\n\
             Wait for it, or `cargo xtask vm down {image}` to end it deliberately."
        ));
    }
    Ok(())
}

/// What a boot says about the guest it is clearing away to make room.
///
/// A stopped builder is not a leftover: it is a build directory somebody kept,
/// and a boot that discards one in silence is how ten minutes of compile goes
/// missing. This boot wants a pristine overlay and takes it, because that is
/// what `vm up` and `dist` are for, so the line names what is going and the
/// command that would have kept it instead.
fn clearing_line(image: Image, state: &RunState) -> String {
    if state.stopped {
        format!(
            "discarding the stopped {image} guest with the build directory in it; \
             this boot wants a pristine overlay, and `cargo xtask vm start {image}` \
             is what resumes one instead"
        )
    } else {
        format!("clearing the {image} VM left behind by an earlier run")
    }
}

/// Take down whatever an earlier run left recorded for this image.
///
/// The record is removed only once the teardown has succeeded, which is the
/// same rule `teardown::execute` follows and for the same reason: deleting the
/// record of a VM that is still registered makes it invisible to `vm status`
/// and `vm down` for good. That is reachable on a host where the `Hyper-V`
/// cmdlets fail, which is a plain missing group membership away.
pub fn clear_stale_state(runner: &dyn Runner, store: &Store, image: Image) -> Result<(), String> {
    let Some(existing) = load_state(store, image) else {
        return Ok(());
    };

    let provider = provider::for_state(runner, store, &existing).map_err(|e| {
        format!(
            "{} is recorded for {image}, but {e}. The record is left in place \
             rather than deleted; `cargo xtask vm down {image}` clears it.",
            existing.vm_name
        )
    })?;

    may_clear(image, existing.reason, provider.is_running(&existing))?;

    // Said after the decision, not before it: a running build is refused here,
    // and announcing a clearing that is then declined describes something that
    // never happens.
    println!("{}", clearing_line(image, &existing));

    let session = Session {
        provider,
        state: existing,
        image,
    };
    session.tear_down(store).map_err(|e| {
        format!(
            "the {image} VM left behind by an earlier run could not be taken \
             down: {e}\nIts record is kept rather than deleted, because a VM \
             that is still registered and no longer recorded cannot be found \
             again. `cargo xtask vm down {image}` retries this."
        )
    })
}

/// The last thing done to a guest that is being left to a person.
///
/// Turning an enhanced `vmconnect` session on belongs here rather than in the
/// boot or the staging, because it is the one thing a guest with a test suite
/// running in it must not offer: connecting takes over the console session,
/// which is where those tests keep their desktop. `vm up` and `e2e --keep` are
/// the two moments where nothing of ours is running in the guest and somebody
/// is about to look at it.
///
/// Answers whether the guest ended up offering it, and writes that into the
/// record, because `vm view` runs later as its own command and has no other way
/// to know: what it decides from it is whether to answer the connection dialog
/// and what to tell somebody the console will ask them for. So the answer is no
/// for a guest that has no such session to offer at all, and not only for one
/// where turning it on failed: a Linux guest is looked at through VNC, and a
/// record claiming otherwise would have `vm view` promise a blank password for
/// an account that is not in it.
pub fn hand_over(session: &mut Session, store: &Store) -> bool {
    let enhanced_session = match crate::guest::handover::enable_enhanced_session(
        session.provider.as_ref(),
        &session.state,
        session.target(),
    ) {
        Ok(offered) => offered,
        Err(e) => {
            println!("warning: {e}");
            println!("  the basic session still shows the desktop; it cannot be resized");
            false
        }
    };
    session.state.handed_over = enhanced_session;
    record_kept(session, store);
    enhanced_session
}

/// What a guest's record says once the work it was booted for is over.
///
/// The two reasons that describe work in progress become the one that describes
/// a guest waiting for somebody, and everything else is left alone.
pub fn reason_when_kept(reason: StartReason) -> StartReason {
    match reason {
        StartReason::Run | StartReason::Dist => StartReason::Keep,
        other => other,
    }
}

/// Record what a guest is once the command that booted it is finished with it.
///
/// A guest booted for a run and then kept is no longer a run in progress, and
/// `vm status` reads the reason to say why something is still there. Nothing
/// used to write [`StartReason::Keep`] at all, so a kept guest reported itself
/// as a run for as long as it existed.
///
/// A release build is the same case and reaches this at the same moment, once
/// its work is over: leaving it named as one costs more than a stale label,
/// because `StartReason::Dist` carries a `cost_of_ending`, and the teardown the
/// closing text just told a person to run would warn them that it ends a build
/// that finished minutes ago. An image build never reaches here, which is why it
/// is not in the list: nothing hands one over.
pub fn record_kept(session: &mut Session, store: &Store) {
    session.state.reason = reason_when_kept(session.state.reason);
    if let Err(e) = write_state(store, session.image, &session.state) {
        println!("warning: the guest is up, but its record could not be updated: {e}");
        println!(
            "  `cargo xtask vm view {}` may open the wrong console",
            session.image
        );
    }
}

#[cfg(test)]
mod tests;
