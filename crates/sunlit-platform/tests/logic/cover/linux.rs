use sunlit_platform::cover::linux::*;
use sunlit_platform::cover::{Cover, Coverage, Signal};

fn covered(application: &str) -> Coverage {
    Coverage::Covered(Cover {
        application: Some(application.to_owned()),
        pid: None,
        monitor: None,
        signal: Signal::FullScreenState,
    })
}

#[test]
fn an_x11_session_asks_x11_alone() {
    let facts = SessionFacts {
        x11: true,
        gnome_session: true,
        ..SessionFacts::default()
    };
    assert_eq!(routes(facts), [Route::X11]);
}

#[test]
fn sway_with_xwayland_asks_x11_and_wlr() {
    let facts = SessionFacts {
        x11: true,
        wayland: true,
        wlr: true,
        ..SessionFacts::default()
    };
    assert_eq!(routes(facts), [Route::X11, Route::Wlr]);
}

#[test]
fn plasma_wayland_asks_x11_and_kwin() {
    let facts = SessionFacts {
        x11: true,
        wayland: true,
        kwin: true,
        ..SessionFacts::default()
    };
    assert_eq!(routes(facts), [Route::X11, Route::KWin]);
}

#[test]
fn gnome_wayland_asks_x11_and_the_session_manager() {
    let facts = SessionFacts {
        x11: true,
        wayland: true,
        gnome_session: true,
        ..SessionFacts::default()
    };
    assert_eq!(routes(facts), [Route::X11, Route::SessionManager]);
}

#[test]
fn a_wayland_compositor_with_nothing_is_unknown_unless_covered() {
    let facts = SessionFacts {
        x11: true,
        wayland: true,
        ..SessionFacts::default()
    };
    assert_eq!(routes(facts), [Route::X11]);
    assert!(matches!(
        combine(vec![(Route::X11, Coverage::Clear)], facts),
        Coverage::Unknown(_)
    ));
    assert_eq!(
        combine(vec![(Route::X11, covered("wine"))], facts),
        covered("wine")
    );
    let bare = SessionFacts {
        wayland: true,
        ..SessionFacts::default()
    };
    assert_eq!(routes(bare), []);
    assert!(matches!(combine(Vec::new(), bare), Coverage::Unknown(_)));
}

#[test]
fn no_display_at_all_is_unknown() {
    assert!(matches!(
        combine(Vec::new(), SessionFacts::default()),
        Coverage::Unknown(_)
    ));
}

#[test]
fn covered_wins_over_unknown() {
    let facts = SessionFacts {
        x11: true,
        wayland: true,
        kwin: true,
        ..SessionFacts::default()
    };
    let answer = combine(
        vec![
            (Route::X11, Coverage::Unknown("timed out".to_owned())),
            (Route::KWin, covered("vlc")),
        ],
        facts,
    );
    assert_eq!(answer, covered("vlc"));
}

#[test]
fn clear_needs_every_route_clear() {
    let facts = SessionFacts {
        x11: true,
        wayland: true,
        wlr: true,
        ..SessionFacts::default()
    };
    assert_eq!(
        combine(
            vec![(Route::X11, Coverage::Clear), (Route::Wlr, Coverage::Clear)],
            facts
        ),
        Coverage::Clear
    );
    let Coverage::Unknown(reason) = combine(
        vec![
            (Route::X11, Coverage::Clear),
            (Route::Wlr, Coverage::Unknown("no answer".to_owned())),
        ],
        facts,
    ) else {
        panic!("one route unknown is unknown");
    };
    assert!(reason.contains("no answer"), "{reason}");
}
