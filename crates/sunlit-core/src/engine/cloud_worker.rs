//! The thread that fetches and decodes the cloud texture, and the handle the
//! engine holds it by.
//!
//! It never touches the GPU. Everything here is network and JPEG work parked in
//! the mailbox for the engine loop to upload on its own schedule, which is what
//! keeps a slow fetch off the render path.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::{Sender, bounded};
use tracing::{debug, info, warn};

use super::schedule::Schedule;
use crate::assets::cloud_fetcher::{CloudSlots, CloudUpdater, PollOutcome, RetryBackoff};
use crate::assets::cloud_source::CloudSource;
use crate::assets::mailbox::TextureMailbox;

/// The cloud fetch thread and the flag that keeps requests from piling up.
pub(super) struct CloudWorker {
    tx: Sender<()>,
    busy: Arc<AtomicBool>,
    /// The texture resolution the worker should be fetching the variant of.
    ///
    /// Read by the worker before every poll rather than sent as a message, so a
    /// switch that lands while a fetch is in flight takes effect on the next
    /// attempt instead of queueing behind one that may be minutes from
    /// finishing.
    target: Arc<AtomicU32>,
    schedule: Schedule,
    /// A poll came due but could not be asked for yet, because the worker was
    /// busy, a retry was pending or the layer was off. Kept separate from the
    /// schedule so that waiting for its turn does not drag the deadline
    /// backwards and forwards on every tick.
    pub(super) owed: bool,
    /// What the worker's first attempt came to, a [`FirstAnswer`] as its
    /// discriminant. Written once by the worker and read by the engine's tick.
    answer: Arc<AtomicU8>,
    /// Whether the cloud layer is switched on, which the engine writes on
    /// every tick and the worker reads before every attempt.
    enabled: Arc<AtomicBool>,
    /// The worker ended a request without finishing it because the layer was
    /// switched off. The engine takes it and owes the poll again.
    abandoned: Arc<AtomicBool>,
    /// The delay before the next attempt, left by a failed one for the engine's
    /// tick to take, since the engine has the clock the delay is counted on.
    failed: Arc<Mutex<Option<Duration>>>,
    /// When a failed poll is tried again. A poll that falls due before then
    /// stays owed until the retry has succeeded.
    retry_at: Option<Duration>,
    _thread: JoinHandle<()>,
}

/// What the worker's first attempt came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum FirstAnswer {
    /// No attempt has finished yet.
    Pending,
    /// A map is on its way to the mailbox, from the cache or the network.
    Posted,
    /// There was no cached map and the poll failed, so nothing is coming until
    /// a retry succeeds.
    Unavailable,
}

impl FirstAnswer {
    fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::Posted,
            2 => Self::Unavailable,
            _ => Self::Pending,
        }
    }
}

impl CloudWorker {
    /// What the worker's first attempt came to, so far.
    pub(super) fn first_answer(&self) -> FirstAnswer {
        FirstAnswer::from_u8(self.answer.load(Ordering::SeqCst))
    }

    /// Point the worker at a different texture resolution's cloud variant.
    ///
    /// Returns whether that changed anything, so the caller can decide whether
    /// a poll is worth asking for.
    pub(super) fn retarget(&self, resolution: u32) -> bool {
        self.target.swap(resolution, Ordering::SeqCst) != resolution
    }

    /// Ask the worker for whatever is due at `now`: the poll of the schedule,
    /// one still owed, or the retry of one that failed. `enabled` is whether
    /// the cloud layer is switched on. While it is off nothing is asked for,
    /// and what was due, a pending retry included, stays owed until it is on.
    pub(super) fn tick(&mut self, now: Duration, enabled: bool) {
        self.enabled.store(enabled, Ordering::SeqCst);
        if self.schedule.due(now) {
            self.owed = true;
        }
        // Read before the two reports below: the worker writes them before it
        // stops being busy, so an idle worker's are all in.
        let idle = !self.busy.load(Ordering::SeqCst);
        if self.abandoned.swap(false, Ordering::SeqCst) {
            self.owed = true;
        }
        let failed = self
            .failed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(delay) = failed {
            self.retry_at = Some(now + delay);
        }
        if !enabled {
            self.owed |= self.retry_at.take().is_some();
            return;
        }
        if !idle {
            return;
        }
        match self.retry_at {
            Some(at) if now < at => {}
            Some(_) => {
                if self.request() {
                    self.retry_at = None;
                }
            }
            None => {
                if self.owed && self.request() {
                    self.owed = false;
                }
            }
        }
    }

    /// Ask the worker for one poll. Returns `false` when the worker is still
    /// busy with the previous one, so the caller can retry soon.
    fn request(&self) -> bool {
        if self.busy.swap(true, Ordering::SeqCst) {
            return false;
        }
        if self.tx.send(()).is_err() {
            self.busy.store(false, Ordering::SeqCst);
            return false;
        }
        true
    }
}

/// Spawn the thread that does cloud network I/O and JPEG decoding.
///
/// It never touches the GPU: it parks decoded frames in the mailbox and pokes
/// the engine, which uploads them on its own schedule.
#[expect(
    clippy::too_many_arguments,
    reason = "the worker's whole configuration, handed over once at spawn"
)]
pub(super) fn spawn_cloud_worker(
    source: Arc<dyn CloudSource>,
    mailbox: TextureMailbox,
    notify: crate::assets::cloud_fetcher::NotifyFn,
    cache_dir: Option<PathBuf>,
    interval: Duration,
    now: Duration,
    texture_resolution: u32,
    slots: CloudSlots,
    enabled: bool,
) -> CloudWorker {
    info!(source = %source.describe(), poll_secs = interval.as_secs(), "cloud source configured");

    let (tx, rx) = bounded::<()>(1);
    let busy = Arc::new(AtomicBool::new(false));
    let worker_busy = Arc::clone(&busy);
    let target = Arc::new(AtomicU32::new(texture_resolution));
    let worker_target = Arc::clone(&target);
    let answer = Arc::new(AtomicU8::new(FirstAnswer::Pending as u8));
    let worker_answer = Arc::clone(&answer);
    let enabled = Arc::new(AtomicBool::new(enabled));
    let worker_enabled = Arc::clone(&enabled);
    let abandoned = Arc::new(AtomicBool::new(false));
    let worker_abandoned = Arc::clone(&abandoned);
    let failed = Arc::new(Mutex::new(None));
    let worker_failed = Arc::clone(&failed);

    let thread = std::thread::Builder::new()
        .name("sunlit-cloud".into())
        .spawn(move || {
            let mut updater = CloudUpdater::new(
                source,
                mailbox,
                notify,
                slots,
                cache_dir,
                texture_resolution,
            );
            updater.set_gate(Arc::clone(&worker_enabled));
            let mut backoff = RetryBackoff::new();
            let mut first = true;
            let give_up = || {
                info!("the cloud layer is switched off, the poll waits until it is on again");
                worker_abandoned.store(true, Ordering::SeqCst);
            };
            while rx.recv().is_ok() {
                if !worker_enabled.load(Ordering::SeqCst) {
                    give_up();
                    worker_busy.store(false, Ordering::SeqCst);
                    continue;
                }
                // Show whatever is on disk before touching the network, on the
                // first request rather than at spawn, so a session that starts
                // with the layer switched off decodes nothing until it is on.
                // A resolution switched before then posts its own entry.
                if std::mem::take(&mut first)
                    && !updater.set_resolution(worker_target.load(Ordering::SeqCst))
                {
                    updater.post_cached();
                }
                updater.set_resolution(worker_target.load(Ordering::SeqCst));
                let outcome = updater.poll_once();
                match outcome {
                    PollOutcome::Updated => {
                        debug!("cloud frame updated");
                        backoff.reset();
                    }
                    PollOutcome::Unchanged => backoff.reset(),
                    PollOutcome::Abandoned => give_up(),
                    // Retried with exponential backoff rather than at the next
                    // poll interval, which in production is an hour: a
                    // thirty-second outage should not cost an hour of stale
                    // clouds.
                    PollOutcome::Failed => {
                        let delay = backoff.fail();
                        warn!(
                            retry_delay_secs = delay.as_secs(),
                            "cloud poll failed, retrying"
                        );
                        *worker_failed.lock().unwrap_or_else(PoisonError::into_inner) = Some(delay);
                    }
                }
                // After the delay, so that a tick that sees the answer has the
                // failure as well.
                record_first_answer(&worker_answer, outcome, updater.has_posted());
                worker_busy.store(false, Ordering::SeqCst);
            }
        })
        .expect("failed to spawn cloud worker thread");

    CloudWorker {
        tx,
        busy,
        target,
        // Poll immediately on the first tick, then on the configured interval.
        schedule: Schedule {
            interval,
            next: now,
        },
        owed: false,
        answer,
        enabled,
        abandoned,
        failed,
        retry_at: None,
        _thread: thread,
    }
}

/// Record what the worker's first finished attempt came to, once: a map on its
/// way if one has been posted, and nothing to show otherwise. A download
/// dropped because the layer went off is no answer.
fn record_first_answer(answer: &AtomicU8, outcome: PollOutcome, posted: bool) {
    if outcome == PollOutcome::Abandoned
        || answer.load(Ordering::SeqCst) != FirstAnswer::Pending as u8
    {
        return;
    }
    let first = if posted {
        FirstAnswer::Posted
    } else {
        FirstAnswer::Unavailable
    };
    answer.store(first as u8, Ordering::SeqCst);
}
