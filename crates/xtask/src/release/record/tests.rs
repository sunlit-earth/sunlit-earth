use super::*;
use crate::provider::target::{Image, Target};

/// Untracked files are not dirt: the archive is of `HEAD`, so a file git has
/// never seen cannot reach the guest, and refusing over one would make the
/// command unusable in any working checkout.
#[test]
fn only_tracked_changes_make_a_tree_dirty() {
    assert!(!parse_dirty(""));
    assert!(!parse_dirty("\n  \n"));
    assert!(parse_dirty(" M crates/xtask/src/main.rs\n"));
    assert!(parse_dirty("A  new.rs\n"));
}

#[test]
fn a_build_record_round_trips() {
    let info = BuildInfo {
        format_version: BUILD_INFO_VERSION,
        target: Target::Linux.slug().to_owned(),
        arch: "x86_64".to_owned(),
        commit: "0123456789abcdef".to_owned(),
        describe: "v0.1.0-3-g0123456".to_owned(),
        dirty: false,
        built_utc: "2026-08-28T12:00:00Z".to_owned(),
        duration_secs: 1_234,
        channel: "1.100.0".to_owned(),
        toolchain: "rustc 1.100.0".to_owned(),
        builder: Builder::Vm(BuilderInfo {
            image: Image::LinuxBuilder.slug().to_owned(),
            template_hash: "crc32:deadbeef".to_owned(),
            built_utc: "2026-08-28T09:00:00Z".to_owned(),
            source: "ubuntu 22.04 cloud image".to_owned(),
            parent_checksum: None,
        }),
        linkage: Some(Linkage {
            needed: vec!["libc.so.6".to_owned(), "libm.so.6".to_owned()],
            glibc_floor: Some("2.35".to_owned()),
            imports: Vec::new(),
            crt_static: None,
        }),
        bundles: vec![BundleInfo {
            name: "sunlit-earth-0.1.0-linux-x86_64".to_owned(),
            archive: "sunlit-earth-0.1.0-linux-x86_64.tar.gz".to_owned(),
            entries: 17,
            texture_lookup_delta: Some(31.75),
        }],
        verified_in: Some(Image::Linux.slug().to_owned()),
        xtask_version: "0.1.0".to_owned(),
    };
    let parsed = BuildInfo::from_json(&info.to_json()).expect("round trip");
    assert_eq!(parsed, info);
    // The two facts a reader looks for first are the commit and the channel.
    let json = info.to_json();
    assert!(json.contains("\"commit\""), "{json}");
    assert!(json.contains("\"channel\": \"1.100.0\""), "{json}");
    assert!(json.contains("\"glibc_floor\": \"2.35\""), "{json}");
    // A Linux record carries no Windows fields at all rather than empty ones.
    assert!(!json.contains("crt_static"), "{json}");
    assert!(!json.contains("imports"), "{json}");
    // And the bundle section says what was written and what the two renders
    // in the desktop guest measured, which is decision 32 recorded rather
    // than claimed.
    assert!(
        json.contains("sunlit-earth-0.1.0-linux-x86_64.tar.gz"),
        "{json}"
    );
    assert!(json.contains("texture_lookup_delta"), "{json}");

    // A run with no bundle carries no bundle section at all, the way a
    // Linux record carries no Windows fields.
    let mut bare = info.clone();
    bare.bundles.clear();
    assert!(!bare.to_json().contains("bundle"), "{}", bare.to_json());

    // The two verification fields are the exception, and they are the
    // exception because the record travels inside the bundle: a reader who
    // never saw the command run has to be able to tell an unverified
    // release from one nobody wrote the field for.
    let mut unverified = info.clone();
    unverified.verified_in = None;
    if let Some(bundle) = unverified.bundles.first_mut() {
        bundle.texture_lookup_delta = None;
    }
    let json = unverified.to_json();
    assert!(json.contains("\"verified_in\": null"), "{json}");
    assert!(json.contains("\"texture_lookup_delta\": null"), "{json}");
    assert_eq!(BuildInfo::from_json(&json).expect("round trip"), unverified);

    // The other builder, which is told apart by the tag rather than by
    // which fields happen to be filled in.
    let mut hosted = info.clone();
    hosted.builder = Builder::Hosted(HostedInfo {
        runner_image: "macOS 26.0.20250901".to_owned(),
        run_id: Some("34055254636".to_owned()),
        run_url: Some(
            "https://github.com/sunlit-earth/sunlit-earth/actions/runs/34055254636".to_owned(),
        ),
    });
    hosted.linkage = None;
    let json = hosted.to_json();
    assert!(json.contains("\"kind\": \"hosted\""), "{json}");
    assert!(json.contains("34055254636"), "{json}");
    assert!(!json.contains("linkage"), "{json}");
    assert_eq!(BuildInfo::from_json(&json).expect("round trip"), hosted);
    assert!(
        info.to_json().contains("\"kind\": \"vm\""),
        "{}",
        info.to_json()
    );
}

#[test]
fn the_dist_directory_is_under_the_target_directory_and_per_platform() {
    for platform in Platform::ALL {
        let dir = dist_dir(platform);
        assert!(
            dir.ends_with(Path::new("dist").join(platform.slug())),
            "{dir:?}"
        );
    }
    let dirs: Vec<PathBuf> = Platform::ALL.into_iter().map(dist_dir).collect();
    for (index, dir) in dirs.iter().enumerate() {
        assert!(!dirs[index + 1..].contains(dir), "{dir:?} is not its own");
    }
}
