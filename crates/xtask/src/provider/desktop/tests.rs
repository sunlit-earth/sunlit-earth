use super::*;

fn accepted() -> Vec<Login> {
    SessionType::ALL
        .into_iter()
        .flat_map(|t| Desktop::ALL.map(|d| Login::new(d, t)))
        .filter_map(Result::ok)
        .collect()
}

/// Where sddm looks for a session of this type.
fn session_dir(session_type: SessionType) -> &'static str {
    match session_type {
        SessionType::X11 => "/usr/share/xsessions",
        SessionType::Wayland => "/usr/share/wayland-sessions",
    }
}

fn names_of(session_type: SessionType) -> Vec<&'static str> {
    accepted()
        .into_iter()
        .filter(|login| login.session_type() == session_type)
        .map(Login::session)
        .collect()
}

#[test]
fn every_desktop_has_a_flag_and_a_label_of_its_own() {
    for (index, desktop) in Desktop::ALL.into_iter().enumerate() {
        assert_eq!(Desktop::parse(desktop.flag()), Some(desktop));
        for other in &Desktop::ALL[index + 1..] {
            assert_ne!(desktop.flag(), other.flag());
            assert_ne!(desktop.label(), other.label());
            assert_ne!(desktop.current_desktop(), other.current_desktop());
        }
    }
    assert_eq!(Desktop::parse("KDE"), None, "the record stores the flag");
    assert_eq!(Desktop::parse(""), None);
    assert_eq!(Desktop::parse("mate"), None);
}

#[test]
fn every_accepted_pair_has_a_session_and_a_label_of_its_own() {
    let logins = accepted();
    for (index, login) in logins.iter().enumerate() {
        for other in &logins[index + 1..] {
            assert_ne!(login.session(), other.session(), "{login:?} {other:?}");
            assert_ne!(login.label(), other.label(), "{login:?} {other:?}");
        }
    }
    assert!(
        !names_of(SessionType::Wayland).is_empty(),
        "no desktop has a Wayland session"
    );
}

#[test]
fn the_x11_sessions_are_the_ones_every_desktop_had_before() {
    assert_eq!(Desktop::Kde.session(SessionType::X11), Some("plasmax11"));
    assert_eq!(Desktop::Gnome.session(SessionType::X11), Some("gnome-xorg"));
    assert_eq!(Desktop::Xfce.session(SessionType::X11), Some("xfce"));
    assert_eq!(
        Desktop::Cinnamon.session(SessionType::X11),
        Some("cinnamon")
    );
    assert_eq!(Login::IMAGE_DEFAULT.session(), "plasmax11");
}

#[test]
fn wayland_gnome_is_not_the_basename_both_session_directories_have() {
    // sddm resolves the name in the X11 directory first, so `gnome` would
    // start GNOME on Xorg while every record said Wayland.
    assert_ne!(Desktop::Gnome.session(SessionType::Wayland), Some("gnome"));
}

#[test]
fn a_desktop_without_a_wayland_session_is_refused_naming_the_ones_with_one() {
    for desktop in [Desktop::Xfce, Desktop::Cinnamon] {
        let refusal = Login::new(desktop, SessionType::Wayland)
            .expect_err("no Wayland session for this desktop");
        assert!(
            refusal.contains(&format!("--desktop {desktop} --session-type wayland")),
            "{refusal}"
        );
        assert!(refusal.contains("--desktop kde"), "{refusal}");
        assert!(refusal.contains("--desktop gnome"), "{refusal}");
        assert!(refusal.contains("--session-type x11"), "{refusal}");
    }
}

#[test]
fn sway_and_i3_have_one_session_each_and_get_it_by_default() {
    assert_eq!(Desktop::Sway.default_session_type(), SessionType::Wayland);
    assert_eq!(Desktop::I3.default_session_type(), SessionType::X11);
    assert_eq!(Desktop::Kde.default_session_type(), SessionType::X11);

    let refusal = Login::new(Desktop::Sway, SessionType::X11).expect_err("Wayland only");
    assert!(refusal.contains("sway has no x11 session"), "{refusal}");
    assert!(refusal.contains("--session-type wayland"), "{refusal}");
    assert!(!refusal.contains("experimental"), "{refusal}");
    let refusal = Login::new(Desktop::I3, SessionType::Wayland).expect_err("X11 only");
    assert!(refusal.contains("--session-type x11"), "{refusal}");
    assert!(refusal.contains("--desktop sway"), "{refusal}");
}

#[test]
fn a_record_reads_back_as_the_login_it_was_written_from() {
    for login in accepted() {
        assert_eq!(
            Login::from_record(
                Some(login.desktop().flag()),
                Some(login.session_type().flag())
            ),
            Some(login)
        );
    }
    assert_eq!(
        Login::from_record(Some("gnome"), None),
        Login::new(Desktop::Gnome, SessionType::X11).ok(),
        "a record from before the field is an X11 one"
    );
    assert_eq!(Login::from_record(Some("xfce"), Some("wayland")), None);
    assert_eq!(Login::from_record(None, Some("wayland")), None);
    assert_eq!(Login::from_record(Some("kde"), Some("mir")), None);
}

/// The host names a session and the guest decides whether to accept it, and
/// nothing but this connects the two lists. A name added here and not there
/// is a boot that falls back to Plasma; a name removed there and not here is
/// the same thing with the blame in the other place. Both sides are read, so
/// neither list can grow past the other, and each name is checked against
/// the directory its session type belongs in, because sddm's autologin
/// finds a name in whichever directory has it.
#[test]
fn the_guest_accepts_exactly_the_sessions_the_host_can_ask_for() {
    let script = std::fs::read_to_string(
        crate::store::template_dir(crate::provider::target::Image::Linux)
            .join("scripts/desktop.sh"),
    )
    .expect("the Linux desktop script");
    let arm = |suffix: &str| -> Vec<&str> {
        script
            .lines()
            .find_map(|line| line.trim().strip_suffix(suffix))
            .unwrap_or_else(|| panic!("no case arm ends {suffix:?}"))
            .split('|')
            .collect()
    };

    let allowlist = arm(") session=\"${asked}\" ;;");
    let asked_for: Vec<&str> = accepted().into_iter().map(Login::session).collect();
    assert_eq!(allowlist, asked_for, "the two lists have drifted apart");

    let wayland = names_of(SessionType::Wayland);
    assert_eq!(
        arm(&format!(
            ") sessions_dir={} ;;",
            session_dir(SessionType::Wayland)
        )),
        wayland,
        "the selector looks a Wayland name up somewhere else"
    );
    assert!(
        script.contains(&format!(
            "*) sessions_dir={} ;;",
            session_dir(SessionType::X11)
        )),
        "the selector does not look the X11 names up in the X11 directory"
    );
    assert!(
        script.contains("[ ! -f \"${sessions_dir}/${session}.desktop\" ]"),
        "the selector does not check the session file exists"
    );

    // The build asserts every name is installed where its type belongs, and
    // that no Wayland name is also an X11 one.
    for session_type in SessionType::ALL {
        let names = names_of(session_type).join(" ");
        let dir = session_dir(session_type);
        assert!(
            script.contains(&format!("for session in {names}; do")),
            "the build does not check the {session_type} names {names}"
        );
        assert!(
            script.contains(&format!("test -f \"{dir}/${{session}}.desktop\"")),
            "the build does not look for the {session_type} sessions in {dir}"
        );
    }
    assert!(
        script.contains(&format!(
            "[ -e \"{}/${{session}}.desktop\" ]",
            session_dir(SessionType::X11)
        )),
        "the build does not refuse a Wayland name the X11 directory also has"
    );

    // The key the host writes is the path the guest reads.
    assert!(
        script.contains(&format!("qemu_fw_cfg/by_name/{FW_CFG_NAME}/raw")),
        "the selector reads a different fw_cfg entry than the host writes"
    );
}

#[test]
fn the_fw_cfg_entry_is_in_the_namespace_qemu_allows() {
    // Outside `opt/`, QEMU rejects the argument and the guest never starts.
    assert!(FW_CFG_NAME.starts_with("opt/"), "{FW_CFG_NAME}");
    let xfce = Login::new(Desktop::Xfce, SessionType::X11).unwrap();
    let args = fw_cfg_args(xfce);
    assert_eq!(args[0], "-fw_cfg");
    assert_eq!(args[1], "name=opt/sunlit/desktop,string=xfce");
    let plasma = Login::new(Desktop::Kde, SessionType::Wayland).unwrap();
    assert_eq!(
        fw_cfg_args(plasma)[1],
        "name=opt/sunlit/desktop,string=plasma"
    );
}

fn session_env(desktop: &str, session_type: &str) -> String {
    format!(
        "DISPLAY=:0\nXAUTHORITY=/run/user/1000/xauth\n\
         XDG_CURRENT_DESKTOP={desktop}\nXDG_SESSION_TYPE={session_type}\n\
         XDG_SESSION_DESKTOP={desktop}\n"
    )
}

#[test]
fn a_session_that_came_up_as_asked_passes_the_check() {
    let gnome = Login::new(Desktop::Gnome, SessionType::Wayland).unwrap();
    assert_eq!(
        gnome.check_session_env(&session_env("GNOME", "wayland")),
        Ok(())
    );
    let cinnamon = Login::new(Desktop::Cinnamon, SessionType::X11).unwrap();
    assert_eq!(
        cinnamon.check_session_env(&session_env("X-Cinnamon", "x11")),
        Ok(())
    );
    assert_eq!(
        gnome.check_session_env(&session_env("ubuntu:GNOME", "wayland")),
        Ok(()),
        "a distribution's own name in front of the desktop's"
    );
}

#[test]
fn a_session_that_fell_back_names_what_was_asked_for_and_what_came_up() {
    let plasma = Login::new(Desktop::Kde, SessionType::Wayland).unwrap();
    let refusal = plasma
        .check_session_env(&session_env("KDE", "x11"))
        .expect_err("an X11 session is not the Wayland one asked for");
    assert!(refusal.contains("KDE Plasma (Wayland)"), "{refusal}");
    assert!(refusal.contains("XDG_SESSION_TYPE \"x11\""), "{refusal}");

    let gnome = Login::new(Desktop::Gnome, SessionType::Wayland).unwrap();
    let refusal = gnome
        .check_session_env(&session_env("KDE", "wayland"))
        .expect_err("Plasma is not GNOME");
    assert!(refusal.contains("GNOME (Wayland)"), "{refusal}");
    assert!(refusal.contains("XDG_CURRENT_DESKTOP \"KDE\""), "{refusal}");

    let refusal = Login::IMAGE_DEFAULT
        .check_session_env("")
        .expect_err("an empty file describes no session");
    assert!(refusal.contains("nothing"), "{refusal}");
}

#[test]
fn the_check_reads_the_variable_it_names_and_not_one_that_starts_with_it() {
    let env = "XDG_SESSION_TYPE_OLD=wayland\nXDG_SESSION_TYPE=x11\nXDG_CURRENT_DESKTOP=KDE\n";
    assert_eq!(Login::IMAGE_DEFAULT.check_session_env(env), Ok(()));
}
