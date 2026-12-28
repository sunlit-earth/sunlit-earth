//! The worker that builds the tile packs in the background.
//!
//! A [`Transcoder`] owns one thread and one rayon pool of its own, both at
//! below-normal priority, and runs [`ensure_pack`] over every [`PackKind`], one
//! pack at a time:
//!
//! 1. It first opens every pack on disk and compares its key, which takes tens
//!    of milliseconds for all fourteen; each current pack is ready at once.
//! 2. It then builds the rest in rank order: the packs the first frame needs,
//!    which are the mask, the month in force and the night, and after them the
//!    other eleven months nearest that month first, the next month before the
//!    previous one.
//!
//! The month in force can change while it works. The queue follows it, and the
//! pack in progress is cancelled and put back only when it is a day pack other
//! than the new month in force and the new month's pack still waits to be
//! built. The mask, the night and the month in force are never cancelled for a
//! change of month.
//!
//! The pause gate is for the engine: while it is closed only the first-frame
//! packs start, and a build of any other pack in progress is cancelled at the
//! next point [`ensure_pack`] looks at its flag (between two face decodes or
//! two batches of 64 tiles) and starts over when the gate opens, since a
//! paused build would hold its decoded faces for as long as the gate stays
//! shut. Closing it costs that pack's progress, so it is meant for
//! spans of busy time rather than single frames.
//!
//! A pack that fails is reported with its reason and the others go on; it is
//! tried again on the next start, never in a loop. A textures directory that
//! does not hold the whole cube, such as a checkout without the Git LFS
//! objects, builds nothing at all. Dropping the handle cancels the pack in
//! progress and joins the thread; a pack is written under a temporary name and
//! renamed into place, so a cancel or a killed process leaves the previous pack
//! or none, a failed or panicking build removes its temporary file, and the
//! next start sweeps what a killed one left, whether or not that pack needs a
//! build.

use std::num::NonZeroUsize;
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded};
use tracing::{error, info, warn};

use super::build::UNFINISHED_SUFFIX;
use super::{BuildError, Ensured, GEOMETRY, Geometry, Pack, PackKind, ensure_pack, expected_key};
use crate::assets::cube_layout::{CubeTextures, MONTHS};
use crate::thread_priority;

/// Every pack there is: the twelve months, the night and the mask.
pub const PACKS: usize = MONTHS + 2;

/// The packs ranked below this are the ones the first frame needs.
const FIRST_FRAME: usize = 3;

/// Called on the worker thread after every change of the status, with the new
/// status, and never under the transcoder's lock. It should return promptly:
/// the worker waits for it.
///
/// It must never block on the thread that holds the [`Transcoder`], since
/// dropping the handle joins the worker and a callback waiting for the dropping
/// thread would never return; a wake-up that cannot block, such as a send on an
/// unbounded channel or a `try_send`, is what it is for. It must not panic
/// either: a panic there ends the worker outside the guard around a build, and
/// the phase it leaves behind never settles.
pub type TranscodeNotify = Arc<dyn Fn(&TranscodeStatus) + Send + Sync>;

/// What the worker is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    /// Opening the packs on disk to find the current ones.
    Checking,
    /// Building a pack that was missing, stale or unreadable.
    Building(PackKind),
    /// Waiting at the closed pause gate with only the rest of the year left.
    Paused,
    /// Every pack is ready or has failed, and the worker has finished.
    Done,
    /// The handle was stopped or dropped before every pack was ready or had
    /// failed.
    Stopped,
    /// The textures directory does not hold every cube face, so there is no
    /// cube to build from and nothing is built.
    Unavailable(String),
}

/// A pack whose build failed in this run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackFailure {
    pub kind: PackKind,
    pub reason: String,
}

/// The latest word from the worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscodeStatus {
    pub phase: Phase,
    /// The packs that can be read, in the order they became so.
    pub ready: Vec<PackKind>,
    pub failed: Vec<PackFailure>,
}

impl TranscodeStatus {
    #[must_use]
    pub fn is_ready(&self, kind: PackKind) -> bool {
        self.ready.contains(&kind)
    }

    /// Whether the worker has nothing more to do in this run.
    #[must_use]
    pub fn is_settled(&self) -> bool {
        matches!(
            self.phase,
            Phase::Done | Phase::Stopped | Phase::Unavailable(_)
        )
    }
}

/// How many threads the pool gets unless told otherwise: the cores less two,
/// which leaves the engine and the UI theirs, and at most four, where a month
/// takes 3.7 s against 9.9 s on one thread and the decode stops gaining
/// (research section 21).
#[must_use]
pub fn default_threads() -> usize {
    let cores = std::thread::available_parallelism().map_or(1, NonZeroUsize::get);
    cores.saturating_sub(2).clamp(1, 4)
}

/// Holds the transcoder at the start of each build, with the pack named in
/// its status, until the gate lets that build through.
///
/// Open unless someone holds it, and the app never does: an engine test holds
/// it to see each pack of a first run named while it builds, which a fixture
/// pack built in milliseconds would not leave time for. A build that waits
/// gives way to whatever would cancel it once it runs.
#[derive(Clone, Default)]
pub struct BuildGate(Arc<(Mutex<Option<usize>>, Condvar)>);

impl BuildGate {
    /// Hold every build that has not started.
    pub fn hold(&self) {
        *self.lock() = Some(0);
    }

    /// Let `builds` more builds through a held gate.
    pub fn allow(&self, builds: usize) {
        let mut permits = self.lock();
        if let Some(left) = permits.as_mut() {
            *left += builds;
        }
        drop(permits);
        self.0.1.notify_all();
    }

    /// Let every build through.
    pub fn open(&self) {
        *self.lock() = None;
        self.0.1.notify_all();
    }

    fn lock(&self) -> MutexGuard<'_, Option<usize>> {
        self.0
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Wait until a build may start. Returns `false` when `cancelled` says
    /// the build is to give way first.
    fn pass(&self, cancelled: impl Fn() -> bool) -> bool {
        let mut permits = self.lock();
        loop {
            match permits.as_mut() {
                None => return true,
                Some(left) if *left > 0 => {
                    *left -= 1;
                    return true;
                }
                Some(_) if cancelled() => return false,
                Some(_) => {
                    permits = self
                        .0
                        .1
                        .wait_timeout(permits, Duration::from_millis(10))
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .0;
                }
            }
        }
    }
}

/// What a [`Transcoder`] builds from, and where.
pub struct TranscoderConfig {
    /// The app's cache directory; the packs go under its `tile_cache`.
    pub cache_dir: PathBuf,
    pub textures: CubeTextures,
    pub geometry: Geometry,
    /// The month in force, January 0.
    pub month: usize,
    /// The size of the pool the packs are built on.
    pub threads: usize,
    pub notify: TranscodeNotify,
    pub gate: BuildGate,
}

impl TranscoderConfig {
    /// The shipped geometry, [`default_threads`], nobody to notify and an
    /// open gate.
    #[must_use]
    pub fn new(cache_dir: PathBuf, textures: CubeTextures, month: usize) -> Self {
        Self {
            cache_dir,
            textures,
            geometry: GEOMETRY,
            month,
            threads: default_threads(),
            notify: Arc::new(|_| {}),
            gate: BuildGate::default(),
        }
    }
}

/// Where `kind` stands in the build order while `month` is in force, 0 first.
fn rank(kind: PackKind, month: usize) -> usize {
    match kind {
        PackKind::Mask => 0,
        PackKind::Day(m) if m == month => 1,
        PackKind::Night => 2,
        PackKind::Day(m) => {
            let ahead = (m + MONTHS - month) % MONTHS;
            let behind = MONTHS - ahead;
            FIRST_FRAME - 1 + 2 * ahead.min(behind) - usize::from(ahead <= behind)
        }
    }
}

/// Whether `kind` waits at the closed pause gate while `month` is in force.
fn gated(kind: PackKind, month: usize) -> bool {
    rank(kind, month) >= FIRST_FRAME
}

struct State {
    status: TranscodeStatus,
    month: usize,
    paused: bool,
    stopping: bool,
    /// The packs not yet ready, failed or in progress.
    waiting: Vec<PackKind>,
}

impl State {
    fn next(&self) -> Option<PackKind> {
        self.waiting
            .iter()
            .copied()
            .min_by_key(|&kind| rank(kind, self.month))
    }

    /// Whether the build in progress should give way to what just changed.
    fn should_cancel(&self) -> bool {
        let Phase::Building(kind) = self.status.phase else {
            return false;
        };
        let preempted = matches!(kind, PackKind::Day(m) if m != self.month)
            && self.waiting.contains(&PackKind::Day(self.month));
        self.stopping || preempted || (self.paused && gated(kind, self.month))
    }
}

struct Shared {
    state: Mutex<State>,
    /// Signalled on every change of the state, by either side.
    changed: Condvar,
    /// Handed to [`ensure_pack`]; raised to cancel the build in progress, and
    /// lowered under the lock when the next one starts, or when the reason to
    /// cancel has gone before the build saw it.
    cancel: AtomicBool,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .expect("the transcoder's lock is poisoned")
    }

    /// Change the controls under the lock, cancelling the build in progress
    /// when it should give way.
    fn control(&self, change: impl FnOnce(&mut State)) {
        let mut state = self.lock();
        change(&mut state);
        if state.should_cancel() {
            self.cancel.store(true, Ordering::Relaxed);
        } else if !state.stopping {
            self.cancel.store(false, Ordering::Relaxed);
        }
        self.changed.notify_all();
    }
}

/// The handle to the worker. Dropping it cancels the pack in progress and
/// joins the thread.
pub struct Transcoder {
    shared: Arc<Shared>,
    /// Each pack that became ready, once, in the order it did. Bounded at the
    /// number of packs, since a pack is ready at most once per start, so the
    /// worker's send never finds it full whenever its consumer, the holder of
    /// this handle, drains it.
    landed: Receiver<PackKind>,
    thread: Option<JoinHandle<()>>,
}

impl Transcoder {
    /// Start the worker. It checks and builds on its own thread and returns
    /// at once.
    ///
    /// # Panics
    ///
    /// When `config.month` is not a month, or the thread cannot be spawned.
    #[must_use]
    pub fn start(config: TranscoderConfig) -> Self {
        assert!(
            config.month < MONTHS,
            "month {} is not a month",
            config.month
        );
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                status: TranscodeStatus {
                    phase: Phase::Checking,
                    ready: Vec::new(),
                    failed: Vec::new(),
                },
                month: config.month,
                paused: false,
                stopping: false,
                waiting: PackKind::all().collect(),
            }),
            changed: Condvar::new(),
            cancel: AtomicBool::new(false),
        });
        let (tx, landed) = bounded(PACKS);
        let worker = Worker {
            shared: Arc::clone(&shared),
            landed: tx,
            config,
        };
        let thread = std::thread::Builder::new()
            .name("sunlit-transcoder".into())
            .spawn(move || worker.run())
            .expect("failed to spawn the transcoder thread");
        Self {
            shared,
            landed,
            thread: Some(thread),
        }
    }

    #[must_use]
    pub fn status(&self) -> TranscodeStatus {
        self.shared.lock().status.clone()
    }

    /// The packs that became ready since the last call, in the order they did.
    #[must_use]
    pub fn landed(&self) -> Vec<PackKind> {
        self.landed.try_iter().collect()
    }

    /// Make `month` the month in force, January 0.
    ///
    /// # Panics
    ///
    /// When `month` is not a month.
    pub fn set_month(&self, month: usize) {
        assert!(month < MONTHS, "month {month} is not a month");
        self.shared.control(|state| state.month = month);
    }

    /// Close or open the pause gate.
    pub fn set_paused(&self, paused: bool) {
        self.shared.control(|state| state.paused = paused);
    }

    /// Ask the worker to stop, cancelling the pack in progress, without
    /// waiting for it; dropping the handle waits.
    pub fn stop(&self) {
        self.shared.control(|state| state.stopping = true);
    }

    /// Block until the status satisfies `until`, or `timeout` passes, and
    /// return the status that did, or `None` on the timeout. For a caller with
    /// nothing else to do, such as a one-shot render.
    pub fn wait_until(
        &self,
        timeout: Duration,
        mut until: impl FnMut(&TranscodeStatus) -> bool,
    ) -> Option<TranscodeStatus> {
        let state = self.shared.lock();
        let (state, waited) = self
            .shared
            .changed
            .wait_timeout_while(state, timeout, |state| !until(&state.status))
            .expect("the transcoder's lock is poisoned");
        (!waited.timed_out()).then(|| state.status.clone())
    }
}

impl Drop for Transcoder {
    fn drop(&mut self) {
        self.stop();
        if let Some(thread) = self.thread.take()
            && let Err(payload) = thread.join()
        {
            error!(reason = %panic_reason(&*payload), "the transcoder thread panicked");
        }
    }
}

fn panic_reason(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic payload".to_owned())
}

/// The pool the packs are built on, its threads below normal priority as the
/// worker's is.
fn pool(threads: usize) -> Result<rayon::ThreadPool, rayon::ThreadPoolBuildError> {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads.max(1))
        .thread_name(|i| format!("sunlit-transcoder-{i}"))
        .start_handler(|_| thread_priority::lower_current_thread("transcoder pool"))
        .build()
}

struct Worker {
    shared: Arc<Shared>,
    landed: Sender<PackKind>,
    config: TranscoderConfig,
}

impl Worker {
    fn run(self) {
        thread_priority::lower_current_thread("transcoder");
        let started = Instant::now();
        let textures = &self.config.textures;
        if !textures.is_complete() {
            let why = format!(
                "{} of the {} cube texture files are present",
                textures.found(),
                CubeTextures::total()
            );
            info!(reason = %why, "no tile packs: the cube is not available");
            let mut state = self.shared.lock();
            state.waiting.clear();
            state.status.phase = Phase::Unavailable(why);
            drop(self.publish(state));
            return;
        }
        let pool = match pool(self.config.threads) {
            Ok(pool) => pool,
            Err(e) => {
                warn!(error = %e, "no tile packs: the transcoder's pool could not be built");
                let mut state = self.shared.lock();
                let reason = format!("the transcoder's pool could not be built: {e}");
                let failed: Vec<_> = state
                    .waiting
                    .drain(..)
                    .map(|kind| PackFailure {
                        kind,
                        reason: reason.clone(),
                    })
                    .collect();
                state.status.failed = failed;
                state.status.phase = Phase::Done;
                drop(self.publish(state));
                return;
            }
        };
        info!(
            threads = pool.current_num_threads(),
            month = self.config.month,
            "the transcoder is checking the tile packs"
        );

        self.check_all();
        let state = self.build_all(&pool);
        info!(
            ready = state.status.ready.len(),
            failed = state.status.failed.len(),
            phase = ?state.status.phase,
            secs = format_args!("{:.2}", started.elapsed().as_secs_f64()),
            "the transcoder has finished"
        );
    }

    /// Wake the waiters and tell the notify callback, outside the lock, and
    /// take the lock back.
    fn publish<'a>(&'a self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        let status = state.status.clone();
        self.shared.changed.notify_all();
        drop(state);
        (self.config.notify)(&status);
        self.shared.lock()
    }

    fn land(&self, state: &mut State, kind: PackKind) {
        state.waiting.retain(|&k| k != kind);
        state.status.ready.push(kind);
        if let Err(e) = self.landed.try_send(kind) {
            warn!(?kind, error = %e, "a landed pack could not be announced");
        }
    }

    fn is_current(&self, kind: PackKind) -> bool {
        let TranscoderConfig {
            cache_dir,
            textures,
            geometry,
            ..
        } = &self.config;
        expected_key(kind, textures, geometry).is_ok_and(|key| {
            Pack::open(&super::pack_path(cache_dir, kind)).is_ok_and(|pack| pack.key() == key)
        })
    }

    fn check_all(&self) {
        let mut order: Vec<_> = PackKind::all().collect();
        let month = self.shared.lock().month;
        order.sort_by_key(|&kind| rank(kind, month));
        for kind in order {
            if self.shared.lock().stopping {
                return;
            }
            if self.is_current(kind) {
                sunlit_platform::files::sweep_unfinished(
                    &super::pack_path(&self.config.cache_dir, kind),
                    UNFINISHED_SUFFIX,
                );
                let mut state = self.shared.lock();
                self.land(&mut state, kind);
                drop(self.publish(state));
            }
        }
    }

    fn build_all(&self, pool: &rayon::ThreadPool) -> MutexGuard<'_, State> {
        let mut state = self.shared.lock();
        loop {
            let next = state.next();
            let phase = match next {
                None => Phase::Done,
                _ if state.stopping => Phase::Stopped,
                Some(kind) if state.paused && gated(kind, state.month) => Phase::Paused,
                Some(kind) => Phase::Building(kind),
            };
            let settled = matches!(phase, Phase::Stopped | Phase::Done);
            if phase == Phase::Paused && state.status.phase == Phase::Paused {
                state = self
                    .shared
                    .changed
                    .wait(state)
                    .expect("the transcoder's lock is poisoned");
                continue;
            }
            if let Phase::Building(kind) = phase {
                state.waiting.retain(|&k| k != kind);
                self.shared.cancel.store(false, Ordering::Relaxed);
            }
            state.status.phase = phase.clone();
            state = self.publish(state);
            if settled {
                return state;
            }
            let Phase::Building(kind) = phase else {
                continue;
            };
            drop(state);
            let result = self.build(pool, kind);
            state = self.shared.lock();
            match result {
                Ok(_) => self.land(&mut state, kind),
                Err(BuildError::Cancelled) => {
                    if !state.stopping {
                        info!(?kind, "a tile pack gave way and waits its turn again");
                    }
                    state.waiting.push(kind);
                }
                Err(e) => {
                    warn!(?kind, error = %e, "a tile pack could not be built");
                    state.status.failed.push(PackFailure {
                        kind,
                        reason: e.to_string(),
                    });
                }
            }
        }
    }

    /// Build one pack on the pool, a panic in the decoder or the encoder
    /// failing that pack alone.
    fn build(&self, pool: &rayon::ThreadPool, kind: PackKind) -> Result<Ensured, BuildError> {
        let TranscoderConfig {
            cache_dir,
            textures,
            geometry,
            ..
        } = &self.config;
        let cancel = &self.shared.cancel;
        if !self.config.gate.pass(|| cancel.load(Ordering::Relaxed)) {
            return Err(BuildError::Cancelled);
        }
        let run = || pool.install(|| ensure_pack(cache_dir, kind, textures, geometry, cancel));
        panic::catch_unwind(AssertUnwindSafe(run)).unwrap_or_else(|payload| {
            Err(BuildError::Failed(format!(
                "the build panicked: {}",
                panic_reason(&*payload)
            )))
        })
    }
}

#[cfg(test)]
mod tests;
