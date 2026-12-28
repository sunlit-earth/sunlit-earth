use super::*;

#[test]
fn all_runs_both_targets_in_order() {
    assert_eq!(Which::All.targets(), vec![Target::Windows, Target::Linux]);
    assert_eq!(Which::Linux.targets(), vec![Target::Linux]);
    assert_eq!(Which::Windows.targets(), vec![Target::Windows]);
}

fn options(which: Which, keep: bool, verify: bool) -> Options {
    Options {
        which,
        keep,
        verify,
        allow_expired: false,
        allow_dirty: false,
    }
}

fn boot(target: Target, builder: bool) -> Boot {
    Boot {
        target,
        builder,
        failed: false,
    }
}

/// Decision 13's `--keep` keeps the last guest the run booted, singular,
/// and decision 16 is why it cannot be more: the next boot is refused while
/// another guest is registered, so a first target that kept its builder
/// would refuse the second target's build rather than leave two guests
/// behind.
#[test]
fn a_run_keeps_the_last_guest_it_booted_and_nothing_before_it() {
    // The four boots of `dist --keep`, in the order the run makes them.
    let all = options(Which::All, true, true);
    assert!(!keeps_guest(all, boot(Target::Windows, true)));
    assert!(!keeps_guest(all, boot(Target::Windows, false)));
    assert!(!keeps_guest(all, boot(Target::Linux, true)));
    assert!(keeps_guest(all, boot(Target::Linux, false)));

    // With no verification boot the builder is the last guest of a target,
    // and still only of the run's last target.
    let bare = options(Which::All, true, false);
    assert!(!keeps_guest(bare, boot(Target::Windows, true)));
    assert!(keeps_guest(bare, boot(Target::Linux, true)));

    // A build that failed booted nothing after itself, which makes its
    // builder the last guest of that target and of nothing else.
    let failed = |target, builder| Boot {
        target,
        builder,
        failed: true,
    };
    assert!(!keeps_guest(all, failed(Target::Windows, true)));
    assert!(keeps_guest(all, failed(Target::Linux, true)));

    // A run of one target: its only target is its last one.
    let one = options(Which::Windows, true, true);
    assert!(!keeps_guest(one, boot(Target::Windows, true)));
    assert!(keeps_guest(one, boot(Target::Windows, false)));

    // Without the flag every guest goes, whichever boot it came from.
    for which in [Which::All, Which::Windows, Which::Linux] {
        for target in Target::ALL {
            for builder in [true, false] {
                let without = options(which, false, true);
                assert!(!keeps_guest(without, boot(target, builder)));
            }
        }
    }
}

#[test]
fn the_summary_names_the_one_guest_that_was_kept() {
    let text = kept_summary(Image::Linux);
    assert!(text.contains(&Image::Linux.vm_name()), "{text}");
    assert!(text.contains("vm down linux"), "{text}");
    assert!(text.contains("--keep"), "{text}");
}

#[test]
fn the_refusal_says_what_would_be_built_and_how_to_proceed() {
    let text = dirty_refusal();
    assert!(text.contains("HEAD"), "{text}");
    assert!(text.contains("--allow-dirty"), "{text}");
}

/// The flag on its own keeps the last guest of the run, which for a
/// verifying `dist` is the desktop image: a text offering the builder has
/// to name the command that actually leaves the builder up.
#[test]
fn the_command_that_keeps_a_builder_is_one_that_keeps_a_builder() {
    use crate::session::explain::keep_command;
    for image in Image::ALL {
        let text = keep_command(image);
        if !image.is_builder() {
            assert!(!text.contains("--no-verify"), "{text}");
            continue;
        }
        let options = Options {
            which: match image.target() {
                Target::Windows => Which::Windows,
                Target::Linux => Which::Linux,
            },
            keep: true,
            verify: !text.contains("--no-verify"),
            allow_expired: false,
            allow_dirty: false,
        };
        let boot = Boot {
            target: image.target(),
            builder: true,
            failed: false,
        };
        assert!(
            keeps_guest(options, boot),
            "`{text}` does not keep the {image} guest"
        );
    }
}
