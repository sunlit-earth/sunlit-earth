use sunlit_earth::session_end::*;

#[test]
fn a_question_is_answered_without_acting_on_it() {
    // Vetoing is what puts an application on the shutdown screen, and a
    // proposed shutdown can still be cancelled by something else.
    assert_eq!(classify(WM_QUERYENDSESSION, true), Action::Permit);
    assert_eq!(classify(WM_QUERYENDSESSION, false), Action::Permit);
}

/// The Unix decision, which is one signal and not the others.
#[test]
#[cfg(unix)]
fn only_sigterm_means_the_session_is_ending() {
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM, SIGUSR1};
    assert_eq!(classify_signal(SIGTERM), Action::End);
    for other in [SIGHUP, SIGINT, SIGUSR1] {
        assert_eq!(classify_signal(other), Action::Ignore, "{other}");
    }
}

#[test]
fn only_a_session_that_is_really_ending_shuts_the_app_down() {
    assert_eq!(classify(WM_ENDSESSION, true), Action::End);
    assert_eq!(
        classify(WM_ENDSESSION, false),
        Action::Ignore,
        "a cancelled shutdown must not close the application"
    );
}

#[test]
fn everything_else_goes_to_the_default_handler() {
    for message in [0x0001, 0x0002, 0x0010, 0x0018, 0x0400] {
        assert_eq!(classify(message, true), Action::Ignore, "{message:#06x}");
    }
}
