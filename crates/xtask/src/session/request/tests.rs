use super::*;

/// Only one image carries four desktops, so only one guest can be asked
/// which to use, and the other refuses rather than ignoring the flag.
///
/// Ignoring it is the failure this guards: a Windows run that recorded a
/// desktop nobody could boot into would have `vm status` naming an XFCE
/// session on a guest that has no such thing, and the run's results would be
/// about a desktop nobody chose.
#[test]
fn only_the_linux_guest_can_be_asked_which_desktop_to_boot() {
    for desktop in Desktop::ALL {
        assert_eq!(
            desktop_for(Image::Linux, Some(desktop)),
            Ok(Some(desktop)),
            "{desktop}"
        );
        let refusal = desktop_for(Image::Windows, Some(desktop))
            .expect_err("the Windows image has one desktop");
        // What was asked for and why it cannot be, both in the message: the
        // flag is right for the other image rather than wrong everywhere.
        assert!(refusal.contains(desktop.flag()), "{refusal}");
        assert!(refusal.contains("Debian 13 guest option"), "{refusal}");

        // The Linux builder is the sharper case: it has no desktop at all,
        // and saying "the other image has one" would send somebody looking
        // for a session that is not in there. The Windows builder is not
        // that case, because it logs on the session its parent was built
        // with, so it gets the same refusal the desktop image gets.
        let refusal = desktop_for(Image::LinuxBuilder, Some(desktop))
            .expect_err("the Linux builder has no desktop");
        assert!(refusal.contains("no desktop at all"), "{refusal}");
        let refusal = desktop_for(Image::WindowsBuilder, Some(desktop))
            .expect_err("the Windows builder has one desktop");
        assert!(refusal.contains("Debian 13 guest option"), "{refusal}");
        assert!(!refusal.contains("no desktop at all"), "{refusal}");
    }
    // Neither guest has to be asked. On Linux that is the image's own
    // default session, which is the whole point of the flag being optional.
    for image in Image::ALL {
        assert_eq!(desktop_for(image, None), Ok(None), "{image}");
    }
}

#[test]
fn a_session_type_is_asked_of_the_linux_guest_alone_and_defaults_to_kde() {
    let wayland = Some(SessionType::Wayland);
    assert_eq!(
        login_for(Image::Linux, None, wayland),
        Ok(Login::new(Desktop::Kde, SessionType::Wayland).ok())
    );
    assert_eq!(
        login_for(Image::Linux, Some(Desktop::Gnome), wayland),
        Ok(Login::new(Desktop::Gnome, SessionType::Wayland).ok())
    );
    assert_eq!(
        login_for(Image::Linux, Some(Desktop::Xfce), None),
        Ok(Login::new(Desktop::Xfce, SessionType::X11).ok()),
        "a desktop alone is its X11 session, as it always was"
    );
    assert_eq!(login_for(Image::Linux, None, None), Ok(None));
    let refusal = login_for(Image::Linux, Some(Desktop::Cinnamon), wayland)
        .expect_err("Cinnamon has no Wayland session here");
    assert!(refusal.contains("--desktop gnome"), "{refusal}");

    let refusal = login_for(Image::Windows, None, wayland).expect_err("the Windows image has one");
    assert!(refusal.contains("Debian 13 guest option"), "{refusal}");
    let refusal = login_for(Image::Windows, None, Some(SessionType::X11))
        .expect_err("even the one it would have anyway");
    assert!(refusal.contains("--session-type x11"), "{refusal}");
    let refusal = login_for(Image::LinuxBuilder, None, wayland)
        .expect_err("the Linux builder has no desktop");
    assert!(refusal.contains("no desktop at all"), "{refusal}");
}

#[test]
fn a_wayland_guest_is_refused_a_second_screen_and_an_x11_one_is_not() {
    let request = |session_type, screens| BootRequest {
        desktop: Some(Desktop::Gnome),
        session_type,
        screens,
    };
    let refusal = request(Some(SessionType::Wayland), 2)
        .check(Image::Linux)
        .expect_err("xrandr cannot place a Wayland session's outputs");
    assert!(refusal.contains("--screens 2"), "{refusal}");
    assert!(refusal.contains("--session-type x11"), "{refusal}");
    assert!(refusal.contains("GNOME (Wayland)"), "{refusal}");
    assert!(
        request(Some(SessionType::Wayland), 1)
            .check(Image::Linux)
            .is_ok()
    );
    assert!(
        request(Some(SessionType::X11), 2)
            .check(Image::Linux)
            .is_ok()
    );
    assert!(request(None, 2).check(Image::Linux).is_ok());
    assert_eq!(BootRequest::PLAIN.check(Image::Windows), Ok((None, 1)));

    let sway = BootRequest {
        desktop: Some(Desktop::Sway),
        session_type: None,
        screens: 2,
    };
    let refusal = sway.check(Image::Linux).expect_err("sway is Wayland only");
    assert!(refusal.contains("sway (Wayland)"), "{refusal}");
    assert!(refusal.contains("no X11 session"), "{refusal}");
    assert!(!refusal.contains("--session-type"), "{refusal}");
}

#[test]
fn only_the_linux_guest_can_be_asked_for_more_than_one_screen() {
    assert_eq!(screens_for(Image::Linux, 2), Ok(2));
    assert_eq!(screens_for(Image::Linux, MAX_SCREENS), Ok(MAX_SCREENS));

    // Windows is the refusal that has to explain itself, because the flag
    // exists, the guest is a real desktop, and the thing that cannot do it
    // is the video adapter rather than the xtask.
    let refusal = screens_for(Image::Windows, 2).expect_err("one head, one screen");
    assert!(refusal.contains("--screens 2"), "{refusal}");
    assert!(refusal.contains("display driver"), "{refusal}");
    let refusal = screens_for(Image::LinuxBuilder, 2).expect_err("no session to put a screen in");
    assert!(refusal.contains("no desktop at all"), "{refusal}");

    let refusal = screens_for(Image::Linux, MAX_SCREENS + 1).expect_err("past the cap");
    assert!(refusal.contains(&MAX_SCREENS.to_string()), "{refusal}");
    let refusal = screens_for(Image::Linux, 0).expect_err("a guest has at least one screen");
    assert!(refusal.contains("--screens 0"), "{refusal}");

    // One is what every guest already has, so no image refuses it: a flag
    // that changes nothing is not worth a refusal, and every boot that does
    // not mention screens passes exactly this.
    for image in Image::ALL {
        assert_eq!(screens_for(image, 1), Ok(1), "{image}");
    }
}
