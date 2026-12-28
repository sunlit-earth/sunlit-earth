use super::*;

/// `vm status` counts the files in a run directory and `vm down` deletes
/// them, and neither looks a level deeper: an archive in a subdirectory of
/// one is eight megabytes that nothing accounts for and nothing removes.
#[test]
fn the_source_archive_sits_where_the_inventory_and_the_teardown_look() {
    let store = Store::new("/srv/vm");
    for target in Target::ALL {
        let builder = Image::builder(target);
        let archive = archive_path(&store, builder);
        assert_eq!(archive.parent(), Some(store.run_dir(builder).as_path()));
        assert_eq!(
            archive.file_name().and_then(|n| n.to_str()),
            Some("src.tar")
        );
    }
}

#[test]
fn the_toolchain_probe_is_quiet_when_there_is_no_toolchain() {
    for target in Target::ALL {
        let probe = toolchain_probe(target);
        assert!(probe.contains(TOOLCHAIN_MARKER), "{probe}");
        assert!(probe.contains("cargo"), "{probe}");
    }
    assert!(toolchain_probe(Target::Linux).ends_with("|| true"));
    assert!(toolchain_probe(Target::Windows).starts_with("if exist "));
    assert!(missing_toolchain(Image::WindowsBuilder).contains("vm build-image windows-builder"));
}
