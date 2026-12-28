//! What a command says about the guest it leaves up.

use crate::provider::target::{HostOs, Image, ProviderKind, Target};
use crate::store::Store;
use crate::util;

/// The command that leaves a guest of this image behind to look at.
///
/// Both of them take a target rather than an image, because each picks the image
/// it needs itself, and which of the two it is follows from what the image is
/// for: the e2e suite runs in a desktop image and a release build in a builder.
/// `e2e --target windows-builder` is not something anyone can type.
///
/// `dist` needs `--no-verify` on top of the flag, because
/// `dist::keeps_guest` keeps the last guest of a run and one guest only: a run
/// that verifies boots the desktop image after the builder, so
/// `dist --target linux --keep` hands back a Debian desktop with no source tree
/// in it. Dropping the verification makes the builder the last guest, which is
/// the one this text is offering.
pub fn keep_command(image: Image) -> String {
    if image.is_builder() {
        format!(
            "cargo xtask dist --target {} --keep --no-verify",
            image.target()
        )
    } else {
        format!("cargo xtask e2e --target {} --keep", image.target())
    }
}

/// Whether the current binaries went into the guest, and if not, whose answer
/// that is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Staging {
    /// Staging ran, so the binaries, the launcher and the desktop shortcuts
    /// went into the guest. Not that every part of it arrived: the shortcuts are
    /// convenience, so `artifacts::stage` warns about them and carries on, and
    /// that warning is on the line above this text rather than a command away.
    Done,
    /// Nothing was staged, and nothing about this host stopped it: the command
    /// that booted this guest had no binaries to put in it.
    Skipped,
    /// Nothing was staged and nothing could be, because what would compile the
    /// binaries is not there: a Linux host builds the Windows guest's in a
    /// builder guest, and that image may not have been built. The boot is still
    /// worth having: what is being looked at is the image.
    Impossible,
}

/// What was done to the guest this text is about.
///
/// Two of the three describe what happens at the end of a command rather than
/// at the boot: the binaries with their launcher and desktop shortcuts, and the
/// enhanced session. `vm up` and `e2e --keep` do both, `vm smoke --keep` does
/// neither, and a hand-over that failed did only the first. So the text is
/// printed from what happened rather than from the image, which is what it was
/// doing when it told the owner of an empty desktop which shortcut to
/// double-click. The third is the console, which is the hypervisor's and not
/// the guest's: it was reading that off the image too, and telling a Linux host
/// looking at a VNC framebuffer to cancel a `vmconnect` credential dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prepared {
    pub staged: Staging,
    /// Which hypervisor is showing this guest's console. It decides what the
    /// console is: `vmconnect` under Hyper-V, a VNC framebuffer under QEMU, and
    /// the same Windows image can be either.
    pub console: ProviderKind,
    /// The guest confirmed it can offer an enhanced `vmconnect` session.
    pub enhanced_session: bool,
}

impl Staging {
    /// What a boot that staged nothing should say about it.
    ///
    /// "Nothing was staged" reads as a property of the command on a host that
    /// could have staged something, and as a property of the host on one that
    /// could not: pointing a Linux host at `vm up windows` for the binaries is
    /// pointing it at a command that will not produce them either.
    pub fn skipped_for(store: &Store, host: HostOs, target: Target) -> Self {
        match crate::guest::artifacts::usable_builder(store, host, target, false) {
            Ok(_) => Self::Skipped,
            Err(_) => Self::Impossible,
        }
    }
}

impl Prepared {
    /// A guest left as it stood: nothing staged in it and nothing handed over.
    pub fn bare(store: &Store, console: ProviderKind, target: Target) -> Self {
        Self {
            staged: Staging::skipped_for(store, HostOs::current(), target),
            console,
            enhanced_session: false,
        }
    }
}

/// What `vm up` prints when it is done (plan decision 14).
///
/// `vm down` is the stop, and this text used to open by denying that a stop
/// existed at all, which argues with a reader whose mental model is right. What
/// is missing is a save or a pause, and what makes their absence cost nothing is
/// that a guest holds nothing worth saving. The memory figure is the guest's
/// own, because an idle guest holding gigabytes is the reason to take it down
/// rather than leave it up.
pub fn lifecycle_explainer(image: Image, prepared: Prepared) -> String {
    if image.is_builder() {
        return builder_explainer(image);
    }
    format!(
        "\n\
         {vm} is up.\n  \
         ssh:     cargo xtask vm ssh {image}\n  \
         {console}: cargo xtask vm view {image}\n  \
         down:    cargo xtask vm down {image}\n\n\
         `vm down` is the stop, and an idle guest is worth stopping: it holds \
         {memory} of this host's memory for as long as it is up. What there is no \
         way to do is save or pause one, and nothing in here is worth saving, so \
         ending a guest and discarding it are the same act: the teardown frees \
         the memory and the overlay, leaves the golden image untouched, and the \
         next `vm up` boots something pristine.\n\n\
         Watching a run is harmless; clicking during one perturbs it.{session}{extra}",
        vm = image.vm_name(),
        console = image.console_label(),
        memory = guest_memory(image),
        session = view_note(prepared.console, image, prepared.enhanced_session),
        extra = guest_environment_note(image, prepared.staged)
    )
}

/// What a builder guest's boot closes with (plan decision 9).
///
/// Shorter than a desktop guest's, because less of it is true here rather than
/// more. A builder has nothing staged in it, no shortcuts on a desktop, no
/// choice of console session to explain, nothing to paste into and no run in it
/// to perturb. What it has instead is a lifetime: it is the one kind of guest
/// that can be stopped and resumed, so its own two commands are in the list, and
/// the paragraph is about what a stop keeps rather than about a save that does
/// not exist.
fn builder_explainer(image: Image) -> String {
    format!(
        "\n\
         {vm} is up.\n  \
         ssh:     cargo xtask vm ssh {image}\n  \
         {console}: cargo xtask vm view {image}\n  \
         stop:    cargo xtask vm stop {image}\n  \
         start:   cargo xtask vm start {image}\n  \
         down:    cargo xtask vm down {image}\n\n\
         It holds {memory} of this host's memory while it runs, and `vm stop` \
         gives that back and keeps the overlay: what is in there is a cargo build \
         directory and a crate registry, which is what makes the next build in it \
         a link rather than a compile. `vm down` frees the overlay with it, and \
         the build after that starts from nothing.",
        vm = image.vm_name(),
        console = image.console_label(),
        memory = guest_memory(image),
    )
}

/// How much of the host a guest of this image holds while it is up.
///
/// Taken from the QEMU launch parameters, which both providers agree with:
/// `provider::hyperv::MEMORY_BYTES` is the same 6 GiB a Windows guest gets
/// there, and `the_memory_a_guest_is_said_to_hold_is_the_memory_it_gets` pins
/// that, because a figure printed to argue for a teardown has to be the real
/// one.
fn guest_memory(image: Image) -> String {
    let mib = u64::from(crate::provider::resources_for(image).0);
    util::format_bytes(mib * 1024 * 1024)
}

/// How to look at this guest, per hypervisor and per what it is offering.
///
/// The two consoles are not the same thing to sit in front of. `vmconnect` can
/// open a session that resizes, at the cost of a dialog to dismiss, and this is
/// the moment that dialog was made dismissable, but only for a guest that was
/// handed over: any other one gets the basic session, which is fixed at the
/// console resolution and asks for nothing. A VNC viewer on a QEMU guest has no
/// such choice to explain. The clipboard differs the same way, because an
/// enhanced session is RDP and carries one.
///
/// The not-handed-over case ends in the same
/// [`CREDENTIAL_DIALOG_CAVEAT`](crate::provider::hyperv::screen::CREDENTIAL_DIALOG_CAVEAT)
/// `vm view` prints, from the same constant: the two texts describe the same
/// console for the same guests, so "nothing to type" needs its exception in both
/// places or in neither.
fn view_note(console: ProviderKind, image: Image, enhanced_session: bool) -> String {
    // Keyed on the hypervisor before the guest, because which console this is
    // belongs to the hypervisor: the Windows image under QEMU, which is how a
    // Linux host boots it, is a VNC framebuffer with no session to choose, no
    // clipboard either way, and no credential dialog to warn about.
    match (console, image.target(), enhanced_session) {
        (ProviderKind::HyperV, Target::Windows, true) => {
            "\n\nIts desktop opens in an enhanced session, which is the \
             one that can be resized: drag the window and the guest's desktop \
             follows. The dialog asks for the guest's account, `tester`, with no \
             password at all, so leave that field empty and connect. A guest \
             with a test run in it offers none of this and opens a basic session \
             instead, because an enhanced one would take the console session out \
             from under the run.\n\n\
             An enhanced session is RDP, so it carries the clipboard: text can \
             be pasted straight in. Files go in over `vm ssh` and scp."
                .to_owned()
        }
        (ProviderKind::HyperV, Target::Windows, false) => format!(
            "\n\nIts desktop opens in a basic session: nothing to type, and fixed \
             at the console resolution, because only an enhanced session can be \
             resized and this guest is not offering one. `vm up` and `e2e --keep` \
             are what turn that on.\n\n\
             A basic session carries no clipboard, so text and files go in over \
             `vm ssh` and scp.\n\n{}",
            crate::provider::hyperv::screen::CREDENTIAL_DIALOG_CAVEAT
        ),
        _ => "\n\nThe console carries no clipboard integration, so text and \
             files go in over `vm ssh` and scp."
            .to_owned(),
    }
}

/// What is waiting on the desktop of a guest that has just been handed over.
///
/// A Windows guest has no OpenGL, and the failure that produces names
/// `glCreateShader` rather than the guest, so what the app needs is said where
/// the guest is handed over. The launcher behind the desktop shortcut is what
/// sets it; the value named here comes from the job's own constant, so the
/// three cannot drift apart.
///
/// A guest nothing was staged in has none of that, and is told what would put it
/// there instead: `vm smoke --keep` leaves an empty desktop, and being told
/// which shortcut to double-click is worse than being told there is none.
///
/// The Linux arm has the opposite problem to solve. Nothing there needs an
/// environment override, so what a person is missing is not a variable but the
/// guest's root: it is outside any home directory on purpose, and the first
/// person handed a KDE guest could not find the app. It also cannot promise a
/// desktop icon, because GNOME shows none at all, so it names the menu and the
/// desktop separately.
///
/// Only the two desktop images reach this. A builder has nothing staged in it
/// and closes with [`builder_explainer`] instead, which is decision 9: what a
/// builder needs said is what it is holding and how to stop it, and none of
/// what is here is true of one.
fn guest_environment_note(image: Image, staged: Staging) -> String {
    match (image.target(), staged) {
        (Target::Windows, Staging::Done) => format!(
            "\n\nTwo shortcuts are on its desktop. `{app}` starts the app through \
             a launcher that sets `SLINT_BACKEND={backend}` for it: this guest has \
             no OpenGL, and without that the app exits before a window appears. \
             `{folder}` opens the directory the binaries, fixtures and results \
             are in.",
            app = crate::guest::handover::APP_SHORTCUT.trim_end_matches(".lnk"),
            folder = crate::guest::handover::FOLDER_SHORTCUT.trim_end_matches(".lnk"),
            backend = crate::guest::handover::WINDOWS_SLINT_BACKEND
        ),
        // What must not be here is `vm up` on its own, which would be the
        // command that just ran: nothing changes until the thing that would
        // compile the binaries exists, so that is what this names.
        (Target::Windows, Staging::Impossible) => format!(
            "\n\nNothing of ours is in it: nothing on this host can compile \
             Windows binaries as it stands, so its desktop is empty and there is \
             no app in it to start. `cargo xtask vm build-image {builder}` gives \
             this host a guest that can, and the boot after that stages them. \
             Meanwhile what this one is good for is the image itself: \
             `cargo xtask vm view {image}` shows its console and \
             `cargo xtask vm ssh {image}` is a shell in it.",
            builder = Image::builder(Target::Windows),
        ),
        (Target::Windows, Staging::Skipped) => format!(
            "\n\nNothing of ours was staged in it, so its desktop is empty and \
             there is no app in it to start. `cargo xtask vm up {image}` boots a \
             guest with the binaries, the launcher and the shortcuts, and \
             `{keep}` leaves one behind after a run.",
            keep = keep_command(image),
        ),
        (Target::Linux, Staging::Done) => format!(
            "\n\nWhat this boot staged is in `{root}`, which is outside any home \
             directory: the app and the test harness in `bin/`, the fixtures, and \
             a run's results. `{launcher}` starts the app from there, naming the \
             staged textures directory when there is one, and it is what the \
             `{app}` entry runs. Both entries are in the applications menu, and on \
             the desktop itself where the desktop shows icons, which Plasma, XFCE \
             and Cinnamon do and GNOME does not. From a shell: `{launcher}`.",
            root = crate::provider::GUEST_ROOT_LINUX,
            launcher = crate::guest::handover::linux_launcher_path(),
            app = crate::guest::handover::ENTRY_NAME,
        ),
        (Target::Linux, _) => format!(
            "\n\nNothing of ours was staged in it, so there is no app in \
             `{root}` to start and no entry for one. `cargo xtask vm up {image}` \
             boots a guest with the binaries, the launcher and the desktop \
             entries, and `{keep}` leaves one behind after a run.",
            root = crate::provider::GUEST_ROOT_LINUX,
            keep = keep_command(image),
        ),
    }
}

#[cfg(test)]
mod tests;
