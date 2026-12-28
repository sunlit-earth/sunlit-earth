use super::*;

#[test]
fn an_export_request_reads_a_path_with_spaces_and_an_optional_value() {
    use sunlit_core::config::ExportFormat;
    let request = ExportRequest::parse(r"C:\My Pictures\earth.png 640 360 png").unwrap();
    assert_eq!(request.path, r"C:\My Pictures\earth.png");
    assert_eq!((request.width, request.height), (640, 360));
    assert_eq!(request.format, ExportFormat::Png);

    let request = ExportRequest::parse("/tmp/a b/earth 1920 1080 jpeg 75").unwrap();
    assert_eq!(request.path, "/tmp/a b/earth");
    assert_eq!(request.format, ExportFormat::Jpeg);
    assert_eq!(request.value, 75);
}

#[test]
fn an_export_request_without_its_arguments_is_refused() {
    for arguments in [
        "",
        "/tmp/earth.png",
        "/tmp/earth.png 640 png",
        "640 360 png",
        "/tmp/e 640 360 gif",
        "/tmp/e 640 360 png x",
    ] {
        assert!(ExportRequest::parse(arguments).is_err(), "{arguments:?}");
    }
}

/// Two screens side by side, the second of them primary.
fn two_screens() -> Vec<sunlit_core::display::Monitor> {
    use sunlit_core::display::Monitor;
    vec![
        Monitor {
            id: "DP-1".to_owned(),
            label: "DP-1".to_owned(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            primary: false,
        },
        Monitor {
            id: "DP-2".to_owned(),
            label: "DP-2".to_owned(),
            x: 1920,
            y: 0,
            width: 2560,
            height: 1440,
            primary: true,
        },
    ]
}

#[test]
fn the_memory_counters_survive_the_line_they_are_written_on() {
    let counters = MemorySignal {
        rss_bytes: 123_456,
        peak_rss_bytes: 234_567,
        private_bytes: 345_678,
        decoded_frames: 2,
        decoded_bytes: 456_789,
        downloads: 1,
        download_bytes: 567_890,
    };
    let line = format!("SIGNAL:{}", counters.line());
    assert_eq!(MemorySignal::parse(&line), Some(counters));
}

/// A field whose name is the tail of another's must not be found by it.
///
/// The producer writes `rss_bytes` first, so a reader that searched the
/// line for a substring would still answer correctly on a real line, by
/// luck. This one puts `peak_rss_bytes` first, where that luck runs out:
/// the first `rss_bytes=` in it belongs to another field.
#[test]
fn peak_rss_is_not_read_as_rss() {
    let line = "SIGNAL:memory peak_rss_bytes=222 private_bytes=333 rss_bytes=111 \
                decoded_frames=0 decoded_bytes=0 download_bytes=0 downloads=0";
    assert_eq!(
        MemorySignal::parse(line),
        Some(MemorySignal {
            rss_bytes: 111,
            peak_rss_bytes: 222,
            private_bytes: 333,
            decoded_frames: 0,
            decoded_bytes: 0,
            downloads: 0,
            download_bytes: 0,
        })
    );
}

#[test]
fn a_line_without_the_fields_is_not_a_memory_signal() {
    assert_eq!(MemorySignal::parse("SIGNAL:memory_unavailable"), None);
}

/// A failed parse names the field, because the line alone is what a reader
/// in a guest has to count through by eye.
#[test]
fn a_failed_parse_names_the_field_that_failed() {
    assert_eq!(
        MemorySignal::missing_field("SIGNAL:memory rss_bytes=1 private_bytes=3"),
        Some("peak_rss_bytes")
    );
    assert_eq!(
        MemorySignal::missing_field(
            "SIGNAL:memory rss_bytes=1 peak_rss_bytes=2 private_bytes=3 decoded_frames=0"
        ),
        Some("decoded_bytes")
    );
    assert_eq!(
        MemorySignal::missing_field(
            "SIGNAL:memory rss_bytes=1 peak_rss_bytes=2 private_bytes=3 decoded_frames=0 \
             decoded_bytes=0 downloads=0"
        ),
        Some("download_bytes")
    );
    assert_eq!(
        MemorySignal::missing_field("SIGNAL:memory rss_bytes=1 peak_rss_bytes=x private_bytes=3"),
        Some("peak_rss_bytes"),
        "a field that is there but is not a number is the same answer"
    );
    assert_eq!(
        DisplaysSignal::missing_field("SIGNAL:displays monitors=1 mode=one-screen anchor=0"),
        Some("fell_back")
    );
}

/// The display plan survives the line it is written on, which is what ties
/// `displays::signal_line` to the only thing that reads it.
#[test]
fn the_display_plan_survives_the_line_it_is_written_on() {
    use sunlit_core::display::layout::DisplayMode;

    let monitors = two_screens();
    let line = format!(
        "SIGNAL:displays {}",
        crate::displays::signal_line(&monitors, DisplayMode::EveryScreen, Some("DP-1"))
    );
    let plan = DisplaysSignal::parse(&line).expect("the line the app just wrote");
    assert_eq!(plan.monitors, monitors.len());
    assert_eq!(plan.mode, DisplayMode::EveryScreen.name());
    assert_eq!(plan.anchor, 0, "the stored id names the first screen");
    assert!(!plan.fell_back);
    assert_eq!(plan.rects, vec!["0,0,1920,1080", "1920,0,2560,1440"]);
    assert_eq!(
        plan.images.len(),
        monitors.len(),
        "every-screen exports one image per screen: {plan:?}"
    );
}

/// An anchor this session does not have falls back, and says so.
#[test]
fn a_stored_screen_the_session_lost_is_reported_as_a_fallback() {
    use sunlit_core::display::layout::DisplayMode;

    let line = crate::displays::signal_line(
        &two_screens(),
        DisplayMode::OneScreen,
        Some("a-screen-that-is-not-here"),
    );
    let plan = DisplaysSignal::parse(&line).expect("the line the app just wrote");
    assert!(plan.fell_back);
    assert_eq!(plan.images.len(), 1, "one screen takes one image: {plan:?}");
}

/// A session with no screens has empty lists rather than lists holding one
/// empty entry, which is what a naive split would produce.
#[test]
fn a_session_with_no_screens_parses_to_empty_lists() {
    use sunlit_core::display::layout::DisplayMode;

    let line = crate::displays::signal_line(&[], DisplayMode::OneScreen, None);
    let plan = DisplaysSignal::parse(&line).expect("the line the app just wrote");
    assert_eq!(plan.monitors, 0);
    assert_eq!(plan.anchor, -1);
    assert_eq!(plan.rects, [] as [String; 0]);
    assert_eq!(plan.images, [] as [String; 0]);
}

#[test]
fn a_name_something_else_holds_is_an_error_rather_than_a_panic() {
    let name = format!("sunlit-earth-ipc-test-{}", std::process::id());
    let held = bind(&name).expect("the first listener takes the name");
    let second = bind(&name);
    drop(held);
    assert!(
        second.is_err(),
        "a name already taken has to be refused, not shared"
    );
}

#[test]
fn the_windowing_line_round_trips_for_every_answer() {
    for windowing in Windowing::ALL {
        let line = format!("SIGNAL:{}", windowing.line());
        assert_eq!(Windowing::parse(&line), Some(windowing), "{line}");
    }
    assert_eq!(Windowing::parse("SIGNAL:windowing mir"), None);
    assert_eq!(Windowing::parse("SIGNAL:window_shown"), None);
}

#[test]
fn the_handle_decides_the_answer() {
    use raw_window_handle::{
        RawWindowHandle, WaylandWindowHandle, Win32WindowHandle, XcbWindowHandle, XlibWindowHandle,
    };
    let surface = std::ptr::NonNull::<std::ffi::c_void>::dangling();
    assert_eq!(
        Windowing::of(RawWindowHandle::Wayland(WaylandWindowHandle::new(surface))),
        Windowing::Wayland
    );
    assert_eq!(
        Windowing::of(RawWindowHandle::Xlib(XlibWindowHandle::new(7))),
        Windowing::X11
    );
    let xcb = XcbWindowHandle::new(std::num::NonZeroU32::new(7).expect("nonzero"));
    assert_eq!(Windowing::of(RawWindowHandle::Xcb(xcb)), Windowing::X11);
    let hwnd = std::num::NonZeroIsize::new(7).expect("nonzero");
    assert_eq!(
        Windowing::of(RawWindowHandle::Win32(Win32WindowHandle::new(hwnd))),
        Windowing::Other
    );
}
