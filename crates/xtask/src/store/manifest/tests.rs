use super::*;
use crate::util::SECS_PER_DAY;

fn sample() -> Manifest {
    Manifest::new(
        Image::Windows,
        "crc32:deadbeef".to_owned(),
        1_755_600_000,
        "windows11-enterprise-eval.iso".to_owned(),
        "packer 1.11.2".to_owned(),
        vec![ImageRecord {
            file: "golden.qcow2".to_owned(),
            bytes: 21_474_836_480,
            checksum: "crc32:12345678".to_owned(),
        }],
    )
}

#[test]
fn a_manifest_round_trips_through_json() {
    let manifest = sample();
    let parsed = Manifest::from_json(&manifest.to_json()).expect("round trip");
    assert_eq!(parsed, manifest);
    assert_eq!(parsed.built_utc, "2025-08-19T10:40:00Z");
    assert_eq!(parsed.format_version, MANIFEST_VERSION);
}

#[test]
fn a_manifest_missing_optional_fields_still_parses() {
    let parsed = Manifest::from_json(r#"{"target":"linux","built_unix":10}"#)
        .expect("defaults fill the rest");
    assert_eq!(parsed.target, "linux");
    assert_eq!(parsed.built_unix, 10);
    assert_eq!(parsed.images, [] as [ImageRecord; 0]);
    assert_eq!(parsed.template_hash, "");
}

#[test]
fn a_manifest_with_a_field_from_the_future_still_parses() {
    let parsed = Manifest::from_json(r#"{"target":"linux","something_new":true}"#)
        .expect("unknown fields are ignored");
    assert_eq!(parsed.target, "linux");
}

#[test]
fn garbage_is_reported_rather_than_defaulted() {
    let err = Manifest::from_json("not json at all").unwrap_err();
    assert!(err.contains("malformed manifest"), "{err}");
}

#[test]
fn records_are_found_by_file_name() {
    let manifest = sample();
    assert_eq!(
        manifest.record_for("golden.qcow2").map(|r| r.bytes),
        Some(21_474_836_480)
    );
    assert!(manifest.record_for("golden.vhdx").is_none());
}

#[test]
fn a_manifest_from_before_there_were_four_images_reads_as_a_desktop_one() {
    let parsed = Manifest::from_json(r#"{"target":"windows","built_unix":10}"#)
        .expect("an older manifest parses");
    assert_eq!(parsed.image(), Some(Image::Windows));
    assert_eq!(sample().image(), Some(Image::Windows));
    // And an image nothing knows is not guessed at.
    let odd = Manifest::from_json(r#"{"image":"freebsd","target":"freebsd"}"#).expect("parses");
    assert_eq!(odd.image(), None);
}

/// A layer's licence is its parent's, so its expiry is measured from the
/// parent's build and not from its own. Provisioning a layer over a
/// two-month-old install must not reset the clock to today.
#[test]
fn a_layer_reads_its_evaluation_clock_off_its_parent() {
    let parent_built = 1_000 * SECS_PER_DAY;
    let layer = Manifest::new(
        Image::WindowsBuilder,
        "crc32:aaaa".to_owned(),
        parent_built + 60 * SECS_PER_DAY,
        "images/windows/golden.vhdx".to_owned(),
        "xtask".to_owned(),
        Vec::new(),
    )
    .with_parent(ParentRecord {
        image: Image::Windows.slug().to_owned(),
        file: "golden.vhdx".to_owned(),
        checksum: "crc32:12345678".to_owned(),
        built_unix: parent_built,
    });

    assert_eq!(layer.eval_epoch(), parent_built);
    let now = parent_built + 80 * SECS_PER_DAY;
    assert_eq!(
        layer.eval_state(Image::WindowsBuilder, now),
        Some(EvalState::Expiring {
            days_used: 80,
            days_left: 10
        }),
        "a layer provisioned 20 days ago over an 80-day-old install is 80 days in"
    );
    // Its own timestamp is what the template-currency check uses, so it is
    // still recorded and still readable.
    assert_eq!(layer.built_unix, parent_built + 60 * SECS_PER_DAY);
    let parsed = Manifest::from_json(&layer.to_json()).expect("round trip");
    assert_eq!(parsed, layer);
    assert_eq!(parsed.image(), Some(Image::WindowsBuilder));
    assert_eq!(parsed.target, "windows");
}

#[test]
fn currency_compares_against_the_repo_templates() {
    let manifest = sample();
    assert_eq!(manifest.currency(Some("crc32:deadbeef")), Currency::Current);
    assert_eq!(manifest.currency(None), Currency::Unknown);
    assert_eq!(
        manifest.currency(Some("crc32:0000ffff")),
        Currency::Stale {
            built_from: "crc32:deadbeef".to_owned(),
            repo_has: "crc32:0000ffff".to_owned(),
        }
    );
}

#[test]
fn the_evaluation_clock_has_three_bands_with_exact_boundaries() {
    let built = 1_000 * SECS_PER_DAY;
    let at = |day: u64| eval_state(built, built + day * SECS_PER_DAY);

    assert_eq!(
        at(0),
        EvalState::Fresh {
            days_used: 0,
            days_left: 90
        }
    );
    assert_eq!(
        at(74),
        EvalState::Fresh {
            days_used: 74,
            days_left: 16
        }
    );
    assert_eq!(
        at(75),
        EvalState::Expiring {
            days_used: 75,
            days_left: 15
        }
    );
    assert_eq!(
        at(89),
        EvalState::Expiring {
            days_used: 89,
            days_left: 1
        }
    );
    assert_eq!(
        at(90),
        EvalState::Expired {
            days_used: 90,
            days_over: 0
        }
    );
    assert_eq!(
        at(120),
        EvalState::Expired {
            days_used: 120,
            days_over: 30
        }
    );
    assert!(at(90).is_expired());
    assert!(!at(89).is_expired());
}

#[test]
fn a_partial_day_does_not_advance_the_clock() {
    let built = 1_000 * SECS_PER_DAY;
    let almost = built + 90 * SECS_PER_DAY - 1;
    assert!(!eval_state(built, almost).is_expired());
    assert!(eval_state(built, almost + 1).is_expired());
}

#[test]
fn a_build_stamped_in_the_future_reads_as_brand_new() {
    let now = 1_000 * SECS_PER_DAY;
    let built = now + 30 * SECS_PER_DAY;
    assert_eq!(
        eval_state(built, now),
        EvalState::Fresh {
            days_used: 0,
            days_left: 90
        }
    );
}

#[test]
fn only_the_windows_installation_carries_an_evaluation_state() {
    let manifest = sample();
    let now = manifest.built_unix + 100 * SECS_PER_DAY;
    assert!(manifest.eval_state(Image::Windows, now).is_some());
    assert!(manifest.eval_state(Image::WindowsBuilder, now).is_some());
    assert!(manifest.eval_state(Image::Linux, now).is_none());
    assert!(manifest.eval_state(Image::LinuxBuilder, now).is_none());
}

#[test]
fn the_expiry_summaries_say_what_to_do_about_it() {
    let built = 0;
    assert!(
        eval_state(built, 80 * SECS_PER_DAY)
            .summary()
            .contains("vm build-image windows")
    );
    assert!(
        eval_state(built, 95 * SECS_PER_DAY)
            .summary()
            .contains("shuts itself down hourly")
    );
}
