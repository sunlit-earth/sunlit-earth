use std::fs;

use PackKind::{Day, Mask, Night};
use crossbeam_channel::{Receiver, Sender};

use super::*;
use crate::assets::tiles::{CACHE_SUBDIR, FIXTURE, pack_path};
use crate::test_support::{ScratchDir, write_cube_fixture};

#[test]
fn the_order_is_a_ranking_of_every_pack_for_every_month() {
    for month in 0..MONTHS {
        let mut ranks: Vec<_> = PackKind::all().map(|kind| rank(kind, month)).collect();
        ranks.sort_unstable();
        assert_eq!(ranks, (0..PACKS).collect::<Vec<_>>(), "month {month}");
    }
    assert_eq!(PackKind::all().count(), PACKS);
}

fn order(month: usize) -> Vec<PackKind> {
    let mut kinds: Vec<_> = PackKind::all().collect();
    kinds.sort_by_key(|&kind| rank(kind, month));
    kinds
}

#[test]
fn the_first_frame_comes_first_and_then_the_nearest_months_next_first() {
    assert_eq!(
        order(4),
        [
            Mask,
            Day(4),
            Night,
            Day(5),
            Day(3),
            Day(6),
            Day(2),
            Day(7),
            Day(1),
            Day(8),
            Day(0),
            Day(9),
            Day(11),
            Day(10),
        ]
    );
    assert_eq!(
        order(11)[..7],
        [Mask, Day(11), Night, Day(0), Day(10), Day(1), Day(9)],
        "the year wraps"
    );
    assert_eq!(order(0)[13], Day(6), "the month opposite comes last");
}

#[test]
fn only_the_rest_of_the_year_waits_at_the_gate() {
    for month in 0..MONTHS {
        let open: Vec<_> = PackKind::all().filter(|&k| !gated(k, month)).collect();
        assert_eq!(open, [Day(month), Night, Mask]);
    }
}

#[test]
fn the_pool_leaves_two_cores_and_takes_at_most_four() {
    let threads = default_threads();
    assert!((1..=4).contains(&threads), "{threads}");
}

#[test]
fn the_handle_can_move_to_and_be_shared_with_another_thread() {
    fn send_and_sync<T: Send + Sync>() {}
    send_and_sync::<Transcoder>();
}

/// Long enough for any fixture run, and only ever reached by a failure.
const WAIT: Duration = Duration::from_secs(120);

struct Setup {
    dir: ScratchDir,
    textures: CubeTextures,
}

impl Setup {
    fn new(name: &str) -> Self {
        let dir = ScratchDir::new(&format!("transcoder_{name}"));
        write_cube_fixture(&dir.join("textures"));
        let textures = CubeTextures::resolve(&dir.join("textures"));
        Self { dir, textures }
    }

    fn cache(&self) -> PathBuf {
        self.dir.join("cache")
    }

    fn start(&self, month: usize, probe: &Probe) -> Transcoder {
        Transcoder::start(TranscoderConfig {
            geometry: FIXTURE,
            threads: 2,
            notify: probe.notify(),
            ..TranscoderConfig::new(self.cache(), self.textures.clone(), month)
        })
    }

    /// The names in the pack directory, sorted.
    fn files(&self) -> Vec<String> {
        let mut names: Vec<_> =
            fs::read_dir(self.cache().join(CACHE_SUBDIR)).map_or_default(|entries| {
                entries
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            });
        names.sort();
        names
    }
}

fn file_names(kinds: &[PackKind]) -> Vec<String> {
    let mut names: Vec<_> = kinds.iter().map(|kind| kind.file_name()).collect();
    names.sort();
    names
}

type Seen = Vec<(TranscodeStatus, Option<std::cmp::Ordering>)>;

/// The notify callback's view: every status the worker published, where
/// the worker's priority stood each time, and a hold that stops the worker
/// the first time it announces one phase until the test lets it go.
struct Probe {
    seen: Arc<Mutex<Seen>>,
    hold: Option<Phase>,
    reached: (Sender<()>, Receiver<()>),
    release: (Sender<()>, Receiver<()>),
}

impl Probe {
    fn new() -> Self {
        Self {
            seen: Arc::default(),
            hold: None,
            reached: crossbeam_channel::bounded(1),
            release: crossbeam_channel::bounded(1),
        }
    }

    fn holding(phase: Phase) -> Self {
        Self {
            hold: Some(phase),
            ..Self::new()
        }
    }

    fn notify(&self) -> TranscodeNotify {
        let seen = Arc::clone(&self.seen);
        let armed = AtomicBool::new(self.hold.is_some());
        let hold = self.hold.clone();
        let reached = self.reached.0.clone();
        let release = self.release.1.clone();
        Arc::new(move |status: &TranscodeStatus| {
            let lowered = thread_priority::lowered();
            seen.lock().expect("seen").push((status.clone(), lowered));
            if hold.as_ref() == Some(&status.phase) && armed.swap(false, Ordering::SeqCst) {
                reached.send(()).expect("the test waits for the hold");
                release
                    .recv_timeout(WAIT)
                    .expect("the test lets the worker go");
            }
        })
    }

    /// Wait until the worker is held.
    fn reached(&self) {
        self.reached
            .1
            .recv_timeout(WAIT)
            .expect("the worker reaches the hold");
    }

    fn release(&self) {
        self.release.0.send(()).expect("the worker is held");
    }

    fn phases(&self) -> Vec<Phase> {
        let seen = self.seen.lock().expect("seen");
        seen.iter()
            .map(|(status, _)| status.phase.clone())
            .collect()
    }

    fn builds(&self, kind: PackKind) -> usize {
        self.phases()
            .iter()
            .filter(|&phase| *phase == Phase::Building(kind))
            .count()
    }
}

fn settled(transcoder: &Transcoder) -> TranscodeStatus {
    transcoder
        .wait_until(WAIT, TranscodeStatus::is_settled)
        .expect("the transcoder settles")
}

/// `first`, then the rest of `order(month)` in its order.
fn then(first: &[PackKind], month: usize) -> Vec<PackKind> {
    let rest = order(month)
        .into_iter()
        .filter(|kind| !first.contains(kind));
    first.iter().copied().chain(rest).collect()
}

#[test]
fn a_first_start_builds_every_pack_in_order_and_says_so() {
    let setup = Setup::new("order");
    let probe = Probe::new();
    let transcoder = setup.start(4, &probe);
    let status = settled(&transcoder);
    assert_eq!(status.phase, Phase::Done);
    assert_eq!(status.ready, order(4));
    assert!(status.failed.is_empty(), "{:?}", status.failed);
    assert_eq!(transcoder.landed(), order(4));
    assert!(transcoder.landed().is_empty(), "each pack lands once");
    drop(transcoder);

    let mut expected: Vec<_> = order(4).into_iter().map(Phase::Building).collect();
    expected.push(Phase::Done);
    assert_eq!(probe.phases(), expected);
    let seen = probe.seen.lock().expect("seen");
    for (i, (status, lowered)) in seen.iter().enumerate() {
        assert_eq!(status.ready, order(4)[..i], "the status after {i} builds");
        assert!(
            lowered.is_none_or(|o| o == std::cmp::Ordering::Equal),
            "the worker runs below normal priority: {lowered:?}"
        );
    }
    assert_eq!(setup.files(), file_names(&order(4)));
}

#[test]
fn a_second_start_over_a_whole_cache_builds_nothing() {
    let setup = Setup::new("second_start");
    settled(&setup.start(0, &Probe::new()));
    let stamps = |setup: &Setup| -> Vec<_> {
        PackKind::all()
            .map(|kind| {
                fs::metadata(pack_path(&setup.cache(), kind))
                    .and_then(|m| m.modified())
                    .expect("a pack")
            })
            .collect()
    };
    let before = stamps(&setup);

    let probe = Probe::new();
    let transcoder = setup.start(7, &probe);
    let status = settled(&transcoder);
    assert_eq!(status.phase, Phase::Done);
    assert_eq!(status.ready, order(7), "checked in the new month's order");
    assert_eq!(transcoder.landed(), order(7));
    let phases = probe.phases();
    assert!(
        !phases
            .iter()
            .any(|phase| matches!(phase, Phase::Building(_))),
        "{phases:?}"
    );
    assert_eq!(stamps(&setup), before, "no pack was written again");
}

#[test]
fn a_new_month_takes_over_from_a_day_pack_in_progress() {
    let setup = Setup::new("month_preempts");
    let probe = Probe::holding(Phase::Building(Day(1)));
    let transcoder = setup.start(0, &probe);
    probe.reached();
    transcoder.set_month(6);
    probe.release();
    let status = settled(&transcoder);

    assert_eq!(status.ready, then(&[Mask, Day(0), Night], 6));
    assert_eq!(
        probe.builds(Day(1)),
        2,
        "February gave way and was built last"
    );
    assert_eq!(
        setup.files(),
        file_names(&order(6)),
        "no temporary file is left"
    );
}

#[test]
fn a_new_month_waits_for_a_first_frame_pack_in_progress() {
    let setup = Setup::new("month_waits");
    let probe = Probe::holding(Phase::Building(Night));
    let transcoder = setup.start(0, &probe);
    probe.reached();
    transcoder.set_month(6);
    probe.release();
    let status = settled(&transcoder);

    assert_eq!(status.ready, then(&[Mask, Day(0), Night], 6));
    assert_eq!(probe.builds(Night), 1);
}

#[test]
fn a_new_month_that_is_built_already_only_reorders_the_rest() {
    let setup = Setup::new("month_reorders");
    // With January in force the mask, January, the night and February come
    // first, then December, which is building when February comes into
    // force.
    let probe = Probe::holding(Phase::Building(Day(11)));
    let transcoder = setup.start(0, &probe);
    probe.reached();
    transcoder.set_month(1);
    probe.release();
    let status = settled(&transcoder);

    assert_eq!(
        status.ready,
        then(&[Mask, Day(0), Night, Day(1), Day(11)], 1)
    );
    assert_eq!(probe.builds(Day(11)), 1, "December was not cancelled");
}

#[test]
fn the_rest_of_the_year_waits_while_the_gate_is_closed() {
    let setup = Setup::new("gate");
    let probe = Probe::holding(Phase::Building(Mask));
    let transcoder = setup.start(3, &probe);
    probe.reached();
    transcoder.set_paused(true);
    probe.release();

    let paused = transcoder
        .wait_until(WAIT, |s| s.phase == Phase::Paused)
        .expect("the worker stops at the gate");
    assert_eq!(
        paused.ready,
        [Mask, Day(3), Night],
        "the first frame's packs"
    );

    transcoder.set_month(8);
    let paused = transcoder
        .wait_until(WAIT, |s| s.phase == Phase::Paused && s.is_ready(Day(8)))
        .expect("the month in force is built behind the closed gate");
    assert_eq!(paused.ready, [Mask, Day(3), Night, Day(8)]);

    transcoder.set_paused(false);
    let status = settled(&transcoder);
    assert_eq!(status.phase, Phase::Done);
    assert_eq!(status.ready, then(&[Mask, Day(3), Night, Day(8)], 8));
}

#[test]
fn closing_the_gate_cancels_a_build_of_the_rest_of_the_year() {
    let setup = Setup::new("gate_cancels");
    let probe = Probe::holding(Phase::Building(Day(4)));
    let transcoder = setup.start(3, &probe);
    probe.reached();
    transcoder.set_paused(true);
    probe.release();

    let paused = transcoder
        .wait_until(WAIT, |s| s.phase == Phase::Paused)
        .expect("the worker stops at the gate");
    assert_eq!(paused.ready, [Mask, Day(3), Night]);
    assert_eq!(
        setup.files(),
        file_names(&[Mask, Day(3), Night]),
        "May is not there, and neither is a temporary file"
    );

    transcoder.set_paused(false);
    let status = settled(&transcoder);
    assert_eq!(status.ready, order(3));
    assert_eq!(
        probe.builds(Day(4)),
        2,
        "May started over when the gate opened"
    );
}

#[test]
fn a_month_that_comes_back_in_force_is_not_cancelled() {
    let setup = Setup::new("month_returns");
    let probe = Probe::holding(Phase::Building(Day(1)));
    let transcoder = setup.start(0, &probe);
    probe.reached();
    transcoder.set_month(6);
    transcoder.set_month(1);
    probe.release();
    let status = settled(&transcoder);

    assert_eq!(status.ready, then(&[Mask, Day(0), Night, Day(1)], 1));
    assert_eq!(probe.builds(Day(1)), 1, "February finished as it was");
}

#[test]
fn a_gate_that_opens_again_at_once_cancels_nothing() {
    let setup = Setup::new("gate_flicker");
    let probe = Probe::holding(Phase::Building(Day(4)));
    let transcoder = setup.start(3, &probe);
    probe.reached();
    transcoder.set_paused(true);
    transcoder.set_paused(false);
    probe.release();
    let status = settled(&transcoder);

    assert_eq!(status.ready, order(3));
    assert_eq!(probe.builds(Day(4)), 1, "May was not started over");
}

#[test]
fn a_stop_or_a_drop_at_the_closed_gate_ends_the_worker() {
    let paused = |name: &str| {
        let setup = Setup::new(name);
        let probe = Probe::holding(Phase::Building(Mask));
        let transcoder = setup.start(3, &probe);
        probe.reached();
        transcoder.set_paused(true);
        probe.release();
        transcoder
            .wait_until(WAIT, |s| s.phase == Phase::Paused)
            .expect("the worker stops at the gate");
        (setup, transcoder)
    };

    let (_setup, transcoder) = paused("gate_stop");
    let (done, stopped) = crossbeam_channel::bounded(1);
    std::thread::spawn(move || {
        transcoder.stop();
        let status = settled(&transcoder);
        drop(transcoder);
        let _ = done.send(status);
    });
    let status = stopped
        .recv_timeout(WAIT)
        .expect("a stop settles a worker waiting at the gate, and the drop joins it");
    assert_eq!(status.phase, Phase::Stopped);
    assert_eq!(status.ready, [Mask, Day(3), Night]);

    let (_setup, transcoder) = paused("gate_drop");
    let (done, dropped) = crossbeam_channel::bounded(1);
    std::thread::spawn(move || {
        drop(transcoder);
        let _ = done.send(());
    });
    dropped
        .recv_timeout(WAIT)
        .expect("dropping the handle joins a worker waiting at the gate");
}

#[test]
fn a_pack_that_fails_is_reported_and_the_rest_are_built() {
    let setup = Setup::new("failure");
    let face = setup.textures.day[5][4].clone().expect("June's +Z face");
    let good = fs::read(&face).expect("read the face");
    fs::write(&face, b"not a JPEG XL file").expect("damage the face");

    let probe = Probe::new();
    let transcoder = setup.start(5, &probe);
    let status = settled(&transcoder);
    assert_eq!(status.phase, Phase::Done);
    assert_eq!(status.failed.len(), 1, "{:?}", status.failed);
    assert_eq!(status.failed[0].kind, Day(5));
    assert!(
        status.failed[0].reason.contains("pz.jxl"),
        "{}",
        status.failed[0].reason
    );
    let others: Vec<_> = order(5).into_iter().filter(|&k| k != Day(5)).collect();
    assert_eq!(status.ready, others);
    assert_eq!(probe.builds(Day(5)), 1, "tried once, not in a loop");
    drop(transcoder);

    fs::write(&face, good).expect("repair the face");
    let probe = Probe::new();
    let status = settled(&setup.start(5, &probe));
    let phases: Vec<_> = probe
        .phases()
        .into_iter()
        .filter(|phase| *phase != Phase::Checking)
        .collect();
    assert_eq!(phases, [Phase::Building(Day(5)), Phase::Done]);
    assert_eq!(status.failed, [] as [PackFailure; 0]);
    assert_eq!(status.ready.len(), PACKS);
}

#[test]
fn a_cube_that_is_not_all_there_builds_nothing() {
    let mut setup = Setup::new("incomplete");
    let face = setup.textures.mask[0].clone().expect("the mask's +X face");
    fs::remove_file(face).expect("remove a face");
    setup.textures = CubeTextures::resolve(&setup.dir.join("textures"));

    let transcoder = setup.start(0, &Probe::new());
    let status = settled(&transcoder);
    let Phase::Unavailable(why) = &status.phase else {
        panic!("{status:?}");
    };
    assert!(why.contains("83 of the 84"), "{why}");
    assert!(status.ready.is_empty() && status.failed.is_empty());
    assert_eq!(transcoder.landed(), [] as [PackKind; 0]);
    assert!(!setup.cache().exists(), "nothing was written");
}

#[test]
fn a_stop_mid_build_leaves_no_pack_and_the_next_start_sweeps_a_killed_one() {
    let setup = Setup::new("stop");
    let probe = Probe::holding(Phase::Building(Day(2)));
    let transcoder = setup.start(2, &probe);
    probe.reached();
    transcoder.stop();
    probe.release();
    let status = settled(&transcoder);
    drop(transcoder);
    assert_eq!(status.phase, Phase::Stopped);
    assert_eq!(status.ready, [Mask]);
    assert_eq!(
        setup.files(),
        ["mask.pack"],
        "March is not there, whole or in part"
    );

    // What a process killed while it wrote March leaves behind.
    let orphan =
        sunlit_platform::files::unfinished(&pack_path(&setup.cache(), Day(2)), UNFINISHED_SUFFIX);
    fs::write(&orphan, b"half a pack").expect("write the orphan");
    let status = settled(&setup.start(2, &Probe::new()));
    assert_eq!(status.ready, order(2));
    assert_eq!(setup.files(), file_names(&order(2)), "the orphan is swept");
}

#[test]
fn a_current_pack_has_what_a_killed_build_left_swept_at_the_check() {
    let setup = Setup::new("sweep_current");
    let status = settled(&setup.start(2, &Probe::new()));
    assert_eq!(status.ready.len(), PACKS);
    let orphan =
        sunlit_platform::files::unfinished(&pack_path(&setup.cache(), Day(2)), UNFINISHED_SUFFIX);
    fs::write(&orphan, b"half a pack").expect("write the orphan");

    let probe = Probe::new();
    let status = settled(&setup.start(2, &probe));
    assert_eq!(status.ready.len(), PACKS);
    assert_eq!(probe.builds(Day(2)), 0, "nothing was built");
    assert!(
        !orphan.exists(),
        "the orphan beside a current pack is there"
    );
}

#[test]
fn a_drop_at_any_point_of_a_build_leaves_whole_packs_or_none() {
    for round in 0..3 {
        let setup = Setup::new(&format!("drop_{round}"));
        let transcoder = setup.start(0, &Probe::new());
        transcoder
            .wait_until(WAIT, |s| s.is_ready(Mask))
            .expect("the mask is built first");
        drop(transcoder);

        for name in setup.files() {
            let kind = PackKind::all()
                .find(|kind| kind.file_name() == name)
                .unwrap_or_else(|| panic!("{name} is not a pack"));
            let key = expected_key(kind, &setup.textures, &FIXTURE).expect("a key");
            let pack = Pack::open(&pack_path(&setup.cache(), kind)).expect("a whole pack");
            assert_eq!(pack.key(), key, "{name}");
        }
    }
}

/// A held gate keeps each build named in the status and unstarted until
/// it lets that build through, and a drop at a held gate ends the worker.
#[test]
fn a_held_build_gate_names_each_build_and_lets_through_what_it_is_told() {
    let setup = Setup::new("build_gate");
    let gate = BuildGate::default();
    gate.hold();
    let probe = Probe::new();
    let transcoder = Transcoder::start(TranscoderConfig {
        geometry: FIXTURE,
        threads: 2,
        notify: probe.notify(),
        gate: gate.clone(),
        ..TranscoderConfig::new(setup.cache(), setup.textures.clone(), 4)
    });
    let held = |kind| {
        let status = transcoder
            .wait_until(WAIT, |s| s.phase == Phase::Building(kind))
            .unwrap_or_else(|| panic!("{kind:?} was never named"));
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(transcoder.status(), status, "{kind:?} stays held");
        assert!(!pack_path(&setup.cache(), kind).exists(), "{kind:?}");
    };
    held(Mask);
    gate.allow(1);
    held(Day(4));
    assert_eq!(transcoder.status().ready, [Mask]);
    gate.allow(2);
    held(Day(5));
    assert_eq!(transcoder.status().ready, [Mask, Day(4), Night]);

    let dropped = Instant::now();
    drop(transcoder);
    assert!(dropped.elapsed() < Duration::from_secs(5), "{dropped:?}");
    assert!(!pack_path(&setup.cache(), Day(5)).exists());

    let transcoder = Transcoder::start(TranscoderConfig {
        geometry: FIXTURE,
        threads: 2,
        gate: gate.clone(),
        ..TranscoderConfig::new(setup.cache(), setup.textures.clone(), 4)
    });
    gate.open();
    let done = transcoder
        .wait_until(WAIT, TranscodeStatus::is_settled)
        .expect("an open gate lets the rest through");
    assert_eq!((done.phase, done.ready.len()), (Phase::Done, PACKS));
}

#[test]
fn the_pool_runs_below_normal_priority() {
    let pool = pool(3).expect("a pool");
    for lowered in pool.broadcast(|_| thread_priority::lowered()) {
        assert!(
            lowered.is_none_or(|o| o == std::cmp::Ordering::Equal),
            "{lowered:?}"
        );
    }
}
