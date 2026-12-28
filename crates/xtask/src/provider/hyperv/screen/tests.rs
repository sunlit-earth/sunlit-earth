use super::*;

/// The two kinds of guest get opposite advice, and each has to get its own.
#[test]
fn what_the_console_offers_depends_on_whether_the_guest_was_handed_over() {
    let handed_over = view_note(Target::Windows, true);
    assert!(handed_over.contains("resized"), "{handed_over}");
    assert!(handed_over.contains("tester"), "{handed_over}");
    assert!(handed_over.contains("no password"), "{handed_over}");

    let not = view_note(Target::Windows, false);
    assert!(not.contains("no enhanced session"), "{not}");
    assert!(not.contains("asks for nothing"), "{not}");
    // Not a word about leaving the password blank: there is none to leave
    // blank in a guest that was never handed over.
    assert!(!not.contains("leave that field empty"), "{not}");
    // And the case where the sentence above is wrong is covered, from the
    // shared constant rather than in words of its own.
    assert!(not.contains(CREDENTIAL_DIALOG_CAVEAT), "{not}");
}

/// The override can put the Linux guest on this hypervisor, and every
/// sentence about accounts, blank passwords and Remote Desktop Services is
/// about the Windows guest's hand-over, which that guest never gets.
#[test]
fn a_linux_guest_on_this_hypervisor_is_not_described_as_a_windows_one() {
    for handed_over in [false, true] {
        let text = view_note(Target::Linux, handed_over);
        assert!(text.contains("linux"), "{text}");
        assert!(text.contains("basic console session"), "{text}");
        assert!(!text.contains("tester"), "{text}");
        assert!(!text.contains("leave that field empty"), "{text}");
        assert!(!text.contains(CREDENTIAL_DIALOG_CAVEAT), "{text}");
        assert!(!text.contains("Remote Desktop Services"), "{text}");
    }
}

/// The advice is safe whichever guest is reading it; the explanation is a
/// guess, so it may not read as a diagnosis. Three guests reach this text
/// and only one of them has a stale golden image behind it.
#[test]
fn the_credential_dialog_caveat_advises_before_it_explains_and_names_every_cause() {
    let text = CREDENTIAL_DIALOG_CAVEAT;
    let advice = text.find("cancel it rather than signing in").expect(text);
    let cause = text.find("more than one cause").expect(text);
    assert!(advice < cause, "{text}");
    // The common one, with the command that ends it.
    assert!(
        text.contains("cargo xtask vm build-image windows"),
        "{text}"
    );
    // And the two it would misdiagnose: a hand-over that got as far as the
    // service, and a build guest, whose reader is running that command
    // already and has no image to rebuild.
    assert!(text.contains("failed before the guest confirmed"), "{text}");
    assert!(text.contains("still being installed"), "{text}");
}

/// The largest mode that fits, and no larger than the screen it will be
/// shown on.
#[test]
fn the_console_grows_to_the_host_screen_and_no_further() {
    // The 3440x1440 ultrawide this was written on, where the largest mode
    // fits with room to spare.
    assert_eq!(console_resolution(None, Some((3440, 1400))), (1920, 1080));
    // A 1080p screen, where it does not: 1080 plus the window's own
    // furniture is taller than the screen, and 1600x900 is the next one
    // down that fits.
    assert_eq!(console_resolution(None, Some((1920, 1040))), (1600, 900));
    // A 1366x768 panel has room for none of the larger modes, so it keeps
    // what a guest would have picked for itself.
    assert_eq!(console_resolution(None, Some((1366, 728))), (1024, 768));
    // A screen size nobody could read is not a licence to guess.
    assert_eq!(console_resolution(None, None), CONSOLE_MODES[0]);
    // An explicit request wins, including one bigger than any mode here.
    assert_eq!(
        console_resolution(Some((2560, 1440)), Some((1366, 728))),
        (2560, 1440)
    );
}

/// The query and its parser are two halves of one thing, and the half that
/// can be checked here is that the parser reads what the script prints.
#[test]
fn the_work_area_query_and_its_parser_agree() {
    let script = work_area_script();
    assert!(script.contains(WORK_AREA_MARK), "{script}");
    assert_eq!(
        parse_work_area(&format!("noise\n{WORK_AREA_MARK}3440x1400\n")),
        Some((3440, 1400))
    );
    // A host with no screen prints no marker, which is not a failure.
    assert_eq!(parse_work_area("nothing here"), None);
    assert_eq!(parse_work_area(&format!("{WORK_AREA_MARK}wide")), None);
}
