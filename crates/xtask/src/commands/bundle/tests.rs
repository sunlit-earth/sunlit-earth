use super::*;

/// The closing line names the archive and what is in it, because the point
/// of a bundle is that a reader knows it is not just a binary. A bundle
/// nothing ran says that on the same line, because `--no-verify` writes an
/// archive that is in every other way the one a full run writes.
#[test]
fn the_closing_line_names_the_archive_and_whether_anything_ran_it() {
    let path = Path::new("/t/dist/linux/sunlit-earth-0.1.0-linux-x86_64.tar.gz");
    let verified = summary(path, true);
    assert!(
        verified.contains("sunlit-earth-0.1.0-linux-x86_64.tar.gz"),
        "{verified}"
    );
    assert!(verified.contains("textures"), "{verified}");
    assert!(!verified.contains("--no-verify"), "{verified}");

    let unverified = summary(path, false);
    assert!(unverified.starts_with(&verified), "{unverified}");
    assert!(unverified.contains("--no-verify"), "{unverified}");
    assert!(unverified.contains("verified_in"), "{unverified}");
}

/// The line a run without the assets prints after the verdict, instead of
/// a bundle. The verdict carries the advice where there is any, so an empty
/// file is not told to fetch from Git LFS.
#[test]
fn the_skip_says_what_is_missing_and_what_was_produced_anyway() {
    let text = skipped_note();
    assert!(!text.contains("git lfs"), "{text}");
    assert!(text.contains("grid"), "{text}");
    assert!(text.contains("loose binary"), "{text}");
}

/// The record names the runner, and the run where a workflow drove it.
#[test]
fn a_hosted_record_never_links_to_a_run_it_does_not_have() {
    let hosted = hosted_info();
    assert_ne!(hosted.runner_image, "");
    assert!(
        hosted.run_url.is_none() || hosted.run_id.is_some(),
        "{hosted:?}"
    );
}
