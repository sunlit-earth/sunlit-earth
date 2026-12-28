use std::sync::{Mutex, MutexGuard};

use super::*;

/// Serializes every test that publishes, because the publish record in
/// [`PUBLISHED`] is process-global and two publishes at once would each see
/// the other's generation.
static SERIAL: Mutex<()> = Mutex::new(());

/// A disposable wallpaper directory that lasts one test.
///
/// Holding it redirects [`wallpaper_dir`] at a fresh temporary directory and
/// clears the process-global publish record, so a test publishes in isolation
/// and never touches the developer's real wallpaper. Dropping it clears the
/// redirect and the record and removes the directory. The lock it holds is
/// what serializes the publishing tests.
pub(crate) struct Scratch {
    _serial: MutexGuard<'static, ()>,
    _guard: crate::user_state::ScratchGuard,
    dir: crate::test_support::ScratchDir,
}

impl Scratch {
    pub(crate) fn new(name: &str) -> Self {
        let serial = SERIAL
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = crate::test_support::ScratchDir::new(&format!("wallpaper_{name}"));
        let guard = crate::user_state::scratch_for_this_thread(dir.path());
        reset_published();
        Self {
            _serial: serial,
            _guard: guard,
            dir,
        }
    }

    pub(crate) fn dir(&self) -> &Path {
        self.dir.path()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        reset_published();
    }
}

/// Forget any in-process publish, so a test starts where a fresh process would.
pub(crate) fn reset_published() {
    *PUBLISHED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
}

/// The isolation itself: while a test holds a [`Scratch`], a publish resolves
/// to that scratch directory and never to the live data directory. This is
/// the guard that keeps a forgetful future test off the developer's desktop.
#[test]
fn a_publish_under_test_stays_out_of_the_real_data_directory() {
    let scratch = Scratch::new("isolation_guard");
    let resolved = wallpaper_dir().expect("the scratch directory resolves");
    assert!(
        resolved.starts_with(scratch.dir()),
        "a publish under test resolved to {resolved:?}, outside the scratch {:?}",
        scratch.dir()
    );
    let mut publication = begin_publication().expect("a generation to publish into");
    let path = publication
        .write("0", &[255u8, 0, 0, 255], 1, 1)
        .expect("write a pixel");
    assert!(
        path.starts_with(scratch.dir()),
        "a written wallpaper {path:?} escaped the scratch {:?}",
        scratch.dir()
    );
}

#[test]
#[should_panic(expected = "has not claimed user state")]
fn resolving_the_wallpaper_directory_without_a_scratch_refuses() {
    let _ = wallpaper_dir();
}

/// A tiny RGBA image whose one pixel carries `channels`, so a decode reads
/// back something recognizable.
pub(crate) fn pixels(width: u32, height: u32, channels: [u8; 4]) -> Vec<u8> {
    (0..width * height).flat_map(|_| channels).collect()
}

#[test]
fn each_publish_gets_its_own_generation_directory() {
    let scratch = Scratch::new("generation_names");
    let first = begin_publication().expect("a generation");
    let second = begin_publication().expect("another generation");
    assert_ne!(first.dir, second.dir, "two publishes shared a directory");
    for dir in [&first.dir, &second.dir] {
        assert!(
            dir.starts_with(scratch.dir()),
            "{dir:?} escaped the scratch"
        );
        assert!(
            is_generation_dir(dir),
            "{dir:?} is not a generation directory"
        );
    }
}

/// The Arc dedupe is the whole reason two screens of one size cost one
/// render, and it now lives in one place for both platforms, so this is
/// where it is pinned: a shared frame is one file, a screen with no picture
/// keeps its position, and the anchor is named.
#[test]
#[cfg(any(windows, target_os = "linux"))]
fn screens_showing_the_same_picture_are_written_once_and_keep_their_places() {
    use std::sync::Arc;

    use crate::display::Monitor;
    use crate::display::layout::DisplayMode;
    use crate::engine::wallpaper_sink::{Frame, JobImages, WallpaperJob};

    let _scratch = Scratch::new("write_job");
    let screen = |id: &str, x: i32| Monitor {
        id: id.to_owned(),
        label: id.to_owned(),
        x,
        y: 0,
        width: 2,
        height: 2,
        primary: x == 0,
    };
    let shared = Arc::new(Frame::new(pixels(2, 2, [1, 2, 3, 255]), 2, 2));
    let job = WallpaperJob {
        mode: DisplayMode::EveryScreen,
        monitors: vec![screen("A", 0), screen("B", 2), screen("C", 4)],
        anchor: 1,
        images: JobImages::PerMonitor(vec![
            Some(Arc::clone(&shared)),
            Some(Arc::clone(&shared)),
            None,
        ]),
    };

    let mut publication = begin_publication().expect("a generation");
    let written = publication.write_job(&job).expect("write the images");

    assert_eq!(written.paths.len(), 3, "one answer per screen");
    assert_eq!(
        written.paths[0], written.paths[1],
        "one encode for the frame both screens share"
    );
    assert_eq!(
        written.paths[2], None,
        "the unpainted screen keeps its place"
    );
    assert_eq!(
        written.anchor, written.paths[1],
        "the anchor's own file, not the first written"
    );
    assert_eq!(
        publication.files.len(),
        1,
        "one file on disk, not one per screen"
    );
}

#[test]
fn a_written_wallpaper_is_whole_and_leaves_no_temporary() {
    let _scratch = Scratch::new("atomic_write");
    let mut publication = begin_publication().expect("a generation");
    let path = publication
        .write("0", &pixels(4, 4, [255, 0, 0, 255]), 4, 4)
        .expect("write the image");

    let decoded = image::open(&path).expect("the destination decodes as a whole PNG");
    assert_eq!((decoded.width(), decoded.height()), (4, 4));

    let leftovers: Vec<_> = generation_temporaries(&publication.dir);
    assert!(
        leftovers.is_empty(),
        "a finished write left a temporary behind: {leftovers:?}"
    );
}

#[test]
fn a_write_that_cannot_be_placed_leaves_no_temporary_or_partial_file() {
    let _scratch = Scratch::new("failed_write");
    let mut publication = begin_publication().expect("a generation");
    // A directory where the finished PNG would go: the encode into the
    // temporary succeeds, and the rename onto this fails.
    let destination = publication.dir.join("0.png");
    std::fs::create_dir(&destination).expect("stand a directory in the way");

    let error = publication
        .write("0", &pixels(4, 4, [255, 0, 0, 255]), 4, 4)
        .expect_err("the rename onto a directory fails");
    assert_ne!(error, "");

    assert!(
        destination.is_dir(),
        "the destination was clobbered instead of left as it was"
    );
    let leftovers = generation_temporaries(&publication.dir);
    assert!(
        leftovers.is_empty(),
        "a failed write left a temporary behind: {leftovers:?}"
    );
}

#[test]
fn no_path_is_ever_reused_across_publishes() {
    let _scratch = Scratch::new("no_reuse");
    let publish = |suffixes: &[&str]| -> Vec<PathBuf> {
        let mut publication = begin_publication().expect("a generation");
        for suffix in suffixes {
            publication
                .write(suffix, &pixels(2, 2, [0, 0, 255, 255]), 2, 2)
                .expect("write an image");
        }
        let files = publication.files.clone();
        publication
            .commit(Vec::new(), Painted::default())
            .expect("the record")
            .confirm();
        files
    };

    let first = publish(&["0", "1", "canvas"]);
    let second = publish(&["0"]);
    let third = publish(&["0", "1"]);

    for (earlier, later) in [(&first, &second), (&second, &third), (&first, &third)] {
        for path in later {
            assert!(
                !earlier.contains(path),
                "{} was handed out by an earlier publish too",
                path.display()
            );
        }
    }
}

/// The depth holds whatever the screens show, counts the publish in flight,
/// and never costs that one its place.
#[test]
fn the_sweep_keeps_exactly_the_depth_it_is_given() {
    let scratch = Scratch::new("sweep_depth");
    let connected = ["only".to_owned()];
    // Recorded by hand, so the sweep under test is the only one that runs.
    let make = |count: usize| -> Vec<PathBuf> {
        (0..count)
            .map(|_| {
                let mut publication = begin_publication().expect("a generation");
                publication
                    .write("0", &pixels(1, 1, [0, 0, 255, 255]), 1, 1)
                    .expect("write an image");
                publication.committed = true;
                Record {
                    sequence: Record::next_sequence(scratch.dir()),
                    confirmed: true,
                    painted: Painted::only(connected.to_vec()),
                }
                .write(&publication.dir)
                .expect("the record");
                publication.dir.clone()
            })
            .collect()
    };
    let standing =
        |dirs: &[PathBuf]| -> Vec<bool> { dirs.iter().map(|dir| dir.exists()).collect() };

    let deep = make(6);
    sweep_generations(scratch.dir(), &deep[5], &connected, 4);
    assert_eq!(standing(&deep), [false, false, true, true, true, true]);

    let shallow = make(3);
    sweep_generations(scratch.dir(), &shallow[2], &connected, 2);
    assert_eq!(standing(&shallow), [false, true, true]);
    assert_eq!(standing(&deep), [false; 6]);

    // A clock set back dates the publish in flight before the others.
    let dated = make(3);
    sweep_generations(scratch.dir(), &dated[0], &connected, 2);
    assert_eq!(standing(&dated), [true, false, true]);
}

#[test]
fn a_publish_that_cannot_be_recorded_fails_and_leaves_nothing_behind() {
    let scratch = Scratch::new("unrecorded");
    let shown = publish(&["only"], &["only"], Setter::Took);
    let mut publication = begin_publication().expect("a generation");
    publication
        .write("0", &pixels(1, 1, [0, 0, 255, 255]), 1, 1)
        .expect("write an image");
    std::fs::create_dir(publication.dir.join(RECORD_NAME)).expect("stand in the way");
    let refused = publication.commit(vec!["only".to_owned()], Painted::default());
    assert!(refused.is_err());
    assert_eq!(generation_dirs(scratch.dir()), [shown.as_path()]);
    assert_eq!(published_wallpaper_files().unwrap(), [shown.join("0.png")]);
}

#[test]
fn a_publish_that_is_never_committed_leaves_nothing_behind() {
    let scratch = Scratch::new("uncommitted");
    let mut publication = begin_publication().expect("a generation");
    publication
        .write("0", &pixels(1, 1, [0, 0, 255, 255]), 1, 1)
        .expect("write an image");
    drop(publication);
    assert_eq!(count(&scratch), 0);
}

#[test]
fn the_sweep_keeps_this_platforms_generations_and_clears_the_legacy_files() {
    let scratch = Scratch::new("sweep");
    let root = scratch.dir().to_path_buf();

    // A slot-era layout and a single-image name, which nothing names any more.
    for legacy in [
        "wallpaper-1-0.png",
        "wallpaper-2-canvas.png",
        "wallpaper-1.png",
    ] {
        std::fs::write(root.join(legacy), b"not really a png").unwrap();
    }

    // One more than the platform keeps, so exactly one is swept whatever
    // the depth is.
    let generations: Vec<PathBuf> = (0..=GENERATIONS_KEPT)
        .map(|_| publish(&["only"], &["only"], Setter::Took))
        .collect();

    assert!(
        !generations[0].exists(),
        "the oldest generation was not swept"
    );
    for kept in &generations[1..] {
        assert!(
            kept.exists(),
            "{} is inside the {GENERATIONS_KEPT} this platform keeps",
            kept.display()
        );
    }

    for legacy in [
        "wallpaper-1-0.png",
        "wallpaper-2-canvas.png",
        "wallpaper-1.png",
    ] {
        assert!(
            !root.join(legacy).exists(),
            "{legacy} survived a publish, and each is as large as a screen"
        );
    }
}

#[test]
fn the_first_publish_keeps_the_legacy_files_the_desktop_may_still_show() {
    let scratch = Scratch::new("legacy_first_publish");
    let root = scratch.dir().to_path_buf();
    let legacy = ["wallpaper-1-0.png", "wallpaper-2-0.png"];
    for name in legacy {
        std::fs::write(root.join(name), b"not really a png").unwrap();
    }

    publish(&["only"], &["only"], Setter::Took);
    for name in legacy {
        assert!(
            root.join(name).exists(),
            "{name} was swept while the desktop may still be showing it"
        );
    }

    publish(&["only"], &["only"], Setter::Took);
    for name in legacy {
        assert!(
            !root.join(name).exists(),
            "{name} survived the publish after a generation was set"
        );
    }
}

/// Whether the setter of a publish took its files.
#[derive(Clone, Copy, PartialEq)]
enum Setter {
    Took,
    Failed,
}

/// One publish on a session of `connected` screens that gives one picture
/// to all of `painted`, and the generation it wrote.
fn publish(connected: &[&str], painted: &[&str], setter: Setter) -> PathBuf {
    let ids = |screens: &[&str]| screens.iter().map(|&id| id.to_owned()).collect();
    let mut publication = begin_publication().expect("a generation");
    publication
        .write("0", &pixels(2, 2, [0, 0, 255, 255]), 2, 2)
        .expect("write an image");
    let handover = publication
        .commit(ids(connected), Painted::only(ids(painted)))
        .expect("the record");
    let dir = handover.dir.clone();
    if setter == Setter::Took {
        handover.confirm();
    }
    dir
}

/// How many generations are on disk.
pub(crate) fn count(scratch: &Scratch) -> usize {
    generation_dirs(scratch.dir()).len()
}

#[test]
fn a_screen_left_alone_keeps_the_generation_it_still_references() {
    for restarting in [false, true] {
        let scratch = Scratch::new("one_screen_kept");
        let both = ["left", "right"];
        let every = publish(&both, &both, Setter::Took);
        for round in 1..=GENERATIONS_KEPT + 3 {
            if restarting {
                reset_published();
            }
            publish(&both, &["left"], Setter::Took);
            assert!(
                every.exists(),
                "one-screen publish {round} swept the file the other screen \
                 still shows (restarting: {restarting})"
            );
            assert!(count(&scratch) <= GENERATIONS_KEPT + 1);
        }

        for _ in 0..GENERATIONS_KEPT {
            publish(&both, &both, Setter::Took);
        }
        assert!(!every.exists(), "no screen shows the old layout any more");
        assert_eq!(count(&scratch), GENERATIONS_KEPT);
    }
}

#[test]
fn failed_setters_leave_the_generation_the_desktop_shows() {
    let scratch = Scratch::new("setter_failed");
    let both = ["left", "right"];
    let shown = publish(&both, &both, Setter::Took);
    for round in 1..=10 {
        let failed = publish(&both, &both, Setter::Failed);
        assert!(shown.exists(), "failure {round} swept what is on screen");
        assert!(failed.exists(), "the setter may have got part of the way");
        assert!(
            count(&scratch) <= 2 + 2 * UNCONFIRMED_KEPT,
            "failure {round}"
        );
    }

    publish(&both, &both, Setter::Took);
    assert!(count(&scratch) <= GENERATIONS_KEPT);
    assert!(shown.exists(), "the generation shown until just now");
}

/// A setter that failed may have painted a screen first, so what it wrote
/// outlives the publishes that leave that screen alone.
#[test]
fn a_failed_publish_is_kept_until_its_screens_are_painted_again() {
    let _scratch = Scratch::new("setter_failed_part_way");
    let both = ["left", "right"];
    publish(&both, &both, Setter::Took);
    let partial = publish(&both, &both, Setter::Failed);
    for _ in 0..=GENERATIONS_KEPT {
        publish(&both, &["left"], Setter::Took);
        assert!(partial.exists());
    }
    publish(&both, &["right"], Setter::Took);
    assert!(!partial.exists());
}

/// Failures that only another screen can still show do not cost a screen the
/// file a failed setter gave it, and neither does the publish in flight.
#[test]
fn older_failures_do_not_push_out_the_one_a_screen_shows() {
    let _scratch = Scratch::new("failures_apart");
    let ids = |screens: &[&str]| screens.iter().map(|&id| id.to_owned()).collect();
    let run = |connected: &[&str], painted: Painted, setter: Setter| -> PathBuf {
        let mut publication = begin_publication().expect("a generation");
        let path = publication
            .write("0", &pixels(1, 1, [0, 0, 255, 255]), 1, 1)
            .expect("write an image");
        let handover = publication
            .commit(ids(connected), painted)
            .expect("the record");
        if setter == Setter::Took {
            handover.confirm();
        }
        path
    };
    let docked = ["laptop", "desk"];
    let all = |connected: &[&str]| Painted::every(ids(connected), "one image");
    run(&docked, all(&docked), Setter::Took);
    run(&docked, all(&docked), Setter::Failed);
    run(&docked, all(&docked), Setter::Failed);
    run(&["laptop"], all(&["laptop"]), Setter::Took);
    let shown = run(&["laptop"], all(&["laptop"]), Setter::Failed);
    for _ in 1..2 * UNCONFIRMED_KEPT {
        run(&["laptop"], all(&["laptop"]), Setter::Failed);
    }

    let desk_alone = Painted {
        screens: ids(&["desk"]),
        elsewhere: Some(Elsewhere {
            setter: "one image".to_owned(),
            left_alone: ids(&["laptop"]),
        }),
    };
    run(&docked, desk_alone, Setter::Took);
    assert!(shown.exists(), "the laptop still shows it");
}

/// Generations an older version left carry no record of their screens.
#[test]
fn a_generation_without_a_record_is_kept_until_every_screen_is_repainted() {
    let _scratch = Scratch::new("no_record");
    let both = ["left", "right"];
    let unrecorded = [
        publish(&both, &both, Setter::Took),
        publish(&both, &["left"], Setter::Took),
    ];
    for dir in &unrecorded {
        std::fs::remove_file(dir.join(RECORD_NAME)).expect("the record");
    }
    reset_published();

    for _ in 0..=GENERATIONS_KEPT {
        publish(&both, &["left"], Setter::Took);
        assert!(unrecorded.iter().all(|dir| dir.exists()));
    }
    for _ in 0..GENERATIONS_KEPT {
        publish(&both, &["right"], Setter::Took);
    }
    assert!(!unrecorded.iter().any(|dir| dir.exists()));
}

/// A screen that is not connected comes back to the path it was given, and
/// screens that never come back do not add up.
#[test]
fn a_disconnected_screen_keeps_its_file_within_a_bound() {
    let scratch = Scratch::new("disconnected");
    let docked = publish(&["laptop", "desk"], &["laptop", "desk"], Setter::Took);
    for _ in 0..=GENERATIONS_KEPT {
        publish(&["laptop"], &["laptop"], Setter::Took);
    }
    assert!(docked.exists());

    for visit in 0..ABSENT_KEPT + GENERATIONS_KEPT + 2 {
        let projector = format!("projector-{visit}");
        publish(&["laptop", &projector], &[&projector], Setter::Took);
    }
    publish(&["laptop"], &["laptop"], Setter::Took);
    assert!(count(&scratch) <= GENERATIONS_KEPT + ABSENT_KEPT);
    assert!(!docked.exists());
}

#[test]
fn a_legacy_file_stays_while_a_screen_was_never_given_a_generation() {
    let scratch = Scratch::new("legacy_one_screen");
    let legacy = scratch.dir().join("wallpaper-1-1.png");
    std::fs::write(&legacy, b"not really a png").unwrap();
    let both = ["left", "right"];
    publish(&both, &both, Setter::Failed);
    for _ in 0..3 {
        publish(&both, &["left"], Setter::Took);
        assert!(legacy.exists(), "the right screen may still show it");
    }
    publish(&both, &["right"], Setter::Took);
    assert!(!legacy.exists());
}

#[test]
fn the_read_back_names_the_newest_generation_across_a_restart() {
    let _scratch = Scratch::new("read_back");

    let mut first = begin_publication().expect("a generation");
    first
        .write("0", &pixels(2, 2, [255, 0, 0, 255]), 2, 2)
        .unwrap();
    first
        .commit(Vec::new(), Painted::default())
        .expect("the record")
        .confirm();

    let mut second = begin_publication().expect("a generation");
    let newest = second
        .write("0", &pixels(2, 2, [0, 0, 255, 255]), 2, 2)
        .expect("the newest file");
    let newest_dir = second.dir.clone();
    second
        .commit(Vec::new(), Painted::default())
        .expect("the record")
        .confirm();

    // The in-process record still names what was just written.
    assert_eq!(published_wallpaper_files().unwrap(), vec![newest.clone()]);

    // As a fresh process would, with the record gone.
    reset_published();
    let read_back = published_wallpaper_files().unwrap();
    assert_eq!(
        read_back,
        vec![newest],
        "the read-back is not the newest generation"
    );
    assert!(read_back.iter().all(|path| path.starts_with(&newest_dir)));

    // And the next publish is a directory the read-back did not name.
    let next = begin_publication().expect("a generation");
    assert_ne!(
        next.dir, newest_dir,
        "a fresh publish reused the newest path"
    );
}

/// What each screen shows after any sequence of setters, layouts, failures
/// and restarts is on disk, and what is on disk is bounded.
///
/// Three setters share the desktop, as on Windows: one that addresses each
/// screen, and two that take one image, of which one reaches screens that
/// are unplugged and the other does not.
#[test]
fn no_sequence_of_publishes_costs_a_screen_its_file() {
    const SCREENS: [&str; 3] = ["a", "b", "c"];
    for seed in 0..3u64 {
        let scratch = Scratch::new("model");
        let mut shows: HashMap<&str, PathBuf> = HashMap::new();
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) + 1;
        let mut draw = |below: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % below
        };
        let mut connected = SCREENS.to_vec();
        let mut log = Vec::new();
        // Failures in a row, and those since each screen was last painted
        // for certain. Past the cap the sweep promises a screen nothing, and
        // screens that are gone share one cap.
        let mut streak = 0;
        let mut failures: HashMap<&str, usize> = HashMap::new();
        for _ in 0..40 {
            if draw(3) == 0 {
                connected = SCREENS.into_iter().filter(|_| draw(2) == 0).collect();
                if connected.is_empty() {
                    connected.push(SCREENS[0]);
                }
            }
            if draw(4) == 0 {
                reset_published();
            }
            let ids = |screens: &[&str]| screens.iter().map(|&id| id.to_owned()).collect();
            let setter = draw(4);
            let given = if setter == 0 {
                vec![connected[0]]
            } else {
                connected.clone()
            };
            let painted = match setter {
                0 | 1 => Painted::only(ids(&given)),
                2 => Painted::every(ids(&given), "reaches everything"),
                _ => Painted::every(ids(&given), "reaches the connected"),
            };
            let mut publication = begin_publication().expect("a generation");
            let path = publication
                .write("0", &pixels(1, 1, [0, 0, 255, 255]), 1, 1)
                .expect("write an image");
            let handover = publication
                .commit(ids(&connected), painted)
                .expect("the record");
            let reached = if setter == 2 {
                SCREENS.to_vec()
            } else {
                given.clone()
            };
            let failed = streak < 2 && draw(3) == 0;
            let hit: Vec<&str> = reached
                .into_iter()
                .filter(|_| !failed || draw(2) == 0)
                .collect();
            log.push((connected.clone(), setter, failed, hit.clone()));
            shows.extend(hit.into_iter().map(|screen| (screen, path.clone())));
            if failed {
                streak += 1;
                for screen in SCREENS {
                    *failures.entry(screen).or_default() += 1;
                }
            } else {
                streak = 0;
                for screen in given {
                    failures.remove(screen);
                }
                handover.confirm();
            }
            let past = |screen: &str| {
                failures
                    .get(screen)
                    .is_some_and(|&n| n > 2 * UNCONFIRMED_KEPT)
            };
            let gone_past = SCREENS
                .iter()
                .any(|screen| !connected.contains(screen) && past(screen));
            shows.retain(|screen, _| !past(screen) && (connected.contains(screen) || !gone_past));
            for (screen, image) in &shows {
                assert!(
                    image.exists(),
                    "seed {seed}: {screen} lost its file: {log:?}"
                );
            }
            // A connected screen shows its own latest, or one of either
            // setter whose reach is not known.
            let bound = GENERATIONS_KEPT + 3 * SCREENS.len() + ABSENT_KEPT;
            let unconfirmed = 2 * UNCONFIRMED_KEPT * (SCREENS.len() + 1) + 1;
            assert!(count(&scratch) <= bound + unconfirmed);
        }
    }
}

/// A clock that was ahead when an earlier generation was written, and set
/// right since, changes neither what is swept nor what is read back.
#[test]
fn a_generation_dated_in_the_future_does_not_outrank_later_ones() {
    let scratch = Scratch::new("clock_ahead");
    let both = ["left", "right"];
    let ahead = publish(&both, &both, Setter::Took);
    std::fs::File::options()
        .write(true)
        .open(ahead.join("0.png"))
        .and_then(|file| {
            file.set_modified(std::time::SystemTime::now() + std::time::Duration::from_hours(48))
        })
        .expect("date the image");
    reset_published();

    for _ in 0..GENERATIONS_KEPT {
        publish(&both, &both, Setter::Took);
    }
    let shown = publish(&both, &both, Setter::Took);
    reset_published();
    assert_eq!(published_wallpaper_files().unwrap(), [shown.join("0.png")]);
    assert!(!ahead.exists(), "no screen shows it any more");
    for round in 0..=GENERATIONS_KEPT {
        publish(&both, &["left"], Setter::Took);
        assert!(shown.exists(), "round {round}: the right screen shows it");
    }
    assert!(count(&scratch) <= GENERATIONS_KEPT + 1);
}

/// The temporary files left in a generation directory, `<name>.tmp`-suffixed.
fn generation_temporaries(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("tmp"))
        })
        .collect()
}
