use crate::provider::target::ProviderKind;
use std::path::Path;

use super::*;
use crate::provider::target::Image;
use crate::store::inventory::fixtures::{BUILT, empty, healthy, inventory};
use crate::store::state::StartReason;
use crate::test_support::Scratch;

fn store() -> Store {
    Store::new("/srv/vm")
}

fn with_run_state(image: Image) -> crate::store::inventory::ImageInventory {
    let mut entry = healthy(image);
    entry.run_files = vec![
        FileInfo::new(
            format!("/srv/vm/run/{image}/overlay.qcow2"),
            2 * 1024 * 1024 * 1024,
            BUILT,
        ),
        FileInfo::new(format!("/srv/vm/run/{image}/vm.json"), 512, BUILT),
    ];
    entry.state = Some(RunState::new(
        image,
        ProviderKind::Qemu,
        format!("/srv/vm/run/{image}/overlay.qcow2").into(),
        StartReason::Keep,
        BUILT,
    ));
    entry.manifest_bytes = Some(400);
    entry
}

#[test]
fn a_plain_destroy_takes_run_state_and_leaves_the_image() {
    let inv = inventory(vec![with_run_state(Image::Linux)]);
    let plan = plan(
        &store(),
        &inv,
        Selection::One(Image::Linux),
        Scope::RUN_STATE,
    );
    assert_eq!(plan.vms.len(), 1);
    assert_eq!(plan.files.len(), 2);
    assert_eq!(plan.bytes(), 2 * 1024 * 1024 * 1024 + 512);
    assert!(
        !plan
            .files
            .iter()
            .any(|f| f.path.to_string_lossy().contains("images")),
        "{plan:?}"
    );
}

#[test]
fn purging_a_base_takes_its_layer_and_says_why_the_layer_is_in_the_list() {
    let inv = inventory(vec![
        healthy(Image::Windows),
        healthy(Image::WindowsBuilder),
    ]);
    let both = plan(
        &store(),
        &inv,
        Selection::One(Image::Windows),
        Scope::EVERYTHING,
    );
    assert_eq!(both.layers, vec![Image::WindowsBuilder]);
    let rendered = both.render();
    assert!(rendered.contains("images/windows-builder"), "{rendered}");
    // Why a command asked for one image is deleting two.
    assert!(
        rendered.contains("the windows-builder layer goes with it"),
        "{rendered}"
    );
    assert!(rendered.contains("unreadable file"), "{rendered}");

    // The other direction: a layer named on its own is the only thing
    // taken, and there is nothing to explain.
    let layer = plan(
        &store(),
        &inv,
        Selection::One(Image::WindowsBuilder),
        Scope::EVERYTHING,
    );
    assert!(layer.layers.is_empty(), "{layer:?}");
    let rendered = layer.render();
    assert!(rendered.contains("images/windows-builder"), "{rendered}");
    assert!(!rendered.contains("images/windows/"), "{rendered}");
    assert!(!rendered.contains("goes with it"), "{rendered}");
}

#[test]
fn a_purge_adds_the_image_the_manifest_and_the_media() {
    let mut inv = inventory(vec![with_run_state(Image::Windows)]);
    inv.iso = vec![FileInfo::new(
        "/srv/vm/iso/win.iso",
        7 * 1024 * 1024 * 1024,
        BUILT,
    )];
    let plan = plan(
        &store(),
        &inv,
        Selection::One(Image::Windows),
        Scope::EVERYTHING,
    );
    let names: Vec<String> = plan
        .files
        .iter()
        .map(|f| f.path.to_string_lossy().into_owned())
        .collect();
    assert!(
        names.iter().any(|n| n.contains("golden.qcow2")),
        "{names:?}"
    );
    assert!(
        names.iter().any(|n| n.contains("manifest.json")),
        "{names:?}"
    );
    assert!(names.iter().any(|n| n.contains("win.iso")), "{names:?}");
    assert_eq!(
        plan.bytes(),
        20 * 1024 * 1024 * 1024 + 7 * 1024 * 1024 * 1024 + 2 * 1024 * 1024 * 1024 + 512 + 400
    );
}

#[test]
fn purging_the_media_takes_both_windows_media_files() {
    // The download, its prompt-free repack, and the record tying the second
    // to the first. `--iso` is the command the status report offers for
    // reclaiming the media, and leaving any of it behind would make the
    // number it printed a lie; a record outliving its copy would claim a
    // provenance for a file that is gone.
    let mut inv = inventory(vec![healthy(Image::Windows)]);
    inv.iso = vec![
        FileInfo::new(
            "/srv/vm/iso/windows11-enterprise-eval.iso",
            7 * 1024 * 1024 * 1024,
            BUILT,
        ),
        FileInfo::new(
            "/srv/vm/iso/windows11-enterprise-eval-noprompt.iso",
            7 * 1024 * 1024 * 1024,
            BUILT,
        ),
        FileInfo::new(
            format!(
                "/srv/vm/iso/{}",
                crate::store::windows_media::SOURCE_MARK_FILE
            ),
            0,
            BUILT,
        ),
    ];
    let plan = plan(
        &store(),
        &inv,
        Selection::One(Image::Windows),
        Scope::from_flags(false, false, true),
    );
    assert_eq!(plan.files.len(), 3, "{plan:?}");
    assert_eq!(plan.bytes(), 14 * 1024 * 1024 * 1024);
    assert!(
        plan.files.iter().all(|f| f.image == Some(Image::Windows)),
        "{plan:?}"
    );
}

#[test]
fn a_crashed_build_is_torn_down_with_its_unfinished_disk() {
    // The build disk lives in the run directory precisely so that this is
    // true without new plumbing: a half-built image is worth nothing, and
    // `vm down` is what gets rid of it.
    let mut entry = healthy(Image::Windows);
    entry.run_files = vec![
        FileInfo::new(
            "/srv/vm/run/windows/build.vhdx",
            11 * 1024 * 1024 * 1024,
            BUILT,
        ),
        FileInfo::new("/srv/vm/run/windows/vm.json", 512, BUILT),
    ];
    let mut state = RunState::new(
        Image::Windows,
        ProviderKind::HyperV,
        "/srv/vm/run/windows/build.vhdx".into(),
        StartReason::Build,
        BUILT,
    );
    state.ssh_user = "tester".to_owned();
    entry.state = Some(state);

    let plan = plan(
        &store(),
        &inventory(vec![entry]),
        Selection::One(Image::Windows),
        Scope::RUN_STATE,
    );
    assert_eq!(plan.vms.len(), 1);
    assert!(
        plan.files
            .iter()
            .any(|f| f.path.to_string_lossy().contains("build.vhdx")),
        "{plan:?}"
    );
    // And the golden image the image may already have is untouched.
    assert!(
        !plan
            .files
            .iter()
            .any(|f| f.path.to_string_lossy().contains("golden.")),
        "{plan:?}"
    );
}

#[test]
fn purging_only_linux_leaves_the_windows_media_alone() {
    let mut inv = inventory(vec![healthy(Image::Windows), healthy(Image::Linux)]);
    inv.iso = vec![FileInfo::new("/srv/vm/iso/win.iso", 1024, BUILT)];
    let plan = plan(
        &store(),
        &inv,
        Selection::One(Image::Linux),
        Scope::EVERYTHING,
    );
    let names: Vec<String> = plan
        .files
        .iter()
        .map(|f| f.path.to_string_lossy().into_owned())
        .collect();
    assert!(!names.iter().any(|n| n.contains("win.iso")), "{names:?}");
    assert!(!names.iter().any(|n| n.contains("windows")), "{names:?}");
}

#[test]
fn destroy_all_covers_both_targets() {
    let inv = inventory(vec![
        with_run_state(Image::Windows),
        with_run_state(Image::Linux),
    ]);
    let plan = plan(&store(), &inv, Selection::All, Scope::RUN_STATE);
    assert_eq!(plan.vms.len(), 2);
    assert_eq!(plan.files.len(), 4);
}

#[test]
fn a_state_file_naming_a_foreign_vm_is_refused_rather_than_acted_on() {
    let mut entry = with_run_state(Image::Linux);
    entry.state.as_mut().unwrap().vm_name = "production-db".to_owned();
    let plan = plan(
        &store(),
        &inventory(vec![entry]),
        Selection::All,
        Scope::RUN_STATE,
    );
    assert_eq!(plan.vms, [] as [RunState; 0]);
    assert!(plan.refused[0].contains("production-db"), "{plan:?}");
}

#[test]
fn a_path_outside_the_store_is_refused_rather_than_deleted() {
    let mut entry = with_run_state(Image::Linux);
    entry.run_files[0].path = PathBuf::from("/etc/passwd");
    let plan = plan(
        &store(),
        &inventory(vec![entry]),
        Selection::All,
        Scope::EVERYTHING,
    );
    assert!(
        !plan
            .files
            .iter()
            .any(|f| f.path == Path::new("/etc/passwd")),
        "{plan:?}"
    );
    assert!(
        plan.refused.iter().any(|r| r.contains("/etc/passwd")),
        "{plan:?}"
    );
}

/// Nothing writes a build cache any more, and one an older version left has
/// to stay visible and removable.
#[test]
fn a_purge_of_a_builder_takes_the_cache_an_older_version_left() {
    let dir = Scratch::new("leftover_cache");
    let store = Store::new(&dir);
    let image = Image::LinuxBuilder;
    let cache = store.cache_dir(image);
    std::fs::create_dir_all(&cache).expect("mkdir");
    for name in ["registry.tar.zst", "registry.json", "target.tar.zst"] {
        std::fs::write(cache.join(name), b"left over").expect("write");
    }
    let inventory = crate::store::inventory::scan(&store);

    let down = plan(&store, &inventory, Selection::All, Scope::RUN_STATE);
    assert!(down.files.is_empty(), "{down:?}");

    for scope in [Scope::EVERYTHING, Scope::from_flags(false, true, false)] {
        let purge = plan(&store, &inventory, Selection::One(image), scope);
        assert_eq!(purge.files.len(), 3, "{purge:?}");
        assert!(purge.files.iter().all(|f| f.path.starts_with(&cache)));
        assert!(purge.dirs.contains(&cache), "{purge:?}");
    }
}

#[test]
fn a_purge_with_no_flags_means_all_of_it() {
    assert_eq!(Scope::from_flags(false, false, false), Scope::EVERYTHING);
    assert_eq!(
        Scope::from_flags(false, false, true),
        Scope {
            vm: false,
            image: false,
            iso: true
        }
    );
    // Additive rather than exclusive: two flags select two things.
    assert_eq!(
        Scope::from_flags(false, true, true),
        Scope {
            vm: false,
            image: true,
            iso: true
        }
    );
    // `down` is the cheap one, and purge's flags cannot produce it by
    // accident: it never touches an image.
    assert_ne!(Scope::RUN_STATE, Scope::from_flags(false, false, false));
    assert_eq!(Scope::RUN_STATE, Scope::from_flags(true, false, false));
}

#[test]
fn only_a_scope_that_touches_the_guests_files_stops_the_guest() {
    let run = Some(StartReason::Run);
    assert!(Scope::RUN_STATE.needs_the_vm_stopped(run));
    assert!(Scope::EVERYTHING.needs_the_vm_stopped(run));
    // A Hyper-V child holds the golden image open, so an image purge stops
    // the VM as well.
    assert!(
        Scope::from_flags(false, true, false).needs_the_vm_stopped(run),
        "deleting an image under a running differencing child"
    );
    // Media is different: a booted test guest finished with the ISO long
    // ago, whether there is a guest recorded or not.
    let media = Scope::from_flags(false, false, true);
    assert!(!media.needs_the_vm_stopped(run));
    assert!(!media.needs_the_vm_stopped(None));
    // Except under a build, which has both DVDs attached for the whole
    // install: deleting the media under one is deleting a file Windows has
    // open.
    assert!(media.needs_the_vm_stopped(Some(StartReason::Build)));
}

#[test]
fn purging_the_media_during_a_build_ends_the_build_first() {
    // The install DVD is attached to the build VM for the length of the
    // install, so the media cannot go while it runs.
    let mut entry = with_run_state(Image::Windows);
    if let Some(state) = entry.state.as_mut() {
        state.reason = StartReason::Build;
    }
    let inv = inventory(vec![entry]);
    let plan = plan(
        &store(),
        &inv,
        Selection::One(Image::Windows),
        Scope::from_flags(false, false, true),
    );
    assert_eq!(plan.vms.len(), 1, "{plan:?}");
    assert_eq!(plan.vms[0].reason, StartReason::Build);
}

#[test]
fn a_purge_that_ends_a_build_says_so_whether_or_not_it_asks() {
    // `--force` skips the question, not the consequences, so the listing
    // carries what ending the guest costs. The question carries it too,
    // because a question about bytes does not describe an install.
    let mut entry = with_run_state(Image::Windows);
    if let Some(state) = entry.state.as_mut() {
        state.reason = StartReason::Build;
    }
    let plan = plan(
        &store(),
        &inventory(vec![entry]),
        Selection::One(Image::Windows),
        Scope::from_flags(false, false, true),
    );

    let text = plan.render();
    assert!(
        text.contains("stop sunlit-e2e-windows (qemu), which ends the image build"),
        "{text}"
    );
    assert!(text.contains("over from the media"), "{text}");
    // And what it stops without clearing up, with the command that does.
    assert!(
        text.contains("kept: sunlit-e2e-windows's record and the disk its install had written"),
        "{text}"
    );
    assert!(text.contains("does not take run state"), "{text}");
    assert!(text.contains("cargo xtask vm down windows"), "{text}");

    let prompt = confirmation_prompt(&plan);
    assert!(prompt.contains("ends the image build"), "{prompt}");
    assert!(prompt.ends_with("[y/N] "), "{prompt}");
}

#[test]
fn a_teardown_that_takes_the_run_state_with_it_has_nothing_to_report_keeping() {
    // `vm down` on a build, and a purge with `--vm`, delete the record and
    // the unfinished disk themselves, so there is nothing left to name.
    let mut entry = with_run_state(Image::Windows);
    if let Some(state) = entry.state.as_mut() {
        state.reason = StartReason::Build;
    }
    let inv = inventory(vec![entry]);
    for scope in [Scope::RUN_STATE, Scope::EVERYTHING] {
        let text = plan(&store(), &inv, Selection::One(Image::Windows), scope).render();
        assert!(text.contains("which ends the image build"), "{text}");
        assert!(!text.contains("kept:"), "{text}");
    }
}

#[test]
fn ending_a_guest_that_holds_nothing_is_reported_as_the_plain_thing_it_is() {
    let inv = inventory(vec![with_run_state(Image::Linux)]);
    let plan = plan(
        &store(),
        &inv,
        Selection::One(Image::Linux),
        Scope::EVERYTHING,
    );
    // The stop line ends where the VM's provider does: nothing to add.
    let text = plan.render();
    assert!(text.contains("stop sunlit-e2e-linux (qemu)\n"), "{text}");
    assert!(!text.contains("kept:"), "{text}");
    assert!(!confirmation_prompt(&plan).contains("That also stops"));
}

#[test]
fn purging_only_the_media_leaves_the_guest_and_its_image_alone() {
    let inv = inventory(vec![with_run_state(Image::Windows)]);
    let plan = plan(
        &store(),
        &inv,
        Selection::One(Image::Windows),
        Scope::from_flags(false, false, true),
    );
    assert!(plan.vms.is_empty(), "{plan:?}");
    let paths: Vec<String> = plan
        .files
        .iter()
        .map(|f| f.path.display().to_string())
        .collect();
    assert!(paths.iter().all(|p| p.contains("iso")), "{paths:?}");
}

#[test]
fn the_question_says_what_goes_and_what_it_frees() {
    let inv = inventory(vec![with_run_state(Image::Linux)]);
    let plan = plan(
        &store(),
        &inv,
        Selection::One(Image::Linux),
        Scope::EVERYTHING,
    );
    let prompt = confirmation_prompt(&plan);
    for part in [
        "the VM and its run state",
        "the golden image",
        "the installation media",
        "linux",
        "[y/N]",
    ] {
        assert!(prompt.contains(part), "{prompt} is missing {part}");
    }
    assert!(prompt.contains("GiB"), "{prompt}");
}

#[test]
fn only_a_plain_yes_deletes_anything() {
    for yes in [
        "y", "Y", "yes", "YES", " yes 
",
    ] {
        assert!(is_affirmative(yes), "{yes:?}");
    }
    // An empty line is what someone pressing return gives, and the prompt
    // promises that means no.
    for no in [
        "",
        "
",
        "n",
        "no",
        "sure",
        "yes please",
        "yolo",
    ] {
        assert!(!is_affirmative(no), "{no:?}");
    }
}

#[test]
fn an_empty_store_produces_an_empty_plan_that_says_so() {
    let inv = inventory(vec![empty(Image::Windows), empty(Image::Linux)]);
    let plan = plan(&store(), &inv, Selection::All, Scope::EVERYTHING);
    assert!(plan.is_empty());
    assert_eq!(plan.bytes(), 0);
    let text = plan.render();
    assert!(text.contains("nothing to remove for all ("), "{text}");
    // What was asked for is named, so "nothing to remove" cannot be read as
    // "there is nothing there" when only one part was in scope.
    assert!(text.contains("the golden image"), "{text}");
}

#[test]
fn the_plan_reads_as_a_list_of_intentions() {
    let inv = inventory(vec![with_run_state(Image::Linux)]);
    let text = plan(
        &store(),
        &inv,
        Selection::One(Image::Linux),
        Scope::RUN_STATE,
    )
    .render();
    assert!(text.contains("stop sunlit-e2e-linux (qemu)"), "{text}");
    assert!(
        text.contains("delete /srv/vm/run/linux/overlay.qcow2 (2.0 GiB)"),
        "{text}"
    );
}

#[test]
fn a_purge_deletes_the_manifest_after_everything_it_describes() {
    // An image that outlives its manifest cannot be dated, and dating it
    // is the only way to read the evaluation clock. A purge that got that
    // far and stopped would leave the store in exactly the state a boot
    // now has to refuse.
    let inv = inventory(vec![with_run_state(Image::Windows)]);
    let plan = plan(
        &store(),
        &inv,
        Selection::One(Image::Windows),
        Scope::EVERYTHING,
    );
    let manifest = plan
        .files
        .iter()
        .position(|f| f.path.to_string_lossy().contains("manifest.json"))
        .expect("the manifest is in the plan");
    let last_image = plan
        .files
        .iter()
        .rposition(|f| f.path.to_string_lossy().contains("golden."))
        .expect("an image is in the plan");
    assert!(
        manifest > last_image,
        "the manifest is deleted before the images it describes"
    );
}

#[test]
fn a_vm_that_will_not_stop_keeps_its_files() {
    // The alternative is unlinking the disk of a running VM, and with
    // --purge the golden image with it. A destroy that changed nothing can
    // be retried; one that half-succeeded cannot.
    let inv = inventory(vec![with_run_state(Image::Linux)]);
    let plan = plan(
        &store(),
        &inv,
        Selection::One(Image::Linux),
        Scope::EVERYTHING,
    );
    assert_ne!(plan.files, [] as [DeleteItem; 0]);

    let outcome = execute(&plan, &|_| Err("the hypervisor said no".to_owned()));
    assert_eq!(outcome.deleted, 0);
    assert_eq!(outcome.skipped, plan.files.len());
    assert!(
        outcome.problems.iter().any(|p| p.contains("left in place")),
        "{outcome:?}"
    );
}

#[test]
fn one_targets_failure_does_not_hold_back_another() {
    let inv = inventory(vec![
        with_run_state(Image::Windows),
        with_run_state(Image::Linux),
    ]);
    let plan = plan(&store(), &inv, Selection::All, Scope::RUN_STATE);
    let outcome = execute(&plan, &|state| {
        if state.image == "windows" {
            Err("stuck".to_owned())
        } else {
            Ok(crate::provider::Stopped::ShutDown)
        }
    });
    assert_eq!(outcome.stopped, 1);
    // Two files per image; only the Windows ones are held back.
    assert_eq!(outcome.skipped, 2);
}

#[test]
fn the_cached_iso_is_held_back_with_the_target_that_consumes_it() {
    // It is only ever deleted when Windows is in scope, so a Windows
    // teardown that failed has to keep it: deleting the 6.6 GB download a
    // rebuild needs, while reporting that nothing was deleted for that
    // image, is the opposite of the "safe to repeat" the guide promises.
    let mut inv = inventory(vec![with_run_state(Image::Windows)]);
    inv.iso = vec![FileInfo::new("/srv/vm/iso/win.iso", 1024, BUILT)];
    let plan = plan(
        &store(),
        &inv,
        Selection::One(Image::Windows),
        Scope::EVERYTHING,
    );

    let iso = plan
        .files
        .iter()
        .find(|f| f.path.to_string_lossy().contains("win.iso"))
        .expect("the iso is in the plan");
    assert_eq!(iso.image, Some(Image::Windows));

    let outcome = execute(&plan, &|_| Err("stuck".to_owned()));
    assert_eq!(outcome.deleted, 0);
    assert_eq!(outcome.skipped, plan.files.len());
}

#[test]
fn a_vm_that_was_not_running_is_not_counted_as_stopped() {
    let inv = inventory(vec![with_run_state(Image::Linux)]);
    let plan = plan(
        &store(),
        &inv,
        Selection::One(Image::Linux),
        Scope::RUN_STATE,
    );
    let outcome = execute(&plan, &|_| Ok(crate::provider::Stopped::WasNotRunning));
    assert_eq!(outcome.stopped, 0);
    assert_eq!(outcome.skipped, 0);
    assert!(render_outcome(&outcome, Scope::RUN_STATE).contains("stopped 0 VMs"));
}

#[test]
fn execution_reports_what_it_could_not_stop() {
    let inv = inventory(vec![with_run_state(Image::Linux)]);
    let plan = plan(
        &store(),
        &inv,
        Selection::One(Image::Linux),
        Scope::RUN_STATE,
    );
    let outcome = execute(&plan, &|_| Err("the hypervisor said no".to_owned()));
    assert_eq!(outcome.stopped, 0);
    assert_eq!(outcome.deleted, 0);
    assert_eq!(outcome.bytes_freed, 0);
    assert!(outcome.problems[0].contains("the hypervisor said no"));
}

#[test]
fn the_outcome_says_whether_a_rebuild_is_now_needed() {
    let outcome = TeardownOutcome {
        stopped: 1,
        deleted: 3,
        skipped: 0,
        bytes_freed: 1024 * 1024,
        problems: Vec::new(),
    };
    let plain = render_outcome(&outcome, Scope::RUN_STATE);
    assert!(
        plain.contains("stopped 1 VM, deleted 3 files, freed 1.0 MiB"),
        "{plain}"
    );
    assert!(plain.contains("golden images are untouched"), "{plain}");
    let purged = render_outcome(&outcome, Scope::EVERYTHING);
    assert!(purged.contains("build-image"), "{purged}");
}

/// A run directory has directories in it, so the teardown has to reach
/// through them; and the rule that it removes only empty ones is what keeps
/// anything unexpected inside for the next `vm status` to report.
#[test]
fn a_teardown_reaches_through_a_directory_and_stops_at_anything_left_in_one() {
    let dir = Scratch::new("remove_if_empty");
    std::fs::create_dir_all(dir.join("job")).expect("temp tree");
    std::fs::create_dir_all(dir.join("dist")).expect("temp tree");
    std::fs::write(dir.join("dist").join("src.tar"), b"x").expect("write");

    remove_if_empty(&dir);
    assert!(!dir.join("job").exists(), "an empty directory survived");
    assert!(dir.join("dist").join("src.tar").is_file());
    assert!(dir.is_dir(), "a directory with a file under it was removed");

    std::fs::remove_file(dir.join("dist").join("src.tar")).expect("remove");
    remove_if_empty(&dir);
    assert!(!dir.exists());
}
