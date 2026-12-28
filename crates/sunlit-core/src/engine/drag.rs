//! Whether the view is in motion, and how fast the camera moves.

use std::time::Duration;

use crate::renderer::residency::Drag;
use crate::scene::camera::CameraParams;

/// How long the camera may rest between two moves of one drag. A drag ends
/// when it has rested this long, and the wanted set goes back to the 1 px
/// threshold. The app sends a move per pointer event while a hand moves the
/// globe, a few to a few tens of milliseconds apart.
pub(super) const DRAG_PAUSE: Duration = Duration::from_millis(100);

/// Whether the view is in motion, and how fast the camera moves, from the
/// moves of its longitude and latitude and of the Sun's direction that the
/// engine's draws see, on the injected clock. The Sun moving counts like the
/// camera moving, which is what an excursion does, so Blend mode wants the
/// coarse set while one runs; the rate is the camera's alone.
///
/// A move is part of a drag when it comes within [`DRAG_PAUSE`] of the end of
/// the tick that drew the move before it, or of the first sight of the
/// camera, so a camera set once after a rest, by a click or a preset, is not
/// one. The pause runs from the end of that tick, its readback included,
/// rather than from the move itself because a frame shows at most one move:
/// on an adapter that takes longer to draw and read back a frame than the
/// pause, a drag's moves queue behind it, and the next one drawn follows it
/// at once. The rate is the move's over the time since
/// the one before; moves seen at the same instant are measured together at
/// the next that is not.
#[derive(Debug, Default)]
pub(super) struct DragWatch {
    /// Where the camera and the Sun were at the last measured move, and
    /// when it was seen.
    last: Option<(f32, f32, glam::Vec3, Duration)>,
    /// When the tick that drew the last move ended.
    drawn: Duration,
    /// The last observation saw a move that no draw has ended on yet.
    undrawn: bool,
    drag: Option<Drag>,
    watched: Watched,
    /// What is watched changed, and the next observation is where the view
    /// stands rather than a move.
    rebase: bool,
}

/// What the motion observer watches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Watched {
    /// The camera the settings hold, without the Sun.
    #[default]
    Held,
    /// The camera a running excursion resolves under its sky, and its Sun.
    Run,
}

impl DragWatch {
    /// Watch `watched` from the next observation on. A change is not a move:
    /// the held camera and the one a run resolves can be half the globe
    /// apart, and the Sun is left out of the one and not of the other.
    pub(super) fn watch(&mut self, watched: Watched) {
        if watched != self.watched {
            self.watched = watched;
            self.rebase = self.last.is_some();
        }
    }

    /// The motion in progress with the camera at `camera` and the Sun in
    /// direction `sun` at `now`, when a draw is about to start.
    pub(super) fn observe(
        &mut self,
        camera: &CameraParams,
        sun: glam::Vec3,
        now: Duration,
    ) -> Option<Drag> {
        let (longitude, latitude) = (camera.longitude, camera.latitude);
        let Some((last_longitude, last_latitude, last_sun, at)) = self.last else {
            self.last = Some((longitude, latitude, sun, now));
            self.drawn = now;
            return None;
        };
        if std::mem::take(&mut self.rebase) {
            self.last = Some((longitude, latitude, sun, now));
            return self.drag;
        }
        if (longitude, latitude) == (last_longitude, last_latitude) && sun == last_sun {
            self.settle(camera, now);
            return self.drag;
        }
        let since = now.saturating_sub(at);
        if since.is_zero() {
            return self.drag;
        }
        let rest = if self.undrawn {
            Duration::ZERO
        } else {
            now.saturating_sub(self.drawn)
        };
        self.drag = (rest <= DRAG_PAUSE).then(|| {
            let seconds = since.as_secs_f32();
            let turned = (longitude - last_longitude + 180.0).rem_euclid(360.0) - 180.0;
            Drag {
                longitude_rate: turned / seconds,
                latitude_rate: (latitude - last_latitude) / seconds,
            }
        });
        self.last = Some((longitude, latitude, sun, now));
        self.undrawn = true;
        self.drag
    }

    /// A tick's work ended at `now`.
    pub(super) fn drawn(&mut self, now: Duration) {
        if std::mem::take(&mut self.undrawn) {
            self.drawn = now;
        }
    }

    /// End the drag in progress if the camera, at `camera` now, has not
    /// moved since the tick that drew its last move ended [`DRAG_PAUSE`]
    /// before `now`. Returns whether one ended.
    pub(super) fn settle(&mut self, camera: &CameraParams, now: Duration) -> bool {
        let rested = !self.undrawn
            && self.last.is_some_and(|(longitude, latitude, _, _)| {
                (camera.longitude, camera.latitude) == (longitude, latitude)
            })
            && now.saturating_sub(self.drawn) >= DRAG_PAUSE;
        rested && self.drag.take().is_some()
    }
}

#[cfg(test)]
mod tests;
