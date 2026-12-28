use super::*;
use crate::session::{Session, fake};
use crate::store::state::StartReason;
use crate::test_support::Scratch;

/// A guest's closing-text facts, every one of them stated.
///
/// `Prepared::bare` asks this host what it can build, and a session asks its
/// provider which console it opened; a test that left either to the machine
/// it runs on would assert something different on each one.
fn prepared(console: ProviderKind, staged: Staging, enhanced_session: bool) -> Prepared {
    Prepared {
        staged,
        console,
        enhanced_session,
    }
}

/// The same, for a guest with nothing of ours in it.
fn bare(console: ProviderKind, staged: Staging) -> Prepared {
    prepared(console, staged, false)
}

/// The text used to open by denying that a stop existed, which argues with
/// a reader who is right: `vm down` is the stop, and an idle guest is worth
/// stopping. What is missing is a save or a pause, and the rest of what the
/// old wording said is true and stays.
#[test]
fn the_lifecycle_explainer_names_the_stop_and_what_it_frees() {
    let text = lifecycle_explainer(
        Image::Linux,
        prepared(ProviderKind::Qemu, Staging::Done, false),
    );
    assert!(text.contains("`vm down` is the stop"), "{text}");
    assert!(!text.contains("no stop or pause"), "{text}");
    assert!(text.contains("no way to do is save or pause"), "{text}");
    // The reason to take an idle one down, in the guest's own numbers.
    assert!(text.contains("4.0 GiB of this host's memory"), "{text}");
    assert!(text.contains("golden image untouched"), "{text}");
    assert!(text.contains("cargo xtask vm down linux"), "{text}");
    assert!(text.contains("clicking during one perturbs it"), "{text}");
    assert!(text.contains("clipboard"), "{text}");
    // Mesa answers in the Linux guest, so there is nothing to set there.
    assert!(!text.contains("SLINT_BACKEND"), "{text}");
}

/// A figure printed to argue for a teardown has to be the one the guest
/// actually holds. Both hypervisors read it from one function now, so what
/// this pins is that the text and that function agree, and that the two
/// images a target has are not described by one number.
#[test]
fn the_memory_a_guest_is_said_to_hold_is_the_memory_it_gets() {
    for image in Image::ALL {
        let (mib, _) = crate::provider::resources_for(image);
        let expected = util::format_bytes(u64::from(mib) * 1024 * 1024);
        assert!(
            lifecycle_explainer(image, bare(ProviderKind::Qemu, Staging::Skipped))
                .contains(&format!("{expected} of this host's memory")),
            "{image} is described as holding something other than {expected}"
        );
    }
    // And the two images of a target are not described by one number where
    // they do not hold one: the Linux builder gets twice the desktop
    // guest's memory, and both texts have to say their own figure.
    let desktop = lifecycle_explainer(Image::Linux, bare(ProviderKind::Qemu, Staging::Skipped));
    let builder = lifecycle_explainer(
        Image::LinuxBuilder,
        bare(ProviderKind::Qemu, Staging::Skipped),
    );
    let (desktop_mib, _) = crate::provider::resources_for(Image::Linux);
    let (builder_mib, _) = crate::provider::resources_for(Image::LinuxBuilder);
    assert!(builder_mib > desktop_mib);
    assert!(
        !desktop.contains(&util::format_bytes(u64::from(builder_mib) * 1024 * 1024)),
        "{desktop}"
    );
    assert!(
        !builder.contains(&util::format_bytes(u64::from(desktop_mib) * 1024 * 1024)),
        "{builder}"
    );
}

/// The Linux guest's root is outside any home directory on purpose, and
/// until the hand-over existed nothing ever named it: the first person handed
/// a KDE guest had nowhere to look for the app. So the closing text names the
/// root, the launcher, and how to start it without an icon.
#[test]
fn handing_over_a_linux_guest_says_where_the_app_is_and_how_to_start_it() {
    let text = lifecycle_explainer(
        Image::Linux,
        prepared(ProviderKind::Qemu, Staging::Done, false),
    );
    assert!(text.contains(crate::provider::GUEST_ROOT_LINUX), "{text}");
    assert!(
        text.contains(&crate::guest::handover::linux_launcher_path()),
        "{text}"
    );
    assert!(text.contains(crate::guest::handover::ENTRY_NAME), "{text}");
    // GNOME draws no desktop icons at all, so the menu and the desktop are
    // named separately rather than a launcher promised on every desktop.
    assert!(text.contains("applications menu"), "{text}");
    assert!(text.contains("GNOME does not"), "{text}");
}

/// A guest with nothing in it because the builder image is missing has one
/// actionable command, and `vm up` is not it: that is the command that just
/// ran, and it will do the same thing again until the image exists.
#[test]
fn a_windows_guest_with_no_builder_image_names_the_image_and_not_vm_up() {
    let text = lifecycle_explainer(
        Image::Windows,
        bare(ProviderKind::Qemu, Staging::Impossible),
    );
    assert!(!text.contains("cargo xtask vm up windows"), "{text}");
    assert!(
        text.contains("cargo xtask vm build-image windows-builder"),
        "{text}"
    );
    assert!(text.contains("cargo xtask vm view windows"), "{text}");
    assert!(text.contains("cargo xtask vm ssh windows"), "{text}");
    // The other two texts about the same guest are about a guest that could
    // have been staged, and neither may claim this one's excuse.
    for staged in [Staging::Skipped, Staging::Done] {
        let text = lifecycle_explainer(Image::Windows, bare(ProviderKind::HyperV, staged));
        assert!(!text.contains("can compile"), "{text}");
    }
}

/// The same guest, and the console is the hypervisor's rather than the
/// guest's: a Windows guest under QEMU is a VNC framebuffer, so none of
/// what `vmconnect` offers, asks for, or warns about applies to it.
#[test]
fn a_windows_guest_under_qemu_is_described_as_the_vnc_console_it_has() {
    let text = lifecycle_explainer(
        Image::Windows,
        bare(ProviderKind::Qemu, Staging::Impossible),
    );
    assert!(!text.contains("basic session"), "{text}");
    assert!(!text.contains("enhanced session"), "{text}");
    assert!(
        !text.contains(crate::provider::hyperv::screen::CREDENTIAL_DIALOG_CAVEAT),
        "{text}"
    );
    assert!(text.contains("no clipboard integration"), "{text}");
}

/// Nothing staged is the host's answer rather than the command's when what
/// would compile the binaries is a builder guest that has not been built:
/// a Linux host with the image gets Windows binaries, and without it gets
/// none.
#[test]
fn staging_is_impossible_when_the_builder_it_would_use_is_not_there() {
    let dir = Scratch::new("staging_no_images");
    let empty = Store::new(&dir);
    assert_eq!(
        Staging::skipped_for(&empty, HostOs::Linux, Target::Windows),
        Staging::Impossible
    );
    // The cells that compile on the host itself, or in WSL, need no image
    // and are the command's answer whatever the store holds.
    for (host, target) in [
        (HostOs::Linux, Target::Linux),
        (HostOs::Windows, Target::Windows),
        (HostOs::Windows, Target::Linux),
    ] {
        assert_eq!(
            Staging::skipped_for(&empty, host, target),
            Staging::Skipped,
            "{host:?} {target}"
        );
    }
}

/// `vm smoke --keep` leaves a Linux guest with nothing of ours in it either,
/// and being told which entry to click is worse than being told there is
/// none. The Windows arm has said so since it existed; this is the same rule.
#[test]
fn a_bare_linux_guest_promises_no_launcher_and_names_what_would_stage_one() {
    let text = lifecycle_explainer(Image::Linux, bare(ProviderKind::Qemu, Staging::Skipped));
    assert!(text.contains("Nothing of ours was staged"), "{text}");
    assert!(!text.contains(crate::guest::handover::ENTRY_NAME), "{text}");
    assert!(
        !text.contains(&crate::guest::handover::linux_launcher_path()),
        "{text}"
    );
    assert!(text.contains("cargo xtask vm up linux"), "{text}");
    assert!(text.contains(&keep_command(Image::Linux)), "{text}");
}

/// The Linux builder has no session for an entry to appear in, so neither
/// of its texts may name one: a guest that was told to look in a menu it
/// does not have reads as a guest that failed to stage.
#[test]
fn a_linux_builder_is_never_promised_a_menu_or_a_desktop_entry() {
    for prepared in [
        bare(ProviderKind::Qemu, Staging::Skipped),
        prepared(ProviderKind::Qemu, Staging::Done, false),
    ] {
        let text = lifecycle_explainer(Image::LinuxBuilder, prepared);
        assert!(!text.contains("desktop entries"), "{text}");
        assert!(!text.contains(crate::guest::handover::ENTRY_NAME), "{text}");
        assert!(!text.contains("applications menu"), "{text}");
        assert!(text.contains("vm ssh linux-builder"), "{text}");
    }
    // The desktop image keeps every one of those promises, which is what
    // makes the builder's silence about them a difference and not a loss.
    let desktop = lifecycle_explainer(
        Image::Linux,
        prepared(ProviderKind::Qemu, Staging::Done, false),
    );
    assert!(desktop.contains("applications menu"), "{desktop}");
}

#[test]
fn handing_over_a_windows_guest_says_what_the_app_needs_in_it() {
    // The job sets this; a shell does not, and the failure without it names
    // an OpenGL symbol rather than the guest. What sets it for a person is
    // the desktop launcher, so both shortcuts are named as well.
    let text = lifecycle_explainer(
        Image::Windows,
        prepared(ProviderKind::HyperV, Staging::Done, true),
    );
    assert!(
        text.contains(&format!(
            "SLINT_BACKEND={}",
            crate::guest::handover::WINDOWS_SLINT_BACKEND
        )),
        "{text}"
    );
    assert!(text.contains("no OpenGL"), "{text}");
    assert!(text.contains("Sunlit Earth"), "{text}");
    assert!(text.contains("sunlit-e2e"), "{text}");
    // Named the way Explorer shows them, without the extension it hides.
    assert!(!text.contains(".lnk"), "{text}");
    // An enhanced session is RDP, and RDP brings the clipboard with it.
    assert!(text.contains("carries the clipboard"), "{text}");
}

/// `vm smoke --keep` stages nothing and hands nothing over, so it may not
/// promise either. This is the text a person reads while looking at an empty
/// desktop in a session that asks them for nothing.
#[test]
fn a_guest_that_was_left_as_it_stood_promises_neither_shortcuts_nor_a_session() {
    let text = lifecycle_explainer(Image::Windows, bare(ProviderKind::HyperV, Staging::Skipped));
    assert!(text.contains("`vm down` is the stop"), "{text}");
    // Neither shortcut, and no launcher behind one.
    assert!(!text.contains("Sunlit Earth"), "{text}");
    assert!(!text.contains("SLINT_BACKEND"), "{text}");
    assert!(text.contains("cargo xtask vm up windows"), "{text}");
    // And the basic session, which is what a guest nobody handed over has.
    assert!(text.contains("basic session"), "{text}");
    assert!(!text.contains("leave that field empty"), "{text}");
    assert!(text.contains("no clipboard"), "{text}");
}

/// A guest nobody handed over is the one that can ask for credentials
/// anyway, and this text is read by the two commands that leave one: `vm
/// smoke --keep`, and a `vm up` whose hand-over did not take. Both get the
/// same sentence `vm view` gives, because the alternative is a console the
/// two commands describe differently.
#[test]
fn every_text_about_a_guest_that_offers_no_enhanced_session_carries_the_same_caveat() {
    let caveat = crate::provider::hyperv::screen::CREDENTIAL_DIALOG_CAVEAT;
    for prepared in [
        bare(ProviderKind::HyperV, Staging::Skipped),
        prepared(ProviderKind::HyperV, Staging::Done, false),
    ] {
        let text = lifecycle_explainer(Image::Windows, prepared);
        assert!(text.contains(caveat), "{text}");
    }
    assert!(crate::provider::hyperv::screen::view_note(Target::Windows, false).contains(caveat));

    // A guest that was handed over expects the dialog and can answer it, so
    // the caveat would contradict the advice it is printed beside.
    let handed_over = lifecycle_explainer(
        Image::Windows,
        prepared(ProviderKind::HyperV, Staging::Done, true),
    );
    assert!(!handed_over.contains(caveat), "{handed_over}");
    assert!(!crate::provider::hyperv::screen::view_note(Target::Windows, true).contains(caveat));
    // And a Linux guest has no vmconnect dialog to be surprised by.
    assert!(
        !lifecycle_explainer(
            Image::Linux,
            prepared(ProviderKind::Qemu, Staging::Done, false)
        )
        .contains(caveat)
    );
}

/// The same two facts for a guest that was staged but whose hand-over did
/// not take: the shortcuts are there and the enhanced session is not.
#[test]
fn a_failed_hand_over_still_describes_the_console_the_guest_has() {
    let text = lifecycle_explainer(
        Image::Windows,
        prepared(ProviderKind::HyperV, Staging::Done, false),
    );
    assert!(text.contains("Sunlit Earth"), "{text}");
    assert!(text.contains("basic session"), "{text}");
    assert!(!text.contains("leave that field empty"), "{text}");
}

#[test]
fn the_command_that_keeps_a_guest_is_the_one_that_runs_in_that_image() {
    assert_eq!(
        keep_command(Image::Linux),
        "cargo xtask e2e --target linux --keep"
    );
    // Not `e2e`, which has no image to run its suite in here, and not the
    // image's own slug, which neither command takes. `--no-verify` is what
    // makes the builder the last guest of the run and so the one kept.
    assert_eq!(
        keep_command(Image::WindowsBuilder),
        "cargo xtask dist --target windows --keep --no-verify"
    );
    for image in Image::ALL {
        let text = keep_command(image);
        assert!(!text.contains("--image"), "{text}");
        assert!(!text.contains("builder"), "{text}");
    }
}

/// The image with no session must not be offered a desktop, and the ones
/// with a session must not be offered a console: a closing text is one
/// screen about one guest, and the Windows builder is where it used to give
/// both answers, offering a console four lines above two sentences about its
/// desktop.
#[test]
fn the_line_that_offers_a_console_calls_it_what_the_image_has() {
    for image in Image::ALL {
        let expected = if image.has_desktop() {
            "desktop: cargo xtask vm view"
        } else {
            "console: cargo xtask vm view"
        };
        let text = lifecycle_explainer(image, bare(ProviderKind::Qemu, Staging::Skipped));
        assert!(text.contains(expected), "{text}");
        let store = Store::new("/srv/vm");
        let hint = Session {
            provider: Box::new(fake::Fake),
            state: fake::state(&store, image, StartReason::Run),
            image,
        }
        .reach_hint();
        assert!(hint.contains(expected), "{hint}");
    }
    // The image with no session is the one that must not be offered a
    // desktop, and the desktop images are the ones whose text explains what
    // is missing when nothing was staged into one.
    let linux = lifecycle_explainer(Image::Linux, bare(ProviderKind::Qemu, Staging::Skipped));
    assert!(linux.contains("no app in"), "{linux}");
    assert!(
        lifecycle_explainer(
            Image::WindowsBuilder,
            bare(ProviderKind::HyperV, Staging::Skipped)
        )
        .contains("desktop: cargo xtask vm view windows-builder"),
    );
}

/// Criterion 7. A builder needs less said about it than a desktop guest,
/// not more: the parts of that text about shortcuts, sessions and clipboards
/// are about a guest somebody was handed, and a builder is a compiler.
#[test]
fn a_builders_closing_text_drops_every_part_of_a_desktop_guests_that_is_not_true_of_it() {
    for image in Image::ALL.into_iter().filter(|image| image.is_builder()) {
        let text = lifecycle_explainer(image, bare(ProviderKind::HyperV, Staging::Skipped));
        // Nothing is staged in a builder, so there is nothing to click.
        assert!(!text.contains(crate::guest::handover::ENTRY_NAME), "{text}");
        assert!(
            !text.contains(crate::guest::handover::APP_SHORTCUT.trim_end_matches(".lnk")),
            "{text}"
        );
        assert!(!text.contains("SLINT_BACKEND"), "{text}");
        // No choice of console session, and nothing to paste into one.
        assert!(!text.contains("enhanced session"), "{text}");
        assert!(!text.contains("basic session"), "{text}");
        assert!(!text.contains("clipboard"), "{text}");
        assert!(
            !text.contains(crate::provider::hyperv::screen::CREDENTIAL_DIALOG_CAVEAT),
            "{text}"
        );
        // And no run in it to be told not to click during.
        assert!(!text.contains("Watching a run"), "{text}");
        // What it does have is a lifetime, which is the one thing the
        // desktop guests' text denies exists.
        assert!(!text.contains("no way to do is save or pause"), "{text}");
        assert!(
            text.contains(&format!("cargo xtask vm stop {image}")),
            "{text}"
        );
        assert!(
            text.contains(&format!("cargo xtask vm start {image}")),
            "{text}"
        );
        assert!(
            text.contains(&format!("cargo xtask vm down {image}")),
            "{text}"
        );

        // Shorter than the desktop guest's of the same target, which is the
        // direction decision 9 asks for.
        let desktop = lifecycle_explainer(
            Image::desktop(image.target()),
            prepared(ProviderKind::HyperV, Staging::Done, true),
        );
        assert!(
            text.len() < desktop.len(),
            "the {image} text is longer than the desktop guest's: {text}"
        );
    }
}
