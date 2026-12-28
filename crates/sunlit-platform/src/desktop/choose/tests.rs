use super::fake::FakeSession;
use super::*;

fn chosen(session: &FakeSession) -> Option<&'static str> {
    choose(session).ok().map(|choice| choice.backend.desktop)
}

#[test]
fn a_named_desktop_with_its_setter_is_chosen_with_the_evidence() {
    let session = FakeSession::named("ubuntu:GNOME")
        .program("gsettings")
        .process("gnome-shell");
    let choice = choose(&session).expect("GNOME with gsettings");
    assert_eq!(choice.backend.desktop, "GNOME");
    let explanation = choice.explanation();
    assert!(explanation.contains("ubuntu:GNOME"), "{explanation}");
    assert!(explanation.contains("gnome-shell running"), "{explanation}");
    assert!(explanation.contains("gsettings on PATH"), "{explanation}");
}

#[test]
fn a_missing_setter_moves_on_to_the_next_token_and_is_listed_if_nothing_else_works() {
    let session = FakeSession::named("KDE:XFCE").program("xfconf-query");
    assert_eq!(chosen(&session), Some("XFCE"));

    let refusal = choose(&FakeSession::named("MATE")).expect_err("no gsettings");
    let text = refusal.to_string();
    assert!(text.contains("`gsettings`"), "{text}");
    assert!(text.contains("not on PATH"), "{text}");
}

#[test]
fn the_secondary_variables_are_read_only_when_the_first_is_empty() {
    let session = FakeSession::default()
        .var("XDG_SESSION_DESKTOP", "xfce")
        .program("xfconf-query");
    assert_eq!(chosen(&session), Some("XFCE"));

    let path = FakeSession::default()
        .var("DESKTOP_SESSION", "/usr/share/xsessions/plasma")
        .program("dbus-send");
    assert_eq!(chosen(&path), Some("KDE Plasma"));

    let named = FakeSession::named("Enlightenment")
        .var("XDG_SESSION_DESKTOP", "xfce")
        .program("xfconf-query");
    assert_eq!(chosen(&named), None);
}

#[test]
fn a_session_that_names_nothing_known_says_what_it_did_name() {
    let refusal = choose(&FakeSession::named("Enlightenment")).expect_err("no row");
    let text = refusal.to_string();
    assert!(text.contains("XDG_CURRENT_DESKTOP=Enlightenment"), "{text}");

    let unset = choose(&FakeSession::default())
        .expect_err("no name")
        .to_string();
    for name in NAME_SOURCES {
        assert!(unset.contains(name), "{unset}");
    }
}

#[test]
fn trinity_calling_itself_kde_too_is_trinity() {
    assert_eq!(
        chosen(&FakeSession::complete("TDE:KDE")),
        Some("Trinity"),
        "the session names Trinity first"
    );
}

#[test]
fn regolith_on_wayland_with_no_gnome_shell_is_sway() {
    let session = FakeSession::named("Regolith-Wayland:GNOME:sway")
        .program("gsettings")
        .program("swaymsg");
    assert_eq!(chosen(&session), Some("sway"));
}

#[test]
fn gnome_with_nothing_drawing_its_key_is_not_gnome() {
    let session = FakeSession::named("GNOME").program("gsettings");
    let refusal = choose(&session).expect_err("nothing draws the key");
    let text = refusal.to_string();
    assert!(text.contains("gnome-shell"), "{text}");

    let flashback = FakeSession::named("GNOME-Flashback:GNOME")
        .program("gsettings")
        .process("gnome-flashback");
    assert_eq!(chosen(&flashback), Some("GNOME"));

    let cinnamon = FakeSession::named("X-Cinnamon").program("gsettings");
    assert_eq!(chosen(&cinnamon), None);
    assert_eq!(chosen(&cinnamon.process("cinnamon")), Some("Cinnamon"));
}

#[test]
fn sway_is_found_by_its_socket_when_the_session_does_not_name_it() {
    let session = FakeSession::default()
        .var("SWAYSOCK", "/run/user/1000/sway-ipc.sock")
        .program("swaymsg");
    let choice = choose(&session).expect("sway by its socket");
    assert_eq!(choice.backend.desktop, "sway");
    assert!(choice.explanation().contains("SWAYSOCK"), "{choice:?}");
}

#[test]
fn hyprland_takes_hyprpaper_only_where_hyprpaper_listens() {
    let with = FakeSession::complete("Hyprland");
    assert_eq!(chosen(&with), Some("Hyprland"));

    let without = FakeSession::named("Hyprland")
        .program("hyprctl")
        .var("XDG_RUNTIME_DIR", "/run/user/1000")
        .var("HYPRLAND_INSTANCE_SIGNATURE", "abc");
    let text = choose(&without).expect_err("no hyprpaper").to_string();
    assert!(text.contains(".hyprpaper.sock"), "{text}");
}

#[test]
fn deepin_uses_the_older_name_only_where_it_is_the_only_one() {
    let current = FakeSession::complete("Deepin");
    assert_eq!(
        choose(&current).expect("Deepin").backend.kind,
        Kind::Deepin { legacy: false }
    );
    let legacy = FakeSession::complete("Deepin").bus_name("com.deepin.daemon.Appearance");
    assert_eq!(
        choose(&legacy).expect("Deepin").backend.kind,
        Kind::Deepin { legacy: true }
    );
    let both = legacy.bus_name("org.deepin.dde.Appearance1");
    assert_eq!(
        choose(&both).expect("Deepin").backend.kind,
        Kind::Deepin { legacy: false }
    );
}

#[test]
fn the_forcing_variable_skips_detection_and_keeps_the_presence_check() {
    let session = FakeSession::named("KDE")
        .program("dbus-send")
        .program("swaymsg")
        .var(FORCE_ENV, "sway");
    let choice = choose(&session).expect("sway forced");
    assert_eq!(choice.backend.desktop, "sway");
    assert!(choice.explanation().contains(FORCE_ENV), "{choice:?}");

    // Forcing GNOME skips its gate: nothing here runs gnome-shell.
    let gnome = FakeSession::default()
        .program("gsettings")
        .var(FORCE_ENV, "GNOME");
    assert_eq!(chosen(&gnome), Some("GNOME"));

    let missing = FakeSession::named("KDE")
        .program("dbus-send")
        .var(FORCE_ENV, "sway");
    let text = choose(&missing).expect_err("no swaymsg").to_string();
    assert!(text.contains(FORCE_ENV), "{text}");
    assert!(text.contains("`swaymsg`"), "{text}");
}

#[test]
fn an_unknown_forced_name_is_refused_with_the_names_there_are() {
    let session = FakeSession::complete("KDE").var(FORCE_ENV, "feh");
    let text = choose(&session).expect_err("no such setter").to_string();
    assert!(text.contains("feh"), "{text}");
    for name in setter_names() {
        assert!(text.contains(name), "{text}");
    }
}

fn window_manager(name: Option<&str>) -> X11Facts {
    X11Facts {
        desktop_windows: Vec::new(),
        wm_name: name.map(str::to_owned),
    }
}

#[test]
fn a_plain_window_manager_on_x11_gets_the_root_pixmap() {
    for wm in [Some("i3"), Some("Openbox"), None] {
        let session = FakeSession::named("i3").x11(window_manager(wm));
        let choice = choose(&session).unwrap_or_else(|r| panic!("{wm:?}: {r}"));
        assert_eq!(choice.backend.setter, "root-pixmap", "{wm:?}");
        let explanation = choice.explanation();
        assert!(explanation.contains("no desktop window"), "{explanation}");
    }
    // An empty XDG_CURRENT_DESKTOP, as sddm leaves it for i3.
    let unnamed = FakeSession::default()
        .var("XDG_SESSION_DESKTOP", "i3")
        .x11(window_manager(Some("i3")));
    assert_eq!(
        choose(&unnamed).map(|c| c.backend.setter),
        Ok("root-pixmap")
    );
}

#[test]
fn a_shell_that_draws_its_own_background_gets_no_root_pixmap() {
    for wm in ["GNOME Shell", "Mutter (Muffin)", "KWin"] {
        let session = FakeSession::named("i3").x11(window_manager(Some(wm)));
        let text = choose(&session).expect_err(wm).to_string();
        assert!(text.contains("root pixmap"), "{text}");
        assert!(text.contains(wm), "{text}");
    }
}

#[test]
fn a_desktop_window_picks_its_owners_row_and_keeps_the_root_alone() {
    let xfdesktop = X11Facts {
        desktop_windows: vec![vec!["xfdesktop".to_owned(), "Xfdesktop".to_owned()]],
        wm_name: Some("Openbox".to_owned()),
    };
    let session = FakeSession::named("openbox")
        .x11(xfdesktop.clone())
        .program("xfconf-query");
    let choice = choose(&session).expect("xfdesktop owns the desktop");
    assert_eq!(choice.backend.setter, "xfce");
    assert!(choice.explanation().contains("xfdesktop"), "{choice:?}");

    let without = FakeSession::named("openbox").x11(xfdesktop);
    let text = choose(&without).expect_err("no xfconf-query").to_string();
    assert!(text.contains("covers the root"), "{text}");

    let unknown = FakeSession::named("openbox").x11(X11Facts {
        desktop_windows: vec![vec!["spacefm".to_owned(), "Spacefm".to_owned()]],
        wm_name: None,
    });
    let text = choose(&unknown)
        .expect_err("no row for spacefm")
        .to_string();
    assert!(text.contains("spacefm"), "{text}");
    assert!(text.contains("covers the root"), "{text}");
}

#[test]
fn cinnamon_without_its_shell_is_found_by_nemos_desktop_window() {
    let facts = X11Facts {
        desktop_windows: vec![vec!["nemo-desktop".to_owned(), "Nemo-desktop".to_owned()]],
        wm_name: None,
    };
    let session = FakeSession::named("X-Cinnamon")
        .program("gsettings")
        .x11(facts);
    let choice = choose(&session).expect("nemo-desktop owns the desktop");
    assert_eq!(choice.backend.setter, "cinnamon");
    assert!(choice.explanation().contains("nemo-desktop"), "{choice:?}");
}

#[test]
fn the_client_list_is_read_where_there_is_one_and_the_tree_where_there_is_not() {
    let desktops = [3, 21];
    let is_desktop = |w: u32| desktops.contains(&w);
    let frames = |w: u32| if w == 2 { vec![21] } else { Vec::new() };

    let listed = desktop_windows(Some(vec![1, 3]), || panic!("unused"), frames, is_desktop);
    assert_eq!(listed, vec![3]);

    let tree = || vec![1, 2, 3];
    assert_eq!(desktop_windows(None, tree, frames, is_desktop), vec![21, 3]);
    assert_eq!(
        desktop_windows(Some(Vec::new()), tree, frames, is_desktop),
        vec![21, 3]
    );
    assert_eq!(
        desktop_windows(Some(vec![1, 2]), tree, frames, is_desktop),
        vec![21, 3]
    );
    assert_eq!(
        desktop_windows(None, Vec::new, frames, is_desktop),
        [] as [u32; 0]
    );
}

#[test]
fn a_wayland_session_is_not_offered_the_root() {
    let session = FakeSession::named("niri")
        .var("WAYLAND_DISPLAY", "wayland-1")
        .x11(window_manager(None));
    let text = choose(&session).expect_err("no rung yet").to_string();
    assert!(text.contains("root pixmap: WAYLAND_DISPLAY"), "{text}");
}

#[test]
fn the_root_pixmap_can_be_forced_only_where_there_is_an_x_display() {
    let session = FakeSession::named("KDE")
        .program("dbus-send")
        .var(FORCE_ENV, "root-pixmap")
        .x11(window_manager(Some("KWin")));
    assert_eq!(chosen(&session), Some(ROOT_PIXMAP.desktop));
    let no_display = FakeSession::named("KDE").var(FORCE_ENV, "root-pixmap");
    assert!(choose(&no_display).is_err());
}

#[test]
fn a_running_daemon_comes_before_a_swaybg_of_our_own() {
    let everything = FakeSession::named("niri")
        .wayland(&[LAYER_SHELL])
        .program("awww")
        .program("wpaperctl")
        .program("swaybg")
        .path("/run/user/1000/wayland-1-awww-daemon.sock")
        .path("/run/user/1000/wpaperd.sock");
    assert_eq!(chosen(&everything), Some("awww"));

    let wpaperd = FakeSession::named("niri")
        .wayland(&[LAYER_SHELL])
        .program("awww")
        .program("wpaperctl")
        .program("swaybg")
        .path("/run/user/1000/wpaperd.sock");
    assert_eq!(chosen(&wpaperd), Some("wpaperd"));

    let bare = FakeSession::named("niri")
        .wayland(&[LAYER_SHELL])
        .program("awww")
        .program("wpaperctl")
        .program("swaybg");
    let choice = choose(&bare).expect("swaybg");
    assert_eq!(choice.backend.desktop, "swaybg");
    assert!(choice.explanation().contains(LAYER_SHELL), "{choice:?}");
}

#[test]
fn an_older_swww_is_used_under_its_own_socket_name() {
    let session = FakeSession::named("river")
        .wayland(&[])
        .program("swww")
        .path("/run/user/1000/wayland-1-swww-daemon.sock");
    let choice = choose(&session).expect("swww");
    assert_eq!(choice.backend.desktop, "swww");
    assert_eq!(
        choice
            .backend
            .commands(&crate::desktop::Placement::single("/w.png".into()), "")[0]
            .program,
        "swww"
    );
}

#[test]
fn swaybg_needs_layer_shell_and_says_so() {
    let session = FakeSession::named("GNOME")
        .wayland(&["wl_compositor", "xdg_wm_base"])
        .program("swaybg")
        .program("gsettings");
    let text = choose(&session)
        .expect_err("mutter has no layer shell")
        .to_string();
    assert!(
        text.contains(&format!("does not offer {LAYER_SHELL}")),
        "{text}"
    );
}

#[test]
fn a_swaybg_that_is_not_ours_is_mentioned_and_left_alone() {
    let ours = format!("{}/gen-1/0.png", fake::WALLPAPER_DIR);
    let session = FakeSession::named("labwc:wlroots")
        .wayland(&[LAYER_SHELL])
        .program("swaybg")
        .running(&["swaybg", "-o", "*", "-i", &ours, "-m", "fill"])
        .running(&["/usr/bin/swaybg", "-i", "/home/t/Pictures/beach.png"]);
    let choice = choose(&session).expect("swaybg");
    let explanation = choice.explanation();
    assert!(
        explanation.contains("1 swaybg not started by this app"),
        "{explanation}"
    );
}

#[test]
fn our_swaybg_is_told_by_the_file_it_was_given() {
    let dir = Path::new(fake::WALLPAPER_DIR);
    let words = |line: &[&str]| line.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
    let ours = format!("{}/gen-7/0.png", fake::WALLPAPER_DIR);
    assert!(names_a_file_under(&words(&["swaybg", "-i", &ours]), dir));
    assert!(!names_a_file_under(
        &words(&["swaybg", "-i", "/home/t/Pictures/beach.png"]),
        dir
    ));
    // A sibling directory whose name merely starts the same is not ours.
    assert!(!names_a_file_under(
        &words(&[
            "swaybg",
            "-i",
            "/home/t/.local/share/SunlitEarth/wallpaper-old/0.png"
        ]),
        dir
    ));
    assert!(!names_a_file_under(&words(&[&ours]), dir), "the name alone");
}

#[test]
fn the_portal_is_the_last_rung() {
    let session = FakeSession::named("COSMIC")
        .wayland(&["wl_compositor"])
        .portal(&["cosmic", "gtk"], true);
    let choice = choose(&session).expect("the portal");
    assert_eq!(choice.backend.setter, "portal");
    assert!(choice.explanation().contains(APP_ID), "{choice:?}");

    let unregistered = FakeSession::named("COSMIC")
        .wayland(&["wl_compositor"])
        .portal(&["kde"], false);
    let explanation = choose(&unregistered).expect("the portal").explanation();
    assert!(
        explanation.contains("shared with every other"),
        "{explanation}"
    );

    // Anything earlier wins: layer shell and swaybg come first.
    let swaybg = FakeSession::named("COSMIC")
        .wayland(&[LAYER_SHELL])
        .program("swaybg")
        .portal(&["kde"], true);
    assert_eq!(chosen(&swaybg), Some("swaybg"));
}

#[test]
fn the_gtk_backend_alone_is_trusted_only_with_a_gnome_shell() {
    let bare = FakeSession::named("")
        .var("DISPLAY", ":0")
        .portal(&[GTK_PORTAL_BACKEND], true);
    let text = choose(&bare)
        .expect_err("gtk writes a key nobody draws")
        .to_string();
    assert!(text.contains("portal: the only portal backend"), "{text}");

    let with_shell = FakeSession::named("")
        .var("DISPLAY", ":0")
        .process("gnome-shell")
        .portal(&[GTK_PORTAL_BACKEND], true);
    assert_eq!(choose(&with_shell).map(|c| c.backend.setter), Ok("portal"));

    let beside_another = FakeSession::named("")
        .var("DISPLAY", ":0")
        .portal(&[GTK_PORTAL_BACKEND, "xapp"], true);
    assert_eq!(
        choose(&beside_another).map(|c| c.backend.setter),
        Ok("portal")
    );
}

#[test]
fn a_session_nothing_accepts_is_refused_with_every_rung_and_its_reason() {
    let refusal = choose(&FakeSession::default()).expect_err("nothing here");
    let rungs: Vec<&str> = refusal.declined.iter().map(|d| d.rung.as_str()).collect();
    assert_eq!(
        rungs,
        [
            "desktop table",
            "awww",
            "wpaperd",
            "swaybg",
            "desktop window owner",
            "root pixmap",
            "portal"
        ]
    );
    for declined in &refusal.declined {
        assert!(!declined.reason.is_empty(), "{declined:?}");
    }
    let text = refusal.to_string();
    for declined in &refusal.declined {
        assert!(
            text.contains(&format!("{}: {}", declined.rung, declined.reason)),
            "{text}"
        );
    }
    assert!(text.contains(FORCE_ENV), "{text}");
}

#[test]
fn every_setter_can_be_forced_by_its_name() {
    for name in setter_names() {
        let session = FakeSession::complete("")
            .portal(&["gnome"], true)
            .var(FORCE_ENV, name);
        let choice = choose(&session).unwrap_or_else(|r| panic!("{name}: {r}"));
        assert_eq!(choice.backend.setter, name);
    }
}
