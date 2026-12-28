use super::*;
use crate::runner::CommandOutput;
use crate::runner::fake::FakeRunner;
use crate::test_support::Scratch;

#[test]
fn an_error_page_is_not_mistaken_for_an_iso() {
    assert!(!plausible_iso(0));
    assert!(!plausible_iso(4096));
    assert!(!plausible_iso(MIN_PLAUSIBLE_ISO_BYTES - 1));
    assert!(plausible_iso(MIN_PLAUSIBLE_ISO_BYTES));
    assert!(plausible_iso(7_092_807_680));
}

#[test]
fn the_manual_instructions_name_the_page_and_the_exact_path() {
    let text = manual_instructions(Path::new(r"C:\vm\iso\windows11-enterprise-eval.iso"));
    assert!(text.contains(EVAL_PAGE), "{text}");
    assert!(
        text.contains(r"C:\vm\iso\windows11-enterprise-eval.iso"),
        "{text}"
    );
    assert!(text.contains("build-image windows"), "{text}");
}

#[test]
fn curl_is_preferred_and_follows_redirects() {
    let runner = FakeRunner::new().with_tool("curl", "/usr/bin/curl");
    let cmd = download_command(&runner, EVAL_FWLINK, Path::new("/vm/iso/win.iso"))
        .expect("curl is available");
    assert_eq!(cmd.program, "curl");
    assert!(
        cmd.args.contains(&"--location".to_owned()),
        "{:?}",
        cmd.args
    );
    assert!(cmd.args.contains(&"--fail".to_owned()), "{:?}", cmd.args);
    assert_eq!(cmd.args.last().map(String::as_str), Some(EVAL_FWLINK));
}

#[test]
fn wget_is_the_fallback_and_no_downloader_is_not_a_crash() {
    let runner = FakeRunner::new().with_tool("wget", "/usr/bin/wget");
    assert_eq!(
        download_command(&runner, EVAL_FWLINK, Path::new("/vm/iso/win.iso")).map(|c| c.program),
        Some("wget".to_owned())
    );
    let bare = FakeRunner::new();
    assert!(download_command(&bare, EVAL_FWLINK, Path::new("/vm/iso/win.iso")).is_none());
}

fn boot_images() -> BootImages {
    BootImages {
        bios: Some(PathBuf::from(r"C:\t\boot\etfsboot.com")),
        efi: PathBuf::from(r"C:\t\efi\microsoft\boot\efisys_noprompt.bin"),
    }
}

#[test]
fn the_repack_command_is_the_documented_one_for_windows_media() {
    let cmd = oscdimg_command(
        Path::new(r"C:\tools\oscdimg.exe"),
        Path::new(r"C:\t"),
        Path::new(r"C:\out.iso"),
        Some("CCCOMA_X64FRE_EN-US_DV9"),
        Some(&boot_images()),
    );
    assert_eq!(cmd.program, r"C:\tools\oscdimg.exe");
    // UDF only, no size limit, deduplicated: what installation media is.
    for flag in ["-m", "-o", "-u2", "-udfver102"] {
        assert!(cmd.args.contains(&flag.to_owned()), "{:?}", cmd.args);
    }
    assert!(
        cmd.args.contains(&"-lCCCOMA_X64FRE_EN-US_DV9".to_owned()),
        "{:?}",
        cmd.args
    );
    // The tree and the output go last, in that order.
    assert_eq!(
        &cmd.args[cmd.args.len() - 2..],
        [r"C:\t".to_owned(), r"C:\out.iso".to_owned()]
    );
    // One argument for both boot images, no spaces in it: a shell would
    // split it and there is no shell here.
    let bootdata = cmd
        .args
        .iter()
        .find(|a| a.starts_with("-bootdata:"))
        .expect("the boot images are what this repack is for");
    assert_eq!(
        bootdata,
        r"-bootdata:2#p0,e,bC:\t\boot\etfsboot.com#pEF,e,bC:\t\efi\microsoft\boot\efisys_noprompt.bin"
    );
    assert!(!bootdata.contains(' '), "{bootdata}");
    // The prompting image must not be the one packed: answering the prompt
    // is exactly what this avoids having to do.
    assert!(!bootdata.contains("efisys.bin"), "{bootdata}");
}

#[test]
fn media_without_a_bios_boot_image_is_packed_for_uefi_alone() {
    let efi_only = BootImages {
        bios: None,
        efi: PathBuf::from(r"C:\t\efi\microsoft\boot\efisys_noprompt.bin"),
    };
    assert_eq!(
        efi_only.bootdata_arg(),
        r"-bootdata:1#pEF,e,bC:\t\efi\microsoft\boot\efisys_noprompt.bin"
    );
}

#[test]
fn an_unlabelled_or_unbootable_pack_omits_those_flags_rather_than_passing_empty_ones() {
    let cmd = oscdimg_command(
        Path::new("oscdimg"),
        Path::new("/t"),
        Path::new("/out.iso"),
        Some("   "),
        None,
    );
    assert!(
        !cmd.args.iter().any(|a| a.starts_with("-l")),
        "{:?}",
        cmd.args
    );
    assert!(
        !cmd.args.iter().any(|a| a.starts_with("-bootdata")),
        "{:?}",
        cmd.args
    );
}

#[test]
fn the_efi_boot_image_is_required_and_the_bios_one_is_not() {
    let dir = Scratch::new("boot_images");
    std::fs::create_dir_all(dir.join("efi/microsoft/boot")).expect("temp tree");
    let missing = BootImages::locate(&dir).expect_err("no boot image yet");
    assert!(missing.contains("efisys_noprompt.bin"), "{missing}");

    std::fs::write(dir.join("efi/microsoft/boot/efisys_noprompt.bin"), b"x").expect("write");
    let found = BootImages::locate(&dir).expect("the EFI image is there");
    assert_eq!(found.bios, None);

    std::fs::create_dir_all(dir.join("boot")).expect("temp tree");
    std::fs::write(dir.join("boot/etfsboot.com"), b"x").expect("write");
    let both = BootImages::locate(&dir).expect("both images are there");
    assert!(both.bios.is_some());
}

#[test]
fn mounting_asks_again_until_the_volume_has_a_letter() {
    let script = mount_script(Path::new(r"C:\vm\iso\win.iso"));
    assert!(script.contains(r"'C:\vm\iso\win.iso'"), "{script}");
    assert!(script.contains("-StorageType ISO"), "{script}");
    // Mounted only if it is not already, because mounting a mounted image
    // is an error rather than a no-op.
    assert!(script.contains("if (-not $image.Attached)"), "{script}");
    // The letter arrives after the mount returns, so asking once is a
    // guess.
    assert!(script.contains("Start-Sleep"), "{script}");
    assert!(script.contains("DRIVE=$letter"), "{script}");
    assert!(script.contains("LABEL=$label"), "{script}");
    // `-f` is a string operator, not a parameter of Write-Output.
    assert!(!script.contains("\" -f "), "{script}");

    let dismount = dismount_script(Path::new(r"C:\vm\iso\win.iso"));
    assert!(dismount.contains("Dismount-DiskImage"), "{dismount}");
    assert!(dismount.contains("$image.Attached"), "{dismount}");
}

#[test]
fn the_repack_budget_is_two_copies_of_the_media() {
    assert_eq!(repack_budget_bytes(7_092_807_680), 14_185_615_360);
    assert_eq!(repack_budget_bytes(0), 0);
}

#[test]
fn a_copied_tree_keeps_its_shape_and_loses_the_read_only_attribute() {
    // Every file on a mounted ISO is read-only, Windows copies the
    // attribute along, and `remove_dir_all` over read-only files fails:
    // the transient tree would then be undeletable.
    let dir = Scratch::new("copy_tree");
    let from = dir.join("from");
    std::fs::create_dir_all(from.join("efi/microsoft/boot")).expect("temp tree");
    std::fs::write(from.join("setup.exe"), b"setup").expect("write");
    std::fs::write(from.join("efi/microsoft/boot/efisys_noprompt.bin"), b"boot").expect("write");
    let mut readonly = std::fs::metadata(from.join("setup.exe"))
        .expect("stat")
        .permissions();
    readonly.set_readonly(true);
    std::fs::set_permissions(from.join("setup.exe"), readonly).expect("set read-only");

    let to = dir.join("to");
    let (files, bytes) = copy_tree(&from, &to).expect("copy");
    assert_eq!(files, 2);
    assert_eq!(bytes, 9);
    assert!(to.join("efi/microsoft/boot/efisys_noprompt.bin").is_file());
    #[cfg(windows)]
    assert!(
        !std::fs::metadata(to.join("setup.exe"))
            .expect("stat")
            .permissions()
            .readonly()
    );
    // Which is the property that matters: the tree can be removed again.
    std::fs::remove_dir_all(&dir).expect("the transient tree has to be deletable");
}

fn mark(bytes: u64, checksum: &str) -> SourceMark {
    SourceMark {
        bytes,
        checksum: checksum.to_owned(),
    }
}

#[test]
fn a_cached_repack_is_reused_only_when_it_matches_the_download_it_came_from() {
    let iso = 7_092_807_680;
    let same = || Ok("crc32:11112222".to_owned());
    // The copy, the record beside it, and the download all agree.
    assert_eq!(
        cached_noprompt(
            Some(iso),
            Some(&mark(iso, "crc32:11112222")),
            Some(iso),
            &same
        ),
        Cached::Reuse
    );

    // A download of the same size with different contents is a different
    // revision, and an install from the old repack would install it.
    let repack = cached_noprompt(
        Some(iso),
        Some(&mark(iso, "crc32:33334444")),
        Some(iso),
        &same,
    );
    assert!(
        matches!(&repack, Cached::Repack(why) if why.contains("crc32:11112222")),
        "{repack:?}"
    );

    // A download of a different size does not need reading to decide.
    let cheap = std::cell::Cell::new(0);
    let counted = || {
        cheap.set(cheap.get() + 1);
        Ok("crc32:11112222".to_owned())
    };
    let resized = cached_noprompt(
        Some(iso),
        Some(&mark(iso, "crc32:11112222")),
        Some(iso + 4096),
        &counted,
    );
    assert!(matches!(resized, Cached::Repack(_)), "{resized:?}");
    assert_eq!(
        cheap.get(),
        0,
        "a size that already decided it must not cost a pass over 6.6 GB"
    );
}

#[test]
fn a_copy_with_no_original_behind_it_is_used_rather_than_re_downloaded() {
    // The copy is what the install boots. Fetching 6.6 GB again to remake a
    // file that is already there is the worst of the outcomes, so it is used
    // and the report says nothing checked it.
    let iso = 7_092_807_680;
    let unread = || Err("no such file".to_owned());
    let gone = cached_noprompt(Some(iso), Some(&mark(iso, "crc32:1")), None, &unread);
    assert!(
        matches!(&gone, Cached::ReuseUnchecked(why) if why.contains("not on disk")),
        "{gone:?}"
    );

    // Nor when neither the original nor a record of it is there.
    let bare = cached_noprompt(Some(iso), None, None, &unread);
    assert!(matches!(bare, Cached::ReuseUnchecked(_)), "{bare:?}");

    // But with the original there and nothing recording the copy's origin,
    // the copy is remade: that is the state every cache from before the
    // record existed is in, and it costs a repack once.
    let unrecorded = cached_noprompt(Some(iso), None, Some(iso), &unread);
    assert!(matches!(unrecorded, Cached::Repack(_)), "{unrecorded:?}");
}

#[test]
fn nothing_cached_or_too_small_to_be_an_iso_is_repacked() {
    let never = || Err("not asked".to_owned());
    assert!(matches!(
        cached_noprompt(None, None, Some(7_092_807_680), &never),
        Cached::Repack(_)
    ));
    let small = cached_noprompt(Some(4096), None, Some(7_092_807_680), &never);
    assert!(
        matches!(&small, Cached::Repack(why) if why.contains("too small")),
        "{small:?}"
    );
}

#[test]
fn the_record_of_what_a_copy_was_made_from_round_trips() {
    let written = mark(7_092_807_680, "crc32:deadbeef");
    let read = SourceMark::from_json(&written.to_json()).expect("round trip");
    assert_eq!(read, written);
    assert!(SourceMark::from_json("not json").is_err());
    // A record that cannot be read is no record, not a crash.
    let dir = Scratch::new("media_mark");
    assert_eq!(read_source_mark(&dir.join("missing.json")), None);
    std::fs::write(dir.join("broken.json"), b"{").expect("write");
    assert_eq!(read_source_mark(&dir.join("broken.json")), None);
}

/// A build that produced an image takes the repack back out: it is the
/// largest thing in the store that can simply be made again.
#[test]
fn a_finished_build_leaves_only_the_download_behind() {
    let dir = Scratch::new("media_discard");
    let store = Store::new(dir.join("store"));
    std::fs::create_dir_all(store.iso_dir()).expect("temp tree");
    let download = store.windows_iso();
    let copy = store.windows_iso_noprompt();
    let record = store.windows_iso_noprompt_source();
    for path in [&download, &copy, &record] {
        std::fs::write(path, b"pretend").expect("write");
    }

    // A failed build says what it is keeping, and keeps it.
    let note = kept_install_media(&store).expect("something is being kept");
    assert!(
        note.contains("windows11-enterprise-eval-noprompt.iso"),
        "{note}"
    );
    assert!(note.contains("purge windows --iso"), "{note}");
    assert!(copy.is_file());

    discard_install_media(&store);
    assert!(!copy.exists(), "the prompt-free copy is derived data");
    assert!(
        !record.exists(),
        "and so is the record of where it came from"
    );
    assert!(
        download.is_file(),
        "the download is the one file that cannot be made again from this host"
    );

    // Nothing left to remove is the ordinary case on the next build, and
    // nothing to report either.
    discard_install_media(&store);
    assert_eq!(kept_install_media(&store), None);
}

/// The mount script is one `powershell.exe` with `$ErrorActionPreference =
/// 'Stop'` in front of it, so an error record after `Mount-DiskImage` ends
/// it with the image attached and holding a drive letter. And the extraction
/// tree is the size of the media, so leaving it behind costs 6.6 GB.
#[test]
fn a_repack_that_failed_dismounts_the_media_and_leaves_no_tree_behind() {
    let dir = Scratch::new("repack_cleanup");
    let build_dir = dir.join("build");
    std::fs::create_dir_all(&build_dir).expect("temp tree");
    let store = Store::new(dir.join("store"));
    let source = dir.join("windows.iso");
    std::fs::write(&source, b"not really an iso").expect("write");

    let runner = FakeRunner::new()
        .with_tool(ISO_BUILDER, "/tools/oscdimg")
        .on(
            "Mount-DiskImage",
            CommandOutput::failed(1, "access is denied"),
        )
        .on("Dismount-DiskImage", CommandOutput::ok(String::new()));

    let error = repack_noprompt(&runner, &store, &source, &build_dir)
        .expect_err("the mount failed, so the repack did");
    assert!(error.contains("cannot mount"), "{error}");
    assert!(
        !build_dir.join("media-tree").exists(),
        "the extraction tree is transient on every path out"
    );
    assert!(!build_dir.join("noprompt.iso").exists(), "{error}");
    // And the image was let go of, whether or not the script that mounted it
    // got as far as saying so.
    let dismount = crate::runner::powershell(&dismount_script(&source));
    assert!(
        runner.calls().contains(&dismount.display()),
        "{:?}",
        runner.calls()
    );
}

#[test]
fn a_packed_iso_that_cannot_be_put_in_place_is_the_cleanup_sites_business() {
    // Moving the staged ISO into the media directory is part of the same
    // fallible step as packing it, because the file is another copy of the
    // media: the caller deletes it once, for either failure, and this half
    // therefore leaves it where the caller can find it.
    let dir = Scratch::new("install_packed");
    let staged = dir.join("noprompt.iso");
    std::fs::write(&staged, b"packed").expect("write");

    // A parent that is a file is the portable way for the directory not to
    // be makeable.
    let blocked = dir.join("blocked");
    std::fs::write(&blocked, b"not a directory").expect("write");
    let error = install_packed(&staged, &blocked.join("windows.iso"))
        .expect_err("the media directory cannot be created");
    assert!(error.contains("cannot create"), "{error}");
    assert!(staged.is_file(), "the staged ISO is the caller's to delete");

    // And on the way it is meant to go, the destination directory is made
    // and the staged copy does not survive as a second one.
    let destination = dir.join("iso").join("windows.iso");
    install_packed(&staged, &destination).expect("the move");
    assert!(destination.is_file());
    assert!(!staged.exists());
}

#[test]
fn the_pinned_link_is_the_fwlink_rather_than_the_build_specific_one() {
    // The `prss` URL embeds a build number and dies at the next revision.
    assert!(EVAL_FWLINK.contains("go.microsoft.com/fwlink"));
    assert!(!EVAL_FWLINK.contains("prss.microsoft.com"));
}
