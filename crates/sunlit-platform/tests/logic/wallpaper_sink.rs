use std::sync::Arc;

use sunlit_platform::display::Monitor;
use sunlit_platform::display::layout::{DisplayMode, Rect};
use sunlit_platform::wallpaper::sink::*;

fn monitor(id: &str, x: i32, width: u32, height: u32) -> Monitor {
    Monitor {
        id: id.to_owned(),
        label: id.to_owned(),
        x,
        y: 0,
        width,
        height,
        primary: x == 0,
    }
}

/// A canvas whose pixels encode their own column, so a crop taken from the
/// wrong place is not a plausible image.
fn canvas_job(mode: DisplayMode) -> WallpaperJob {
    let monitors = vec![monitor("A", 0, 4, 2), monitor("B", 4, 4, 2)];
    let pixels: Vec<u8> = (0..2u32)
        .flat_map(|_| (0..8u32).flat_map(|x| [u8::try_from(x).unwrap(), 0, 0, 255]))
        .collect();
    WallpaperJob {
        mode,
        monitors,
        anchor: 0,
        images: JobImages::Spanned {
            canvas: Arc::new(Frame::new(pixels, 8, 2)),
            bounds: Rect {
                x: 0,
                y: 0,
                width: 8,
                height: 2,
            },
        },
    }
}

#[test]
fn a_spanned_job_cuts_each_monitors_own_piece_out_of_the_canvas() {
    let job = canvas_job(DisplayMode::AcrossScreens);
    let left = job.image_for(0).unwrap().expect("the anchor's own piece");
    let right = job
        .image_for(1)
        .unwrap()
        .expect("the second screen's piece");
    assert_eq!((left.width, left.height), (4, 2));
    assert!(left.is_well_formed() && right.is_well_formed());
    assert_eq!(left.pixels[0], 0, "the canvas's first column");
    assert_eq!(right.pixels[0], 4, "the column the second screen starts at");
    assert_eq!(job.anchor_image().unwrap(), left);
    assert!(job.canvas().is_some());
    assert_eq!(job.anchor_monitor().map(|m| m.id.as_str()), Some("A"));
}

#[test]
fn a_per_monitor_job_hands_out_the_images_it_was_built_with() {
    let shared = Arc::new(Frame::new(vec![0u8; 4 * 2 * 4], 4, 2));
    let job = WallpaperJob {
        mode: DisplayMode::EveryScreen,
        monitors: vec![monitor("A", 0, 4, 2), monitor("B", 4, 4, 2)],
        anchor: 0,
        images: JobImages::PerMonitor(vec![Some(Arc::clone(&shared)), Some(Arc::clone(&shared))]),
    };
    assert!(job.canvas().is_none());
    // Two screens of one size share the picture rather than copying it,
    // which is what makes the render grouping worth doing.
    assert!(Arc::ptr_eq(&job.image_for(0).unwrap().unwrap(), &shared));
    assert!(Arc::ptr_eq(&job.image_for(1).unwrap().unwrap(), &shared));
    assert!(job.image_for(2).is_err(), "there is no third screen");
}

/// One screen's mode paints one screen: the rest carry no picture at all,
/// which is what lets a desktop that addresses them leave them as they are.
#[test]
fn a_one_screen_job_leaves_the_other_screens_without_a_picture() {
    let job = WallpaperJob {
        mode: DisplayMode::OneScreen,
        monitors: vec![monitor("A", 0, 4, 2), monitor("B", 4, 4, 2)],
        anchor: 0,
        images: JobImages::PerMonitor(vec![
            Some(Arc::new(Frame::new(vec![0u8; 4 * 2 * 4], 4, 2))),
            None,
        ]),
    };
    assert!(job.image_for(0).unwrap().is_some());
    assert!(job.image_for(1).unwrap().is_none());
    assert!(job.anchor_image().is_ok());
}

#[test]
fn a_monitor_outside_the_canvas_is_refused_rather_than_cropped_to_black() {
    let mut job = canvas_job(DisplayMode::AcrossScreens);
    job.monitors[1] = monitor("B", 6, 4, 2);
    let refusal = job.image_for(1).expect_err("that screen leaves the canvas");
    assert!(refusal.contains('B'), "{refusal}");
}

/// A monitor with a zero dimension is skipped everywhere else a layout is
/// walked, so it is skipped here too.
#[test]
fn a_screen_with_no_pixels_is_passed_over_rather_than_refused() {
    let mut job = canvas_job(DisplayMode::AcrossScreens);
    job.monitors[1] = monitor("B", 4, 0, 2);
    assert!(job.image_for(1).expect("not a failure").is_none());
    // The screen that does have pixels is still cut as it was.
    assert!(job.image_for(0).unwrap().is_some());
}

#[test]
fn counting_sink_starts_empty_and_counts_publishes() {
    let sink = CountingSink::new(4, 2);
    assert!(sink.check_supported().is_ok());
    let monitors = sink.monitors().unwrap();
    assert_eq!((monitors[0].width, monitors[0].height), (4, 2));
    assert_eq!(sink.count(), 0);
    let job = || WallpaperJob {
        mode: DisplayMode::EveryScreen,
        monitors: monitors.clone(),
        anchor: 0,
        images: JobImages::PerMonitor(vec![Some(Arc::new(Frame::new(vec![0u8; 4 * 2 * 4], 4, 2)))]),
    };
    sink.publish(&job()).unwrap();
    sink.publish(&job()).unwrap();
    assert_eq!(sink.count(), 2);
}
