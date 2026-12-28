use super::fixtures::{BUILT, PARENT_CHECKSUM, TEMPLATE, attached_layer, healthy};
use super::*;
use crate::provider::target::ProviderKind;
use crate::store::state::StartReason;
use crate::util::SECS_PER_DAY;

#[test]
fn a_healthy_current_image_is_ok() {
    let entry = healthy(Image::Linux);
    assert_eq!(entry.condition(BUILT + SECS_PER_DAY), ImageCondition::Ok);
    assert_eq!(
        attached_layer().condition(BUILT + SECS_PER_DAY),
        ImageCondition::Ok
    );
}

#[test]
fn no_image_is_missing_whatever_else_is_wrong() {
    let mut entry = healthy(Image::Windows);
    entry.images.clear();
    entry.manifest_error = Some("broken".to_owned());
    assert_eq!(
        entry.condition(BUILT + 200 * SECS_PER_DAY),
        ImageCondition::Missing
    );
}

#[test]
fn an_image_without_a_manifest_says_so_and_does_not_pretend_to_be_ok() {
    let mut entry = healthy(Image::Linux);
    entry.manifest = None;
    let condition = entry.condition(BUILT);
    assert_eq!(condition.label(), "no manifest");
    assert!(condition.detail().contains("no manifest"), "{condition:?}");
}

#[test]
fn an_unmanifested_windows_image_blocks_a_boot_and_a_linux_one_does_not() {
    // The manifest is the only record of when the evaluation licence
    // started. Losing it for the Windows image means losing the answer to
    // the question decision 5 exists to ask.
    for image in [Image::Windows, Image::WindowsBuilder] {
        let mut windows = healthy(image);
        windows.manifest = None;
        let condition = windows.condition(BUILT);
        assert!(condition.blocks_boot(), "{image}: {condition:?}");
        assert!(
            condition.detail().contains("evaluation age"),
            "{image}: {condition:?}"
        );
    }

    for image in [Image::Linux, Image::LinuxBuilder] {
        let mut linux = healthy(image);
        linux.manifest = None;
        let condition = linux.condition(BUILT);
        assert!(!condition.blocks_boot(), "{image}: {condition:?}");
        assert!(
            condition.detail().contains("current"),
            "{image}: {condition:?}"
        );
    }
}

#[test]
fn a_manifest_that_failed_to_parse_carries_its_reason_forward() {
    let mut entry = healthy(Image::Linux);
    entry.manifest = None;
    entry.manifest_error = Some("malformed manifest: expected value".to_owned());
    assert!(entry.condition(BUILT).detail().contains("expected value"));
}

#[test]
fn a_truncated_image_is_corrupt() {
    let mut entry = healthy(Image::Linux);
    entry.images[0].bytes = 17;
    let condition = entry.condition(BUILT);
    assert_eq!(condition.label(), "corrupt");
    assert!(condition.detail().contains("17 bytes"), "{condition:?}");
    assert!(condition.blocks_boot());
}

/// The four image directories hold four manifests of the same shape, and
/// the only thing that says which is which is the slug inside. A manifest in
/// the wrong directory would otherwise date and size the wrong disk, and for
/// the Windows one that means reading an evaluation clock that belongs to
/// something else.
#[test]
fn a_manifest_from_another_image_is_corrupt_rather_than_believed() {
    let mut entry = healthy(Image::Linux);
    entry.manifest = Some(super::fixtures::manifest(
        Image::LinuxBuilder,
        "golden.qcow2",
        20 * 1024 * 1024 * 1024,
    ));
    let condition = entry.condition(BUILT);
    assert_eq!(condition.label(), "corrupt");
    assert!(
        condition.detail().contains("linux-builder image's"),
        "{condition:?}"
    );
    assert!(condition.blocks_boot());
}

#[test]
fn an_image_the_manifest_lists_but_the_directory_lacks_is_corrupt() {
    let mut entry = healthy(Image::Windows);
    entry.images[0] = FileInfo::new("/srv/vm/images/windows/golden.vhdx", 1, BUILT);
    assert_eq!(entry.condition(BUILT).label(), "corrupt");
}

#[test]
fn corruption_outranks_expiry_and_staleness() {
    let mut entry = healthy(Image::Windows);
    entry.images[0].bytes = 17;
    entry.template_hash = Some("crc32:ffffffff".to_owned());
    assert_eq!(
        entry.condition(BUILT + 200 * SECS_PER_DAY).label(),
        "corrupt"
    );
}

/// The three ways a layer comes away from the disk it was built over. All
/// three block a boot: Hyper-V would refuse the attach with a message about
/// a broken chain, and qcow2 would read garbage without refusing at all.
#[test]
fn a_layer_whose_parent_moved_under_it_is_detached() {
    // The base was rebuilt, which is the case this exists for.
    let mut rebuilt = attached_layer();
    rebuilt.parent.as_mut().expect("a layer has one").checksum = Some("crc32:99999999".to_owned());
    let condition = rebuilt.condition(BUILT);
    assert_eq!(condition.label(), "detached");
    assert!(condition.detail().contains("was rebuilt"), "{condition:?}");
    assert!(
        condition.detail().contains(PARENT_CHECKSUM),
        "{condition:?}"
    );
    assert!(condition.blocks_boot());

    // The base is gone entirely.
    let mut gone = attached_layer();
    gone.parent.as_mut().expect("a layer has one").present = false;
    let condition = gone.condition(BUILT);
    assert_eq!(condition.label(), "detached");
    assert!(
        condition.detail().contains("not in the store"),
        "{condition:?}"
    );

    // The base is there and its manifest says nothing about the file.
    let mut unlisted = attached_layer();
    unlisted.parent.as_mut().expect("a layer has one").checksum = None;
    assert_eq!(unlisted.condition(BUILT).label(), "detached");

    // And a layer that never recorded what it was built over.
    let mut anonymous = attached_layer();
    anonymous
        .manifest
        .as_mut()
        .expect("the fixture has one")
        .parent = None;
    let condition = anonymous.condition(BUILT);
    assert_eq!(condition.label(), "detached");
    assert!(condition.detail().contains("does not say"), "{condition:?}");
}

#[test]
fn detachment_outranks_the_clock_because_the_clock_is_the_parents() {
    let mut entry = attached_layer();
    entry.parent.as_mut().expect("a layer has one").present = false;
    assert_eq!(
        entry.condition(BUILT + 200 * SECS_PER_DAY).label(),
        "detached"
    );
    // A base is never detached, whatever else is wrong with it.
    for image in [Image::Windows, Image::Linux, Image::LinuxBuilder] {
        let entry = healthy(image);
        assert_ne!(entry.condition(BUILT).label(), "detached", "{image}");
    }
}

/// A layer inherits its parent's installation, so it inherits the clock:
/// provisioning one over an eighty-day-old Windows must not read as new.
#[test]
fn a_layer_expires_when_the_installation_under_it_does() {
    let mut entry = attached_layer();
    // Provisioned today, over a parent installed 95 days ago.
    let parent_built = BUILT - 95 * SECS_PER_DAY;
    let manifest = entry.manifest.as_mut().expect("the fixture has one");
    manifest.built_unix = BUILT;
    manifest
        .parent
        .as_mut()
        .expect("a layer has one")
        .built_unix = parent_built;
    let condition = entry.condition(BUILT);
    assert_eq!(condition.label(), "expired");
    assert!(condition.blocks_boot());
}

#[test]
fn expiry_outranks_staleness_because_a_rebuild_fixes_both() {
    let mut entry = healthy(Image::Windows);
    entry.template_hash = Some("crc32:ffffffff".to_owned());
    assert_eq!(
        entry.condition(BUILT + 100 * SECS_PER_DAY).label(),
        "expired"
    );
}

#[test]
fn staleness_outranks_the_expiry_warning_window() {
    let mut entry = healthy(Image::Windows);
    entry.template_hash = Some("crc32:ffffffff".to_owned());
    let condition = entry.condition(BUILT + 80 * SECS_PER_DAY);
    assert_eq!(condition.label(), "stale");
    assert!(condition.detail().contains(TEMPLATE), "{condition:?}");
    assert!(!condition.blocks_boot());
}

#[test]
fn the_expiry_warning_window_shows_when_nothing_else_is_wrong() {
    let entry = healthy(Image::Windows);
    assert_eq!(
        entry.condition(BUILT + 80 * SECS_PER_DAY).label(),
        "expiring"
    );
}

#[test]
fn the_linux_images_never_expire_however_old_they_are() {
    for image in [Image::Linux, Image::LinuxBuilder] {
        assert_eq!(
            healthy(image).condition(BUILT + 900 * SECS_PER_DAY),
            ImageCondition::Ok,
            "{image}"
        );
    }
}

#[test]
fn unreadable_repo_templates_do_not_declare_an_image_stale() {
    let mut entry = healthy(Image::Linux);
    entry.template_hash = None;
    assert_eq!(entry.condition(BUILT), ImageCondition::Ok);
}

#[test]
fn only_missing_corrupt_detached_and_expired_block_a_boot() {
    assert!(ImageCondition::Missing.blocks_boot());
    assert!(
        ImageCondition::Corrupt {
            detail: String::new()
        }
        .blocks_boot()
    );
    assert!(
        ImageCondition::Detached {
            detail: String::new()
        }
        .blocks_boot()
    );
    assert!(
        ImageCondition::Expired {
            state: crate::store::manifest::eval_state(0, 200 * SECS_PER_DAY)
        }
        .blocks_boot()
    );
    assert!(!ImageCondition::Ok.blocks_boot());
    assert!(
        !ImageCondition::Stale {
            built_from: String::new(),
            repo_has: String::new()
        }
        .blocks_boot()
    );
}

#[test]
fn footprints_separate_what_destroy_frees_from_what_purge_frees() {
    let mut entry = healthy(Image::Linux);
    entry.run_files = vec![
        FileInfo::new("/srv/vm/run/linux/overlay.qcow2", 3 * 1024 * 1024, BUILT),
        FileInfo::new("/srv/vm/run/linux/vm.json", 512, BUILT),
    ];
    assert_eq!(entry.image_bytes(), 20 * 1024 * 1024 * 1024);
    assert_eq!(entry.run_bytes(), 3 * 1024 * 1024 + 512);
    assert_eq!(entry.total_bytes(), entry.image_bytes() + entry.run_bytes());
}

#[test]
fn an_inventory_totals_images_run_state_and_isos() {
    let mut inventory = super::fixtures::inventory(vec![
        healthy(Image::Windows),
        super::fixtures::empty(Image::Linux),
    ]);
    inventory.iso = vec![FileInfo::new("/srv/vm/iso/win.iso", 1024, BUILT)];
    assert_eq!(inventory.total_bytes(), 20 * 1024 * 1024 * 1024 + 1024);
    assert!(inventory.for_image(Image::Windows).is_some());
    assert!(inventory.for_image(Image::WindowsBuilder).is_none());
    assert_eq!(inventory.recorded_vms(), [] as [&RunState; 0]);
}

#[test]
fn recorded_vms_come_from_the_state_files() {
    let mut entry = healthy(Image::Linux);
    entry.state = Some(RunState::new(
        Image::Linux,
        ProviderKind::Qemu,
        "/srv/vm/run/linux/overlay.qcow2".into(),
        StartReason::Keep,
        BUILT,
    ));
    let inventory = super::fixtures::inventory(vec![entry]);
    assert_eq!(inventory.recorded_vms().len(), 1);
    assert_eq!(inventory.recorded_vms()[0].vm_name, "sunlit-e2e-linux");
}
