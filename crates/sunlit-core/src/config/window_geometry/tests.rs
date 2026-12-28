use super::*;

fn rect(x: i32, y: i32, width: u32, height: u32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn whole(areas: &[Rect]) -> Vec<Screen> {
    areas.iter().copied().map(Screen::whole).collect()
}

/// A Windows frame at 100 %: resize borders and a caption and a menu bar.
const FRAME: Frame = Frame {
    left: 8,
    top: 51,
    right: 8,
    bottom: 8,
};

#[test]
fn validated_geometry_none_when_missing() {
    let config = AppConfig::default();
    assert!(validated_window_geometry(&config).is_none());
}

#[test]
fn validated_geometry_none_when_partial() {
    let config = AppConfig {
        window_x: Some(100),
        window_y: Some(200),
        // width and height still None
        ..AppConfig::default()
    };
    assert!(validated_window_geometry(&config).is_none());
}

#[test]
fn validated_geometry_none_when_zero_size() {
    let config = AppConfig {
        window_x: Some(100),
        window_y: Some(200),
        window_width: Some(0),
        window_height: Some(600),
        ..AppConfig::default()
    };
    assert!(validated_window_geometry(&config).is_none());
}

/// Windows answers this from the live desktop, so a session that enumerates
/// no monitor has nothing to fit into. Everywhere else the coarse fallback
/// answers whether or not a display server is reachable. The desk may be
/// small enough to move or shrink the window, but never to grow it.
#[test]
fn validated_geometry_accepts_on_screen() {
    if cfg!(windows) && sunlit_platform::display::monitors().is_none_or(|m| m.is_empty()) {
        println!("skipping: this session enumerates no monitor");
        return;
    }
    let config = AppConfig {
        window_x: Some(100),
        window_y: Some(100),
        window_width: Some(800),
        window_height: Some(600),
        ..AppConfig::default()
    };
    let (_, _, width, height) =
        validated_window_geometry(&config).expect("a window on the primary screen comes back");
    assert!(width <= 800 && height <= 600);
}

/// Both implementations must reject this: Windows because no monitor
/// holds the title bar, everywhere else because the coordinates are outside
/// the range a window position can take.
#[test]
fn validated_geometry_rejects_off_screen() {
    let config = AppConfig {
        window_x: Some(-50000),
        window_y: Some(-50000),
        window_width: Some(800),
        window_height: Some(600),
        ..AppConfig::default()
    };
    assert!(validated_window_geometry(&config).is_none());
}

/// The coarse half, which is what a run with no display to ask falls back
/// to, and which is still the only answer on a platform with no query.
#[test]
#[cfg(not(windows))]
fn the_coordinate_range_is_the_one_a_window_position_can_express() {
    assert!(plausible_coordinates(rect(0, 0, 800, 600)));
    assert!(plausible_coordinates(rect(-1000, -1000, 800, 600)));
    // X11 carries these as INT16, so a coordinate outside that is not a desk
    // anybody has: it is a config that came from somewhere else.
    assert!(!plausible_coordinates(rect(-50_000, 0, 800, 600)));
    assert!(!plausible_coordinates(rect(0, 40_000, 800, 600)));
    // And a window whose far edge leaves the range goes with it.
    assert!(!plausible_coordinates(rect(32_000, 0, 800, 600)));
}

/// The test window's geometry, which a test once saved into a real config:
/// at the origin and taller than any screen.
#[test]
fn a_window_taller_than_the_screen_comes_back_as_tall_as_it() {
    let area = rect(0, 0, 3440, 1400);
    let fitted = fit(rect(0, 0, 1200, 5000), FRAME, &whole(&[area])).unwrap();
    assert_eq!(fitted, rect(0, 0, 1200, 1400 - 51 - 8));
}

#[test]
fn a_window_larger_than_the_screen_both_ways_fills_it() {
    let area = rect(0, 0, 1920, 1040);
    let fitted = fit(rect(200, 100, 4000, 3000), FRAME, &whole(&[area])).unwrap();
    assert_eq!(fitted, rect(0, 0, 1920 - 16, 1040 - 59));
}

#[test]
fn a_window_hanging_off_the_right_edge_moves_left() {
    let area = rect(0, 0, 1920, 1040);
    let fitted = fit(rect(1500, 100, 800, 600), FRAME, &whole(&[area])).unwrap();
    assert_eq!(fitted, rect(1920 - 816, 100, 800, 600));
}

#[test]
fn a_window_below_the_bottom_edge_moves_up() {
    let area = rect(0, 0, 1920, 1040);
    let fitted = fit(rect(100, 900, 800, 600), FRAME, &whole(&[area])).unwrap();
    assert_eq!(fitted, rect(100, 1040 - 659, 800, 600));
}

#[test]
fn a_title_bar_on_no_screen_is_left_to_the_system() {
    let area = rect(0, 0, 1920, 1040);
    assert_eq!(fit(rect(2500, 100, 800, 600), FRAME, &whole(&[area])), None);
    assert_eq!(fit(rect(100, -500, 800, 400), FRAME, &whole(&[area])), None);
    assert_eq!(fit(rect(100, 100, 800, 600), FRAME, &whole(&[])), None);
}

/// The body may hang off a screen; only the title bar decides which one the
/// window is on.
#[test]
fn a_window_whose_title_bar_is_on_screen_but_body_is_not_moves_onto_it() {
    let area = rect(0, 0, 1920, 1040);
    let fitted = fit(rect(100, 1020, 800, 600), FRAME, &whole(&[area])).unwrap();
    assert_eq!(fitted, rect(100, 1040 - 659, 800, 600));
}

/// A monitor left of the primary has negative coordinates, and a window
/// whose title bar is mostly on it belongs to it.
#[test]
fn with_two_screens_the_one_the_title_bar_is_on_wins() {
    let left = rect(-2560, 0, 2560, 1400);
    let primary = rect(0, 0, 1920, 1040);
    let areas = [primary, left];

    let mostly_left = fit(rect(-700, 100, 800, 2000), FRAME, &whole(&areas)).unwrap();
    assert_eq!(mostly_left, rect(-816, 0, 800, 1400 - 59));

    let mostly_right = fit(rect(-100, 100, 800, 2000), FRAME, &whole(&areas)).unwrap();
    assert_eq!(mostly_right, rect(0, 0, 800, 1040 - 59));
}

/// A taskbar docked at the top: a title bar saved above the work area is
/// still on the monitor, and comes back below the taskbar.
#[test]
fn a_title_bar_in_the_taskbar_band_moves_into_the_work_area() {
    let screen = Screen {
        monitor: rect(0, 0, 1920, 1080),
        work: rect(0, 48, 1920, 1032),
    };
    for y in [0, 17] {
        let fitted = fit(rect(100, y, 800, 600), FRAME, &[screen]).unwrap();
        assert_eq!(fitted, rect(100, 48, 800, 600));
    }
}

/// The monitor holding most of the title bar wins even where its share is
/// all taskbar and the neighbor's share is work area.
#[test]
fn the_monitor_counts_its_taskbar_when_choosing() {
    let primary = Screen {
        monitor: rect(0, 0, 1920, 1080),
        work: rect(0, 48, 1920, 1032),
    };
    let right = Screen::whole(rect(1920, 0, 1920, 1080));
    let fitted = fit(rect(1200, 0, 800, 600), FRAME, &[primary, right]).unwrap();
    assert_eq!(fitted, rect(1920 - 816, 48, 800, 600));
}

#[test]
fn a_window_that_fits_comes_back_unchanged() {
    let left = rect(-2560, 0, 2560, 1400);
    let primary = rect(0, 0, 1920, 1040);
    for saved in [rect(100, 100, 800, 600), rect(-2000, 200, 1200, 900)] {
        assert_eq!(fit(saved, FRAME, &whole(&[primary, left])), Some(saved));
    }
    assert_eq!(
        fit(rect(0, 0, 1920 - 16, 1040 - 59), FRAME, &whole(&[primary])),
        Some(rect(0, 0, 1920 - 16, 1040 - 59))
    );
}

/// Asked of the live system, which answers at the nearest monitor's DPI
/// whether or not the session has one.
#[test]
#[cfg(windows)]
fn the_windows_frame_has_borders_and_a_caption_with_a_menu() {
    sunlit_platform::display::ensure_dpi_awareness();
    let frame = frame_at(rect(100, 100, 800, 600));
    println!("frame: {frame:?}");
    assert!(frame.left > 0 && frame.left == frame.right, "{frame:?}");
    assert!(frame.top > frame.bottom, "{frame:?}");
}

#[test]
fn the_content_never_shrinks_below_a_pixel() {
    let tiny = rect(0, 0, 10, 10);
    let fitted = fit(rect(0, 0, 800, 600), FRAME, &whole(&[tiny])).unwrap();
    assert_eq!((fitted.width, fitted.height), (1, 1));
}
