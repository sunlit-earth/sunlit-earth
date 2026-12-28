//! `cargo xtask vm down` and `vm purge`: the cleanup pair to `vm status`.
//!
//! Plan decision 13, under the names the developer using it asked for. `down`
//! ends a guest and deletes its run state, which is cheap and never costs an
//! image rebuild. `purge` deletes what is on disk: the golden image, the
//! converted VHDX, the manifest, the build leftovers, and the cached
//! installation media, which is the disk-space recovery path. Flags narrow a
//! purge to one of those; on its own it means all of them, and it asks first.
//!
//! Both commands share one planner, because they differ only in [`Scope`].
//!
//! Selecting what to delete is a pure function, because the cost of getting it
//! wrong is somebody else's virtual machine. Nothing outside the image store is
//! ever deleted, and nothing without the `sunlit-e2e-` prefix is ever stopped.

use std::fmt::Write as _;
use std::io::{BufRead, Write as _WriteIo};
use std::path::PathBuf;

use crate::provider::target::Image;
use crate::store::Store;
use crate::store::inventory::{FileInfo, Inventory};
use crate::store::state::{RunState, StartReason};
use crate::util::format_bytes;

/// What a teardown deletes.
///
/// The three parts have very different costs to lose: run state is recreated by
/// the next boot, an image is a build of tens of minutes, and the installation
/// media is a 6.6 GB download. So they are separable, and `down` is exactly the
/// cheapest one.
///
/// Independent answers to independent questions, and additive, which is what
/// makes "none of them" mean all of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scope {
    /// The guest itself, its throwaway overlay, and its run state.
    pub vm: bool,
    /// The golden image, its manifest, Packer's build leftovers, and the build
    /// cache an older `dist` may have left for it.
    pub image: bool,
    /// Cached installation media, which is the Windows evaluation ISO.
    pub iso: bool,
}

impl Scope {
    /// What `vm down` does.
    pub const RUN_STATE: Self = Self {
        vm: true,
        image: false,
        iso: false,
    };

    /// What `vm purge` does when nothing narrows it.
    pub const EVERYTHING: Self = Self {
        vm: true,
        image: true,
        iso: true,
    };

    /// A purge's flags. None of them means all of it, which is the documented
    /// default and the reason the flags are additive rather than exclusive.
    pub fn from_flags(vm: bool, image: bool, iso: bool) -> Self {
        if vm || image || iso {
            Self { vm, image, iso }
        } else {
            Self::EVERYTHING
        }
    }

    /// Whether a running guest has to be stopped for this scope.
    ///
    /// Its overlay is obviously held open by it, and so, for `Hyper-V`, is the
    /// golden image its differencing child was made from. Media is the one that
    /// depends on what the guest is: a booted test guest has long finished with
    /// the ISO, and a build VM has both DVDs attached for the whole install, so
    /// deleting the media under one means deleting a file Windows has open.
    /// Windows refuses that and the refusal is reported, but a purge that has
    /// to be run twice for a reason nothing explained is not the answer either,
    /// so a media purge ends a build first.
    pub fn needs_the_vm_stopped(self, reason: Option<StartReason>) -> bool {
        self.vm || self.image || (self.iso && reason == Some(StartReason::Build))
    }

    /// The parts, in words, for a prompt or a report.
    pub fn label(self) -> String {
        let parts: Vec<&str> = [
            self.vm.then_some("the VM and its run state"),
            self.image.then_some("the golden image"),
            self.iso.then_some("the installation media"),
        ]
        .into_iter()
        .flatten()
        .collect();
        match parts.as_slice() {
            [] => "nothing".to_owned(),
            [one] => (*one).to_owned(),
            [first, second] => format!("{first} and {second}"),
            rest => format!(
                "{}, and {}",
                rest[..rest.len() - 1].join(", "),
                rest[rest.len() - 1]
            ),
        }
    }
}

/// Which images a teardown applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection {
    One(Image),
    All,
}

impl Selection {
    pub fn includes(self, image: Image) -> bool {
        match self {
            Self::One(one) => one == image,
            Self::All => true,
        }
    }

    /// Whether this image is reached because a base it is a layer over was
    /// named, and the disks themselves are going.
    ///
    /// A layer is a differencing child: without the disk it was made from it is
    /// not a smaller image, it is an unreadable file. So a purge that takes a
    /// base takes its layers with it, and says so before it asks.
    pub fn reaches_as_a_layer(self, image: Image, scope: Scope) -> bool {
        scope.image
            && !self.includes(image)
            && image.parent().is_some_and(|parent| self.includes(parent))
    }

    pub fn label(self) -> String {
        match self {
            Self::One(image) => image.to_string(),
            Self::All => "all".to_owned(),
        }
    }
}

/// One file the plan intends to delete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteItem {
    pub path: PathBuf,
    pub bytes: u64,
    /// The image whose VM holds this file, when one does. A file belonging to
    /// a VM that could not be stopped is not deleted, so this is what connects
    /// the two halves of a teardown.
    pub image: Option<Image>,
}

/// What a teardown would do, decided before anything is touched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeardownPlan {
    pub selection: Selection,
    pub scope: Scope,
    /// VMs to stop and unregister first.
    pub vms: Vec<RunState>,
    pub files: Vec<DeleteItem>,
    /// Directories to remove once they are empty. Best effort: a directory that
    /// still holds something unexpected is left alone.
    pub dirs: Vec<PathBuf>,
    /// Things deliberately not touched, and why.
    pub refused: Vec<String>,
    /// Layers reached because the base they are children of was named, which is
    /// the one thing in the listing that a reader would otherwise take for a
    /// command deleting more than it was asked to.
    pub layers: Vec<Image>,
}

impl TeardownPlan {
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.vms.is_empty() && self.files.is_empty()
    }

    /// What this plan ends a build over and then leaves lying there, in words.
    ///
    /// One case reaches this, and it is the reason `cost_of_ending` exists: a
    /// media purge during a build stops the build (departure 45) while its scope
    /// does not include run state, so the record and the disk the install had
    /// written stay where they are. `vm status` afterwards reads as a crashed
    /// build with nothing having said why. Widening `--iso` to delete them
    /// instead would make a flag that narrows a purge delete more than it names,
    /// so the plan says what it leaves and which command takes it.
    fn left_behind(&self) -> Vec<String> {
        if self.scope.vm {
            return Vec::new();
        }
        self.vms
            .iter()
            .filter(|vm| vm.reason == StartReason::Build)
            .map(|vm| {
                format!(
                    "{}'s record and the disk its install had written, because this \
                     purge does not take run state; `cargo xtask vm down {}` clears \
                     both",
                    vm.vm_name, vm.image
                )
            })
            .collect()
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        if self.is_empty() {
            let _ = writeln!(
                out,
                "nothing to remove for {} ({})",
                self.selection.label(),
                self.scope.label()
            );
        }
        for vm in &self.vms {
            let _ = write!(out, "stop {} ({})", vm.vm_name, vm.provider);
            // What ending it costs, on the line that says it is being ended.
            // This is printed whether or not there is a question afterwards,
            // which is what makes `--force` a way to skip the question rather
            // than a way to end an hour-long install in silence.
            if let Some(cost) = vm.cost_of_ending() {
                let _ = write!(out, ", which {cost}");
            }
            let _ = writeln!(out);
        }
        for file in &self.files {
            let _ = writeln!(
                out,
                "delete {} ({})",
                file.path.display(),
                format_bytes(file.bytes)
            );
        }
        if !self.files.is_empty() {
            let _ = writeln!(
                out,
                "that frees {} across {}",
                format_bytes(self.bytes()),
                crate::util::count(self.files.len(), "file")
            );
        }
        for layer in &self.layers {
            let _ = writeln!(
                out,
                "the {layer} layer goes with it: it holds only what its own \
                 build changed, so without the disk it is a child of it is not \
                 a smaller image but an unreadable file"
            );
        }
        for kept in self.left_behind() {
            let _ = writeln!(out, "kept: {kept}");
        }
        for refusal in &self.refused {
            let _ = writeln!(out, "skipped: {refusal}");
        }
        out
    }
}

/// Decide what a teardown would touch.
#[allow(clippy::too_many_lines)]
pub fn plan(
    store: &Store,
    inventory: &Inventory,
    selection: Selection,
    scope: Scope,
) -> TeardownPlan {
    let mut vms = Vec::new();
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    let mut refused = Vec::new();
    let mut layers = Vec::new();

    let take = |file: &FileInfo,
                owner: Option<Image>,
                files: &mut Vec<DeleteItem>,
                refused: &mut Vec<String>| {
        if store.contains(&file.path) {
            files.push(DeleteItem {
                path: file.path.clone(),
                bytes: file.bytes,
                image: owner,
            });
        } else {
            refused.push(format!(
                "{} is outside the image store and was not deleted",
                file.path.display()
            ));
        }
    };

    for image in Image::ALL {
        let named = selection.includes(image);
        let as_a_layer = selection.reaches_as_a_layer(image, scope);
        if !named && !as_a_layer {
            continue;
        }
        // A layer taken along with its parent goes whole: its own overlay and
        // run state are worth nothing once the disk they were children of is
        // gone. The media is not its business either way.
        let scope = if named {
            scope
        } else {
            Scope {
                vm: true,
                image: true,
                iso: false,
            }
        };
        let Some(entry) = inventory.for_image(image) else {
            continue;
        };
        if as_a_layer {
            layers.push(image);
        }

        if scope.needs_the_vm_stopped(entry.state.as_ref().map(|state| state.reason)) {
            if let Some(state) = &entry.state {
                if state.is_ours() {
                    vms.push(state.clone());
                } else {
                    refused.push(format!(
                        "{} is not one of ours and was left alone",
                        state.vm_name
                    ));
                }
            }
            if let Some(error) = &entry.state_error {
                refused.push(format!("{image}: {error}"));
            }
        }

        if scope.vm {
            for file in &entry.run_files {
                take(file, Some(image), &mut files, &mut refused);
            }
            dirs.push(store.run_dir(image));
        }

        if scope.image {
            // Images and build leftovers are not held open by a running VM,
            // but they are still that image's, so a VM that would not stop
            // keeps them too: a half-purged image is a state nothing can
            // recover from, and `vm status` would report the image as missing
            // while the VM still ran from it.
            for file in entry
                .images
                .iter()
                .chain(&entry.build_files)
                .chain(&entry.cache_files)
            {
                take(file, Some(image), &mut files, &mut refused);
            }
            // The manifest goes last, and `execute` stops at a image's first
            // failure, so the two orderings that a partial purge can leave
            // behind are "images gone, manifest still there", which reads as
            // missing and is correct, and "nothing deleted at all". The order
            // that must not happen is the manifest going first, which would
            // leave images nobody can date: that is the state a boot now
            // refuses on.
            let manifest = store.manifest(image);
            if let Some(bytes) = entry.manifest_bytes {
                files.push(DeleteItem {
                    path: manifest,
                    bytes,
                    image: Some(image),
                });
            }
            dirs.push(store.image_dir(image));
            dirs.push(store.build_dir(image));
            dirs.push(store.cache_dir(image));
        }
    }

    if scope.iso {
        // Installation media is shared, so it only goes when the image that
        // consumes it does. The Windows evaluation ISO is the only cached
        // download; the Debian cloud image is fetched into the build directory.
        // Attributed to Windows rather than to nothing. It is only ever
        // deleted when Windows is in scope, so a Windows teardown that failed
        // has to keep it too: otherwise a destroy that reported "nothing was
        // deleted for that image" would have quietly removed the 6.6 GB
        // download the rebuild needs, and the guide's promise that a failed
        // destroy is safe to repeat would be false.
        if selection.includes(Image::Windows) {
            for file in &inventory.iso {
                take(file, Some(Image::Windows), &mut files, &mut refused);
            }
            dirs.push(store.iso_dir());
        }
    }

    TeardownPlan {
        selection,
        scope,
        vms,
        files,
        dirs,
        refused,
        layers,
    }
}

/// What to ask before a purge.
///
/// The plan's own rendering has already listed every file above it, so this is
/// the question rather than the inventory: the point of asking at all is that a
/// purge deletes things that cost tens of minutes to build or a six-gigabyte
/// download to fetch again.
///
/// The one thing the scope and the byte count cannot say is what stopping a
/// guest costs, and for a build that is more than everything else in the
/// question put together, so it is asked about here as well as printed above.
pub fn confirmation_prompt(plan: &TeardownPlan) -> String {
    let mut costs = String::new();
    for vm in &plan.vms {
        if let Some(cost) = vm.cost_of_ending() {
            let _ = write!(costs, " That also stops {}, which {cost}.", vm.vm_name);
        }
    }
    format!(
        "delete {} for {}, freeing {}?{costs} [y/N] ",
        plan.scope.label(),
        plan.selection.label(),
        format_bytes(plan.bytes())
    )
}

/// Whether an answer to that question is a yes.
///
/// Anything that is not plainly yes is a no, including an empty line, which is
/// what the capital N in the prompt promises.
pub fn is_affirmative(answer: &str) -> bool {
    matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

/// Give the console back line input and echo before reading an answer.
///
/// The input mode belongs to the terminal session, not to this process, and
/// `wsl.exe` and `ssh.exe` are both known to exit without restoring it.
/// `PSReadLine` repairs the shell's own prompt every time it draws one, so the
/// session looks healthy while cooked reads stay broken, and the first program
/// to do a plain line read gets keystrokes without echo and an Enter that
/// yields a bare carriage return, never the newline the read is waiting for.
/// This is that program: the one cooked read in the xtask. Redirected stdin is
/// left alone, since `GetConsoleMode` fails on anything that is not a console,
/// and a pipe's semantics (an answer, or nothing meaning no) need no repair.
#[cfg(windows)]
fn restore_console_line_input() {
    use windows_sys::Win32::System::Console::{
        ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT, GetConsoleMode, GetStdHandle,
        STD_INPUT_HANDLE, SetConsoleMode,
    };
    let mut mode = 0;
    // SAFETY: GetStdHandle returns a handle this process may query without
    // taking ownership, and `mode` outlives both calls. GetConsoleMode failing
    // (a pipe, the null device, no console at all) leaves `mode` untouched and
    // skips the set.
    #[allow(unsafe_code)]
    unsafe {
        let handle = GetStdHandle(STD_INPUT_HANDLE);
        if GetConsoleMode(handle, &raw mut mode) != 0 {
            let wanted = mode | ENABLE_PROCESSED_INPUT | ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT;
            if wanted != mode {
                let _ = SetConsoleMode(handle, wanted);
            }
        }
    }
}

/// On Unix the terminal's cooked mode is the shell's to restore, and the
/// corruption this guards against is a Windows console phenomenon.
#[cfg(not(windows))]
fn restore_console_line_input() {}

/// Ask, and read the answer.
///
/// Nothing to read means no. That is the case in a script or a CI job, and
/// deleting a golden image because nobody was there to object is the wrong
/// default; `--force` is how such a caller says yes in advance.
pub fn confirm(prompt: &str) -> bool {
    restore_console_line_input();
    print!("{prompt}");
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    match std::io::stdin().lock().read_line(&mut answer) {
        Ok(0) | Err(_) => {
            println!("\nnot confirmed: nothing to read on stdin. `--force` answers it in advance");
            false
        }
        Ok(_) => is_affirmative(&answer),
    }
}

/// What a teardown actually managed to do.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct TeardownOutcome {
    /// VMs that were actually running and were stopped.
    pub stopped: usize,
    pub deleted: usize,
    /// Files deliberately not deleted, because the VM holding them would not
    /// stop.
    pub skipped: usize,
    pub bytes_freed: u64,
    pub problems: Vec<String>,
}

/// Carry out a plan.
///
/// `stop` is supplied by the caller so this half is testable and so the
/// provider layer stays where it belongs.
///
/// A VM is stopped before its files are deleted, because a running hypervisor
/// holds them open. If that stop fails, the image's files are left alone: the
/// alternative is unlinking the disk of a VM that is still running, which
/// destroys a guest mid-write and, in a purge, takes the golden image with it.
/// A teardown that reports a problem and leaves everything in place can be
/// retried; one that half-succeeded cannot.
pub fn execute(
    plan: &TeardownPlan,
    stop: &dyn Fn(&RunState) -> Result<crate::provider::Stopped, String>,
) -> TeardownOutcome {
    let mut outcome = TeardownOutcome {
        problems: plan.refused.clone(),
        ..TeardownOutcome::default()
    };
    // Image, and why it was held back: the two are reported together,
    // because "a file survived" without the reason is not actionable.
    let mut held_back: Vec<(Image, String)> = Vec::new();

    for vm in &plan.vms {
        match stop(vm) {
            // A teardown is the one caller that does not care which of the two
            // it got: the overlay it would have cost a repair pass is deleted
            // three lines later.
            Ok(crate::provider::Stopped::ShutDown | crate::provider::Stopped::Killed) => {
                outcome.stopped += 1;
            }
            Ok(crate::provider::Stopped::WasNotRunning) => {}
            Err(e) => {
                outcome
                    .problems
                    .push(format!("could not stop {}: {e}", vm.vm_name));
                if let Some(image) = vm.image() {
                    held_back.push((image, format!("{} would not stop", vm.vm_name)));
                }
            }
        }
    }

    for file in &plan.files {
        if let Some(image) = file.image
            && held_back.iter().any(|(held, _)| *held == image)
        {
            outcome.skipped += 1;
            continue;
        }
        match std::fs::remove_file(&file.path) {
            Ok(()) => {
                outcome.deleted += 1;
                outcome.bytes_freed += file.bytes;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                outcome
                    .problems
                    .push(format!("could not delete {}: {e}", file.path.display()));
                // Stop at the first failure for this image. The files are
                // ordered so that the manifest goes last, which only helps if
                // a failure before it stops it from going at all: an image
                // that outlives its manifest cannot be dated, and dating it is
                // how the evaluation clock is read.
                if let Some(image) = file.image {
                    held_back.push((
                        image,
                        format!("{} could not be deleted", file.path.display()),
                    ));
                }
            }
        }
    }

    // Reported per image and by the reason that image was held back. Under
    // `all` a single sentence naming neither is unusable: it says something
    // survived without saying what, or why, or which of two targets it was.
    for (image, reason) in &held_back {
        let count = plan
            .files
            .iter()
            .filter(|f| f.image == Some(*image))
            .count();
        if count == 0 {
            continue;
        }
        outcome.problems.push(format!(
            "{image}: {} left in place because {reason}",
            crate::util::count(count, "file")
        ));
    }

    for dir in &plan.dirs {
        remove_if_empty(dir);
    }

    outcome
}

/// Remove `dir` and any empty directory inside it, deepest first.
///
/// Only ever an empty directory, so anything unexpected inside survives and
/// shows up in the next `vm status`, which scans a run directory whole. The
/// nesting matters because the directories a teardown names have subdirectories
/// in them: without this, emptying one would leave the outer directory standing
/// for good, which reads as run state that could not be removed.
fn remove_if_empty(dir: &std::path::Path) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                remove_if_empty(&entry.path());
            }
        }
    }
    let _ = std::fs::remove_dir(dir);
}

/// The closing report.
pub fn render_outcome(outcome: &TeardownOutcome, scope: Scope) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "stopped {}, deleted {}, freed {}",
        crate::util::count(outcome.stopped, "VM"),
        crate::util::count(outcome.deleted, "file"),
        format_bytes(outcome.bytes_freed)
    );
    // What was asked for is not what happened: a purge that held everything
    // back still deleted nothing, and saying the images are gone when they are
    // sitting there is how someone ends up rebuilding an image they still have.
    if scope.image && outcome.skipped == 0 && outcome.deleted > 0 {
        let _ = writeln!(
            out,
            "the golden images are gone; `cargo xtask vm build-image <image>` rebuilds them"
        );
    } else if scope.image && outcome.skipped > 0 {
        let _ = writeln!(
            out,
            "some images were kept, listed below; nothing was half-deleted, so \
             running this again once the problem is fixed is safe"
        );
    } else if outcome.deleted > 0 || outcome.stopped > 0 {
        let _ = writeln!(
            out,
            "the golden images are untouched; the next run boots a pristine overlay"
        );
    }
    for problem in &outcome.problems {
        let _ = writeln!(out, "problem: {problem}");
    }
    out
}

#[cfg(test)]
mod tests;
