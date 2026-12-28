use semver::Version;
use serde_json::Value;
use sunlit_core::update::feed::*;

const FIXTURE: &str = include_str!("../fixtures/update_feed_v1.json");

fn version(text: &str) -> Version {
    Version::parse(text).unwrap()
}

fn entry(version: &str) -> Value {
    serde_json::json!({ "version": version })
}

fn feed_of(entries: &[Value]) -> Feed {
    let body = serde_json::json!({ "releases": entries }).to_string();
    parse(body.as_bytes()).unwrap()
}

fn versions(verdict: &Verdict) -> Vec<String> {
    match verdict {
        Verdict::UpToDate => Vec::new(),
        Verdict::Available(offer) => offer
            .releases
            .iter()
            .map(|release| release.version.to_string())
            .collect(),
    }
}

#[test]
fn the_reference_copy_reads_in_full() {
    let feed = parse(FIXTURE.as_bytes()).unwrap();
    let raw: Value = serde_json::from_str(FIXTURE).unwrap();
    let entries = raw["releases"].as_array().unwrap();
    assert_eq!(feed.releases.len(), entries.len());
    for (release, entry) in feed.releases.iter().zip(entries) {
        assert_eq!(release.version.to_string(), entry["version"]);
        assert!(release.date.is_some());
        assert_eq!(release.notes.as_deref(), entry["notes"].as_str());
        assert_eq!(
            release.highlights.len(),
            entry["highlights"].as_array().map_or(0, Vec::len)
        );
        assert_eq!(release.assets.len(), 7);
        for asset in release.assets.values() {
            assert!(asset.url.is_some());
            assert!(asset.size.is_some());
        }
    }
}

#[test]
fn every_archive_key_the_app_asks_for_is_in_the_reference_copy() {
    let feed = parse(FIXTURE.as_bytes()).unwrap();
    let keys = [
        asset_key("windows", "x86_64", false),
        asset_key("linux", "x86_64", false),
        asset_key("linux", "aarch64", false),
        asset_key("macos", "aarch64", true),
        asset_key("macos", "x86_64", true),
        asset_key("macos", "aarch64", false),
        asset_key("macos", "x86_64", false),
    ];
    let expected: Vec<&str> = feed.releases[0].assets.keys().map(String::as_str).collect();
    let mut asked: Vec<String> = keys.into_iter().map(Option::unwrap).collect();
    asked.sort();
    assert_eq!(asked, expected);
}

#[test]
fn asset_keys_name_the_platform_the_architecture_and_the_kind_of_mac_build() {
    assert_eq!(
        asset_key("windows", "x86_64", false).unwrap(),
        "windows-x86_64"
    );
    assert_eq!(
        asset_key("linux", "aarch64", false).unwrap(),
        "linux-aarch64"
    );
    assert_eq!(
        asset_key("macos", "aarch64", true).unwrap(),
        "macos-aarch64-app"
    );
    assert_eq!(
        asset_key("macos", "x86_64", false).unwrap(),
        "macos-x86_64-terminal"
    );
    assert_eq!(asset_key("freebsd", "x86_64", false), None);
}

#[test]
fn unknown_fields_are_ignored_at_every_level() {
    let mut raw: Value = serde_json::from_str(FIXTURE).unwrap();
    raw["format_note"] = Value::from("later");
    let first = &mut raw["releases"][0];
    first["signature"] = Value::from("abc");
    first["assets"]["windows-x86_64"]["sha256"] = Value::from("00ff");
    first["assets"]["windows-x86_64"]["mirrors"] = serde_json::json!([1, 2]);

    let extended = parse(raw.to_string().as_bytes()).unwrap();
    assert_eq!(extended, parse(FIXTURE.as_bytes()).unwrap());
}

#[test]
fn an_entry_that_cannot_be_read_is_skipped_and_its_neighbors_still_count() {
    let feed = feed_of(&[
        entry("0.9.0"),
        serde_json::json!({ "date": "2027-01-01" }),
        entry("v0.8.0"),
        entry("eight"),
        serde_json::json!({ "version": 8 }),
        Value::from("0.8.5"),
        entry("0.7.0"),
    ]);
    let read: Vec<String> = feed
        .releases
        .iter()
        .map(|r| r.version.to_string())
        .collect();
    assert_eq!(read, ["0.9.0", "0.7.0"]);
}

#[test]
fn a_field_of_the_wrong_kind_reads_as_missing() {
    let feed = feed_of(&[serde_json::json!({
        "version": "1.0.0",
        "date": "first of may",
        "notes": 3,
        "highlights": ["one", 2, "  ", " three "],
        "assets": { "linux-x86_64": "not an object", "windows-x86_64": { "url": 1, "size": "big" } },
    })]);
    let release = &feed.releases[0];
    assert_eq!(release.date, None);
    assert_eq!(release.notes, None);
    assert_eq!(release.highlights, ["one", "three"]);
    assert_eq!(release.assets.len(), 1);
    assert_eq!(
        release.assets["windows-x86_64"],
        Asset {
            url: None,
            size: None
        }
    );
}

#[test]
fn a_body_that_is_not_a_release_file_fails() {
    assert!(parse(b"<html>").is_err());
    assert!(parse(b"{}").is_err());
    assert!(parse(br#"{"releases": {}}"#).is_err());
    assert!(parse(br#"{"releases": []}"#).is_ok());
}

#[test]
fn a_body_over_the_limit_fails_and_one_at_it_is_read() {
    let limit = usize::try_from(BODY_LIMIT).unwrap();
    let mut at_limit = br#"{"releases": []}"#.to_vec();
    at_limit.resize(limit, b' ');
    assert!(parse(&at_limit).is_ok());
    at_limit.push(b' ');
    assert!(parse(&at_limit).is_err());
}

fn read_both(notes: &str, asset: &str) -> (Option<String>, Option<String>) {
    let feed = feed_of(&[serde_json::json!({
        "version": "1.0.0",
        "notes": notes,
        "assets": { "windows-x86_64": { "url": asset } },
    })]);
    let release = &feed.releases[0];
    (
        release.notes.clone(),
        release.assets["windows-x86_64"].url.clone(),
    )
}

#[test]
fn the_shapes_the_website_writes_are_kept() {
    let page = "https://github.com/sunlit-earth/sunlit-earth/releases/tag/v0.5.0";
    let archive = "https://github.com/sunlit-earth/sunlit-earth/releases/download/v0.5.0/sunlit-earth-0.5.0-windows-x86_64.zip";
    assert_eq!(
        read_both(page, archive),
        (Some(page.to_owned()), Some(archive.to_owned()))
    );
}

#[test]
fn a_url_on_any_host_is_kept() {
    for (page, archive) in [
        (
            "https://example.com/releases/0.6.0",
            "https://downloads.example.org/sunlit-earth/0.6.0/sunlit-earth-0.6.0-windows-x86_64.zip",
        ),
        (
            "http://mirror.example.net/sunlit-earth/v0.6.0.html",
            "http://mirror.example.net/sunlit-earth/v0.6.0/sunlit-earth-0.6.0+b2-linux-aarch64.tar.gz",
        ),
        (
            "https://codeberg.org/someone/sunlit-earth/releases/tag/v0.6.0?from=feed",
            "https://example.com/get?file=sunlit-earth-0.6.0-macos-aarch64.dmg",
        ),
    ] {
        assert_eq!(
            read_both(page, archive),
            (Some(page.to_owned()), Some(archive.to_owned())),
            "{page} {archive}"
        );
    }
}

#[test]
fn a_stable_build_is_not_offered_a_prerelease() {
    let feed = feed_of(&[entry("0.8.0-beta.1"), entry("0.7.0")]);
    assert_eq!(feed.verdict(&version("0.7.0")), Verdict::UpToDate);
    assert_eq!(versions(&feed.verdict(&version("0.6.0"))), ["0.7.0"]);
}

#[test]
fn a_prerelease_build_is_offered_a_newer_prerelease_and_a_newer_stable_release() {
    let feed = feed_of(&[entry("0.8.0-beta.2"), entry("0.7.0")]);
    assert_eq!(
        versions(&feed.verdict(&version("0.7.0-beta.1"))),
        ["0.8.0-beta.2", "0.7.0"]
    );
    assert_eq!(
        versions(&feed.verdict(&version("0.8.0-beta.1"))),
        ["0.8.0-beta.2"]
    );
}

#[test]
fn a_beta_is_offered_its_own_stable_release() {
    let feed = feed_of(&[entry("0.6.0"), entry("0.5.0")]);
    assert_eq!(versions(&feed.verdict(&version("0.6.0-beta.1"))), ["0.6.0"]);
}

#[test]
fn the_running_version_and_older_ones_are_up_to_date() {
    let feed = feed_of(&[entry("0.6.0"), entry("0.5.0")]);
    assert_eq!(feed.verdict(&version("0.6.0")), Verdict::UpToDate);
    assert_eq!(feed.verdict(&version("0.6.1")), Verdict::UpToDate);
    assert_eq!(feed_of(&[]).verdict(&version("0.6.0")), Verdict::UpToDate);
}

#[test]
fn what_changed_runs_from_the_offer_down_to_the_running_version_whatever_the_order() {
    let feed = feed_of(&[
        entry("0.6.1"),
        entry("0.5.0"),
        entry("0.8.0"),
        entry("0.6.0"),
        entry("0.7.0"),
    ]);
    assert_eq!(
        versions(&feed.verdict(&version("0.6.0"))),
        ["0.8.0", "0.7.0", "0.6.1"]
    );
}

#[test]
fn build_metadata_does_not_make_a_release_newer() {
    let feed = feed_of(&[entry("0.6.0+rebuild.2"), entry("0.6.0")]);
    assert_eq!(feed.verdict(&version("0.6.0")), Verdict::UpToDate);
    assert_eq!(
        versions(&feed.verdict(&version("0.5.0"))),
        ["0.6.0+rebuild.2"]
    );
}
