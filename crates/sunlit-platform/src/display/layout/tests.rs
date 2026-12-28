use super::*;

fn monitor(id: &str, x: i32, y: i32, width: u32, height: u32, primary: bool) -> Monitor {
    Monitor {
        id: id.to_owned(),
        label: id.to_owned(),
        x,
        y,
        width,
        height,
        primary,
    }
}

/// Two 1920x1080 monitors side by side, the left one primary.
fn side_by_side() -> Vec<Monitor> {
    vec![
        monitor("DP-1", 0, 0, 1920, 1080, true),
        monitor("DP-2", 1920, 0, 1920, 1080, false),
    ]
}

/// The canvas is the bounding box of the monitors, wherever a desk puts
/// them. Windows gives negative coordinates freely, since the primary is
/// the origin and everything left of or above it is negative.
#[test]
fn the_canvas_is_the_bounding_box_of_the_monitors() {
    for (layout, monitors, expected) in [
        (
            "side by side",
            side_by_side(),
            Rect {
                x: 0,
                y: 0,
                width: 3840,
                height: 1080,
            },
        ),
        (
            "a taller second monitor",
            vec![
                monitor("DP-1", 0, 0, 1920, 1080, true),
                monitor("DP-2", 1920, 0, 2560, 1440, false),
            ],
            Rect {
                x: 0,
                y: 0,
                width: 4480,
                height: 1440,
            },
        ),
        (
            "a stack",
            vec![
                monitor("DP-1", 0, 0, 1920, 1080, true),
                monitor("DP-2", 0, 1080, 1920, 1080, false),
            ],
            Rect {
                x: 0,
                y: 0,
                width: 1920,
                height: 2160,
            },
        ),
        (
            "left of and above the primary",
            vec![
                monitor("DISPLAY1", 0, 0, 1920, 1080, true),
                monitor("DISPLAY2", -2560, -200, 2560, 1440, false),
            ],
            Rect {
                x: -2560,
                y: -200,
                width: 4480,
                height: 1440,
            },
        ),
        (
            "one monitor, which bounds exactly itself",
            vec![monitor("DP-1", 0, 0, 2560, 1440, true)],
            Rect {
                x: 0,
                y: 0,
                width: 2560,
                height: 1440,
            },
        ),
        (
            "two mirrored monitors, which are one screen's worth of canvas",
            vec![
                monitor("DP-1", 0, 0, 1920, 1080, true),
                monitor("HDMI-1", 0, 0, 1920, 1080, false),
            ],
            Rect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            },
        ),
    ] {
        assert_eq!(bounds_of(&monitors), Some(expected), "{layout}");
    }
}

#[test]
fn a_gap_between_two_monitors_is_inside_the_canvas() {
    // Pixels no monitor covers are rendered and discarded, which is what
    // makes the bounding box the canvas rather than the union.
    let monitors = vec![
        monitor("DP-1", 0, 0, 1920, 1080, true),
        monitor("DP-2", 3000, 0, 1920, 1080, false),
    ];
    let canvas = bounds_of(&monitors).expect("two monitors bound something");
    assert_eq!(canvas.width, 4920);
    let covered: u32 = monitors.iter().map(|m| m.width * m.height).sum();
    assert!(
        canvas.width * canvas.height > covered,
        "the gap is canvas nobody sees"
    );
}

#[test]
fn a_monitor_with_no_pixels_does_not_pull_the_canvas_to_its_origin() {
    let monitors = vec![
        monitor("DP-1", 1000, 1000, 1920, 1080, true),
        monitor("DP-2", 0, 0, 0, 0, false),
    ];
    assert_eq!(
        bounds_of(&monitors),
        Some(Rect {
            x: 1000,
            y: 1000,
            width: 1920,
            height: 1080
        })
    );
    assert_eq!(bounds_of(&[]), None);
    assert_eq!(bounds_of(&monitors[1..]), None);
}

#[test]
fn the_anchor_is_the_stored_monitor_when_the_session_still_has_it() {
    let monitors = side_by_side();
    assert_eq!(
        resolve_anchor(&monitors, Some("DP-2")),
        Some(Anchor {
            index: 1,
            fell_back: false
        })
    );
}

#[test]
fn a_stored_anchor_that_is_gone_falls_back_to_the_primary_and_says_so() {
    let monitors = side_by_side();
    assert_eq!(
        resolve_anchor(&monitors, Some("HDMI-9")),
        Some(Anchor {
            index: 0,
            fell_back: true
        })
    );
    // Nothing stored is not a fallback: it is the ordinary default, and a
    // status line that complained about it would cry wolf on every session.
    assert_eq!(
        resolve_anchor(&monitors, None),
        Some(Anchor {
            index: 0,
            fell_back: false
        })
    );
    assert_eq!(resolve_anchor(&[], Some("DP-1")), None);
}

#[test]
fn nothing_marked_primary_anchors_on_the_first_monitor() {
    let monitors = vec![
        monitor("DP-1", 0, 0, 1920, 1080, false),
        monitor("DP-2", 1920, 0, 1920, 1080, false),
    ];
    assert_eq!(resolve_anchor(&monitors, None).map(|a| a.index), Some(0));
}

#[test]
fn one_screen_renders_only_the_anchor() {
    let groups = render_groups(&side_by_side(), DisplayMode::OneScreen, 1);
    assert_eq!(
        groups,
        vec![RenderGroup {
            width: 1920,
            height: 1080,
            monitors: vec![1]
        }]
    );
}

#[test]
fn different_resolutions_are_one_render_each_at_their_own_size() {
    let monitors = vec![
        monitor("DP-1", 0, 0, 1920, 1080, true),
        monitor("DP-2", 1920, 0, 2560, 1440, false),
        monitor("DP-3", 4480, 0, 1920, 1080, false),
    ];
    let groups = render_groups(&monitors, DisplayMode::EveryScreen, 0);
    assert_eq!(groups.len(), 2, "{groups:?}");
    assert_eq!(groups[0].monitors, vec![0, 2]);
    assert_eq!((groups[0].width, groups[0].height), (1920, 1080));
    assert_eq!(groups[1].monitors, vec![1]);
    assert_eq!((groups[1].width, groups[1].height), (2560, 1440));
}

#[test]
fn a_span_is_one_render_at_the_canvas_size_for_every_monitor() {
    let groups = render_groups(&side_by_side(), DisplayMode::AcrossScreens, 0);
    assert_eq!(
        groups,
        vec![RenderGroup {
            width: 3840,
            height: 1080,
            monitors: vec![0, 1]
        }]
    );
}

#[test]
fn a_screen_with_no_pixels_is_never_rendered_for() {
    let monitors = vec![
        monitor("DP-1", 0, 0, 1920, 1080, true),
        monitor("DP-2", 1920, 0, 0, 1080, false),
    ];
    for mode in DisplayMode::ALL {
        let groups = render_groups(&monitors, mode, 0);
        assert!(
            groups.iter().all(|group| group.monitors == vec![0]),
            "{mode:?} {groups:?}"
        );
    }
    assert_eq!(
        render_groups(&[], DisplayMode::EveryScreen, 0),
        [] as [RenderGroup; 0]
    );
}

/// A canvas whose pixel values encode their own position, so a crop that is
/// off by a row or a column is not a plausible image.
fn canvas(width: u32, height: u32) -> Vec<u8> {
    (0..height)
        .flat_map(|y| {
            (0..width).flat_map(move |x| {
                [
                    u8::try_from(x % 256).unwrap(),
                    u8::try_from(y % 256).unwrap(),
                    0,
                    255,
                ]
            })
        })
        .collect()
}

#[test]
fn the_crops_of_a_layout_tile_the_canvas() {
    let pixels = canvas(8, 4);
    let left = crop(
        &pixels,
        8,
        4,
        Rect {
            x: 0,
            y: 0,
            width: 4,
            height: 4,
        },
    )
    .unwrap();
    let right = crop(
        &pixels,
        8,
        4,
        Rect {
            x: 4,
            y: 0,
            width: 4,
            height: 4,
        },
    )
    .unwrap();
    assert_eq!(left.len() + right.len(), pixels.len());
    // Their first pixels are the canvas's columns 0 and 4.
    assert_eq!(left[0], 0);
    assert_eq!(right[0], 4);

    // And a crop of the whole canvas is the canvas.
    assert_eq!(
        crop(
            &pixels,
            8,
            4,
            Rect {
                x: 0,
                y: 0,
                width: 8,
                height: 4
            }
        ),
        Some(pixels)
    );
}

#[test]
fn a_crop_at_the_far_edge_is_not_off_by_a_row() {
    let pixels = canvas(8, 4);
    let corner = crop(
        &pixels,
        8,
        4,
        Rect {
            x: 6,
            y: 2,
            width: 2,
            height: 2,
        },
    )
    .unwrap();
    assert_eq!(&corner[..4], &[6, 2, 0, 255]);
    assert_eq!(&corner[corner.len() - 4..], &[7, 3, 0, 255]);
}

#[test]
fn a_crop_that_reaches_outside_the_canvas_is_refused() {
    let pixels = canvas(4, 4);
    let outside = Rect {
        x: 2,
        y: 0,
        width: 4,
        height: 4,
    };
    assert_eq!(crop(&pixels, 4, 4, outside), None);
    assert_eq!(
        crop(
            &pixels,
            4,
            4,
            Rect {
                x: -1,
                y: 0,
                width: 2,
                height: 2
            }
        ),
        None
    );
    // A buffer that is not the size it claims is refused rather than read
    // past its end.
    assert_eq!(
        crop(
            &pixels,
            8,
            4,
            Rect {
                x: 0,
                y: 0,
                width: 2,
                height: 2
            }
        ),
        None
    );
}

#[test]
fn the_modes_round_trip_through_their_positions_and_their_names() {
    for mode in DisplayMode::ALL {
        assert_eq!(
            DisplayMode::from_index(i32::try_from(mode.index()).unwrap()),
            mode
        );
        let text = toml::to_string(&Wrapper { mode }).unwrap();
        assert!(text.contains(mode.name()), "{text}");
        assert_eq!(toml::from_str::<Wrapper>(&text).unwrap().mode, mode);
        assert_eq!(DisplayMode::from_name(mode.name()), Some(mode));
        assert_ne!(mode.label(), "");
    }
    // A name nothing answers to costs the default rather than the rest of
    // the config file.
    assert_eq!(DisplayMode::from_name("every-other-screen"), None);
    assert_eq!(
        toml::from_str::<Wrapper>("mode = \"every-other-screen\"")
            .unwrap()
            .mode,
        DisplayMode::default()
    );
    // Out of range is the default rather than a panic: the combo's index
    // arrives from the UI, and -1 is what an empty combo answers with.
    assert_eq!(DisplayMode::from_index(-1), DisplayMode::default());
    assert_eq!(DisplayMode::from_index(99), DisplayMode::default());
}

#[derive(Serialize, Deserialize)]
struct Wrapper {
    mode: DisplayMode,
}
