//! When a check is due, and what one does.
//!
//! The checker owns the kept state and answers to the update thread's loop,
//! which wakes it on every request and at least every [`WAKE_INTERVAL`]. It
//! asks the injected [`Clock`] what is due and never sleeps on wall time, so a
//! test walks days of schedule with a [`MockClock`](crate::engine::clock::MockClock)
//! and a scripted source.

use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::Receiver;
use semver::Version;
use tracing::{info, warn};

use super::feed::{self, Feed, Offer, Verdict};
use super::source::{Fetched, UpdateSource};
use super::state::{Store, UpdateState};
use crate::engine::clock::Clock;

/// How old the last successful check may get before the next one.
pub const CHECK_INTERVAL: Duration = Duration::from_hours(24);
/// How long after the start the first check waits, so it never competes with
/// the first frame.
pub const STARTUP_DELAY: Duration = Duration::from_secs(30);
/// How long after a failed scheduled check the next attempt waits.
pub const RETRY_DELAY: Duration = Duration::from_hours(1);
/// The longest the thread waits for a request before asking whether a check is
/// due.
pub const WAKE_INTERVAL: Duration = Duration::from_mins(1);

const DEFAULT_UPDATE_URL: &str = "https://sunlit.earth/releases/v1.json";
/// Environment variable replacing the release file's URL.
const ENV_UPDATE_URL: &str = "SUNLIT_EARTH_UPDATE_URL";
/// Environment variable whose presence turns scheduled checks off.
const ENV_NO_UPDATE_CHECK: &str = "SUNLIT_EARTH_NO_UPDATE_CHECK";

fn resolve_update_url(raw: Option<&str>) -> String {
    raw.unwrap_or(DEFAULT_UPDATE_URL).to_owned()
}

/// The release file's URL, honoring `SUNLIT_EARTH_UPDATE_URL`.
pub fn update_url() -> String {
    resolve_update_url(crate::env_override(ENV_UPDATE_URL).as_deref())
}

fn resolve_scheduled(enabled: bool, suppressed: bool) -> bool {
    enabled && !suppressed
}

/// Whether checks run on a schedule: `enabled` from the config, unless
/// `SUNLIT_EARTH_NO_UPDATE_CHECK` is set to anything at all.
pub fn scheduled_checks(enabled: bool) -> bool {
    resolve_scheduled(enabled, std::env::var_os(ENV_NO_UPDATE_CHECK).is_some())
}

/// The version this build was compiled as.
pub fn current_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("the workspace version is SemVer")
}

/// What the app asks of the update thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// Check now, whatever the schedule says, and report the outcome even when
    /// it is a failure.
    CheckNow,
    /// Stop showing the banner for this version.
    Dismiss(String),
}

/// What the last check, or the kept file, says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateStatus {
    UpToDate,
    Available(Offer),
    /// Only ever reported for a check somebody asked for.
    Failed(String),
}

/// One report from the update thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateEvent {
    pub status: UpdateStatus,
    /// Whether this answers a [`Request::CheckNow`].
    pub manual: bool,
    pub dismissed_version: Option<String>,
}

/// A callback taking every report, run on the update thread.
pub type EventSink = Box<dyn Fn(UpdateEvent) + Send>;

pub struct Checker {
    clock: Arc<dyn Clock>,
    source: Box<dyn UpdateSource>,
    store: Store,
    current: Version,
    scheduled: bool,
    state: UpdateState,
    /// When the next scheduled attempt may run after a failure, on the clock's
    /// elapsed time. Not kept: a restart starts the schedule over.
    retry_at: Option<Duration>,
    emit: EventSink,
}

impl Checker {
    /// Read the kept state. Reports nothing until [`Self::start`].
    pub fn new(
        clock: Arc<dyn Clock>,
        source: Box<dyn UpdateSource>,
        store: Store,
        current: Version,
        scheduled: bool,
        emit: EventSink,
    ) -> Self {
        let (state, _) = store.load();
        Self {
            clock,
            source,
            store,
            current,
            scheduled,
            state,
            retry_at: None,
            emit,
        }
    }

    /// Report what the kept file says, before any request, so a known update
    /// shows the moment the app is up. Says nothing when nothing is kept.
    pub fn start(&self) {
        if let Some(kept) = self.store.load_feed() {
            self.report(Ok(&kept), false);
        }
    }

    /// How long the thread may wait for a request before calling [`Self::tick`].
    pub fn wait(&self) -> Duration {
        let now = self.clock.elapsed();
        [Some(STARTUP_DELAY), self.retry_at]
            .into_iter()
            .flatten()
            .filter_map(|at| at.checked_sub(now).filter(|left| !left.is_zero()))
            .fold(WAKE_INTERVAL, Duration::min)
    }

    /// Whether a scheduled check is due now.
    pub fn due(&self) -> bool {
        let now = self.clock.elapsed();
        if !self.scheduled || now < STARTUP_DELAY {
            return false;
        }
        if self.retry_at.is_some_and(|at| now < at) {
            return false;
        }
        let Some(last) = self.state.last_checked_at() else {
            return true;
        };
        let wall = self.clock.now_utc();
        last > wall || wall - last >= CHECK_INTERVAL
    }

    /// Run a scheduled check if one is due.
    pub fn tick(&mut self, pending: &Receiver<Request>) {
        if self.due() {
            self.check(false, pending);
        }
    }

    pub fn handle(&mut self, request: Request, pending: &Receiver<Request>) {
        match request {
            Request::CheckNow => self.check(true, pending),
            Request::Dismiss(version) => {
                self.state.dismissed_version = Some(version);
                self.store.save_state(&self.state);
            }
        }
    }

    /// One check, reported when it succeeds or when it was asked for.
    ///
    /// Requests that arrived while the request was out are taken here: a
    /// `CheckNow` among them is answered by this check, which is as fresh as
    /// one made after it would be.
    fn check(&mut self, manual: bool, pending: &Receiver<Request>) {
        let result = self.fetch();
        let mut manual = manual;
        for request in pending.try_iter() {
            if request == Request::CheckNow {
                manual = true;
            } else {
                self.handle(request, pending);
            }
        }
        match &result {
            Ok(_) => {
                self.retry_at = None;
                info!(manual, "checked for updates");
            }
            Err(reason) => {
                self.retry_at = Some(self.clock.elapsed() + RETRY_DELAY);
                warn!(manual, reason, "the update check failed");
            }
        }
        if result.is_ok() || manual {
            self.report(result.as_ref(), manual);
        }
    }

    fn fetch(&mut self) -> Result<Feed, String> {
        let feed = match self.source.fetch(self.state.etag.as_deref())? {
            Fetched::Unchanged => {
                let Some(kept) = self.store.load_feed() else {
                    self.state.etag = None;
                    self.store.save_state(&self.state);
                    return Err("the server said nothing changed, and nothing is kept".to_owned());
                };
                kept
            }
            Fetched::Body { bytes, etag } => {
                let feed = feed::parse(&bytes)?;
                self.state.etag = if self.store.save_feed(&bytes) {
                    etag
                } else {
                    None
                };
                feed
            }
        };
        self.state.set_last_checked(self.clock.now_utc());
        self.store.save_state(&self.state);
        Ok(feed)
    }

    fn report(&self, result: Result<&Feed, &String>, manual: bool) {
        let status = match result {
            Ok(feed) => match feed.verdict(&self.current) {
                Verdict::UpToDate => UpdateStatus::UpToDate,
                Verdict::Available(offer) => UpdateStatus::Available(offer),
            },
            Err(reason) => UpdateStatus::Failed(reason.clone()),
        };
        (self.emit)(UpdateEvent {
            status,
            manual,
            dismissed_version: self.state.dismissed_version.clone(),
        });
    }
}

#[cfg(test)]
mod tests;
