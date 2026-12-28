//! The wallpaper updates nobody asked for one by one: the auto-refresh, the
//! cover that holds it, and the hold they wait behind.

use std::time::Duration;

use tracing::{debug, info};

use super::cover::Automatic;
use super::schedule::Schedule;
use super::{Engine, EngineEvent};

impl Engine {
    /// Start, restart or stop the auto-refresh schedule. Stopping it drops
    /// an auto-refresh held for a cover or parked behind the scene hold, and
    /// leaves the other automatic publishes held with it.
    pub(super) fn set_auto_refresh(&mut self, enabled: bool, interval: Duration) {
        let now = self.clock.elapsed();
        if enabled {
            match &mut self.auto_refresh {
                Some(schedule) => schedule.set_interval(interval, now),
                None => self.auto_refresh = Some(Schedule::new(interval, now)),
            }
        } else {
            self.auto_refresh = None;
            self.parked.retain(|what| *what != Automatic::AutoRefresh);
            if let Some(gate) = &mut self.cover {
                gate.forget(now, Automatic::AutoRefresh);
            }
        }
        debug!(
            enabled,
            interval_secs = interval.as_secs(),
            "auto-refresh changed"
        );
    }

    /// Whether the automatic publishes `what` falling due at `now` may go
    /// out, or are held because another application covers the desktop. One
    /// already owed goes out when it can whatever covers the desktop, and
    /// these join it.
    fn cover_admits(&mut self, now: Duration, what: &[Automatic]) -> bool {
        self.wallpaper_owed || self.cover.as_mut().is_none_or(|gate| gate.admit(now, what))
    }

    /// Publish an automatic update that fell due at `now`, unless a cover
    /// holds it. While the scene is held it waits for the release and asks
    /// then, so that it stays apart from a publish the user asked for.
    pub(super) fn publish_automatic(&mut self, now: Duration, what: Automatic) {
        if self.held.is_some() {
            self.park(what);
            return;
        }
        if self.cover_admits(now, &[what]) {
            info!("{what}: updating wallpaper");
            self.parked.clear();
            self.publish_wallpaper();
        }
    }

    /// Leave an automatic publish for the end of the tick, or for the end of
    /// the first one with the scene free.
    pub(super) fn park(&mut self, what: Automatic) {
        if !self.parked.contains(&what) {
            self.parked.push(what);
        }
    }

    /// Publish when the auto-refresh falls due, or when a publish held for a
    /// cover is let go. A hold is rechecked only while the scene is free, so
    /// its release can land on the tick the scene is released: the publishes
    /// parked behind the scene hold and one asked for go out with it.
    pub(super) fn refresh(&mut self, now: Duration) {
        if let Some(schedule) = &mut self.auto_refresh
            && schedule.due(now)
        {
            self.publish_automatic(now, Automatic::AutoRefresh);
        }
        if self.held.is_none()
            && self
                .cover
                .as_mut()
                .and_then(|gate| gate.released(now))
                .is_some()
        {
            self.restart_auto_refresh(now);
            self.parked.clear();
            self.publish_asked = false;
            self.publish_wallpaper();
        }
    }

    /// Publish what was asked for, what is owed, the automatic updates that
    /// fell due while the scene was held, or a wallpaper to be made again now
    /// that its tiles are resident.
    ///
    /// One publish however many asked for it: a double-click on "Set as
    /// Wallpaper", or the tray and IPC arriving together, are one wallpaper.
    /// A hold keeps the request for the release. A publish asked for ends a
    /// hold for a cover, since it is the same wallpaper; an automatic one
    /// asks the probe first, as it would have when it fell due.
    pub(super) fn publish_requested(&mut self, now: Duration) {
        if self.held.is_some() {
            return;
        }
        let asked = std::mem::take(&mut self.publish_asked);
        let parked = std::mem::take(&mut self.parked);
        if asked || self.wallpaper_owed {
            if asked
                && self
                    .cover
                    .as_mut()
                    .is_some_and(|gate| gate.end(now, "a wallpaper update was asked for"))
            {
                self.restart_auto_refresh(now);
            }
            self.publish_wallpaper();
        } else if !parked.is_empty() {
            if self.cover_admits(now, &parked) {
                info!(?parked, "updating wallpaper");
                self.publish_wallpaper();
            }
        } else if self.reexport
            && !self.renderer.textures_pending(&self.params)
            && !self.shots_pending()
        {
            if self.cover_admits(now, &[Automatic::Reexport]) {
                info!("the tiles a wallpaper went out without are resident; making it again");
                self.publish_wallpaper();
            } else {
                self.reexport = false;
                self.wallpaper_shots.clear();
            }
        }
    }

    /// Count the auto-refresh's interval from `now`, after a held publish
    /// went out, so it is not followed by another a few seconds later.
    fn restart_auto_refresh(&mut self, now: Duration) {
        if let Some(schedule) = &mut self.auto_refresh {
            schedule.set_interval(schedule.interval, now);
        }
    }

    /// Tell clients what the auto-refresh waits for, when it changed.
    pub(super) fn note_paused(&mut self, now: Duration) {
        let mut paused_by = None;
        if self.auto_refresh.is_some()
            && let Some(gate) = &mut self.cover
        {
            gate.keep_watch(now);
            paused_by = gate.paused_by();
        }
        if paused_by != self.last_paused_by.as_ref() {
            let paused_by = paused_by.cloned();
            self.last_paused_by.clone_from(&paused_by);
            self.emit(EngineEvent::AutoRefreshPaused(paused_by));
        }
    }
}
