//! The preview: its size, the screen it is framed for, how often the sky moves
//! it, and handing its frames to the client.

use std::time::Duration;

use tracing::{debug, info, warn};

use super::{Engine, EngineEvent};
use crate::config::QualityTier;
use crate::params::{OutputParams, SceneParams};
use crate::renderer::RenderOutcome;
use crate::scene::framing::{self, Framing};
use sunlit_platform::display::layout;

/// How often the sky state (the sun, the sky rotation, the planets) is
/// recomputed when rendering live time, unless [`sky_interval`] says the
/// preview needs it sooner.
const SKY_INTERVAL: Duration = Duration::from_mins(2);

/// The shortest interval [`sky_interval`] gives the sky schedule: the floor
/// under how often a shown preview of a Sun-fixed camera is redrawn to keep up
/// with the Earth's turn, which at the closest zoom moves a pixel every two
/// seconds. `docs/rendering.md` has the measurement behind it.
const SKY_FLOOR: Duration = Duration::from_secs(5);

/// The Earth's turn against the Sun, in radians a second: one turn a solar
/// day.
const EARTH_TURN: f32 = std::f32::consts::TAU / 86_400.0;

/// Whether preview frames are wanted, and whether one is owed right now.
///
/// Re-enabling the preview has to deliver a frame even though the scene did
/// not change, otherwise a window that was hidden and shown again would sit on
/// a stale image until the user touched something.
pub(super) struct PreviewState {
    pub(super) enabled: bool,
    pub(super) owed: bool,
    /// Whether the last readback failed. A device that keeps failing is still
    /// retried on every tick, because it may come back, but it costs one line
    /// in the log rather than twenty a second.
    pub(super) readback_failed: bool,
}

impl Engine {
    /// Give the sky schedule the interval the scene and the preview now call
    /// for, counting it from now when that is a change.
    pub(super) fn retime_sky(&mut self) {
        let interval = sky_interval(
            &self.params,
            self.excursion.is_some(),
            framing::preview_short_edge(self.renderer.size().1, self.preview_screen),
            self.preview.enabled,
        );
        if interval != self.sky.interval {
            debug!(
                interval_secs = interval.as_secs_f32(),
                "the sky schedule's interval changed"
            );
            self.sky.set_interval(interval, self.clock.elapsed());
        }
    }

    /// The scene the preview frame draws, and the short edge it is framed on:
    /// the settings framed for the frame the renderer holds, after the tier's
    /// cap, and for the anchor screen (plan decision 4).
    pub(super) fn preview_output(&self) -> (OutputParams, f32) {
        let (width, height) = self.renderer.size();
        let short_edge = framing::preview_short_edge(height, self.preview_screen);
        let framing =
            framing::output_framing(Framing::from(&self.params), width, height, short_edge);
        (framing.applied_to(&self.params), short_edge)
    }

    /// Take a monitor list in, from a publish or from a recheck that found a
    /// new layout, for the preview to resolve its anchor screen against.
    pub(super) fn see_monitors(&mut self, monitors: &[sunlit_platform::display::Monitor]) {
        self.preview_monitors = monitors.to_vec();
        self.update_preview_screen();
    }

    /// Resolve the preview's anchor screen again, and draw the preview again
    /// when that changed its framing.
    ///
    /// A screen of another size but the same shape frames the preview the
    /// same way, and so does a landscape screen standing in for none, so the
    /// frame already drawn is the answer. Drawing it again would cost a frame
    /// and close the transcoder's pause gate for nothing.
    pub(super) fn update_preview_screen(&mut self) {
        let screen = preview_screen_of(&self.preview_monitors, self.anchor_monitor.as_deref());
        if screen == self.preview_screen {
            return;
        }
        debug!(?screen, "the preview's anchor screen changed");
        let before = self.preview_output();
        self.preview_screen = screen;
        if self.preview_output() != before {
            self.dirty = true;
            self.retime_sky();
        }
    }

    /// Returns whether a new frame was drawn. Emitting it is `tick`'s, so that
    /// a tick asks the preview target for its pixels once however it got here.
    pub(super) fn render_if_dirty(&mut self) -> bool {
        if !self.dirty {
            return false;
        }
        let (outcome, _) = self.draw(self.preview_instant(), true);
        self.dirty = false;
        if matches!(outcome, RenderOutcome::Rendered { first_frame: true }) {
            info!("first frame rendered");
        }
        if matches!(outcome, RenderOutcome::Rendered { .. }) {
            self.mark_busy();
        }
        matches!(outcome, RenderOutcome::Rendered { .. })
    }

    /// Read the preview target back and hand the pixels to the client, saying
    /// whether one got there.
    ///
    /// A readback that fails costs this frame and nothing more, and the caller
    /// keeps whatever debt it was paying, so the next tick tries again. Only the
    /// first failure of a run is logged, because the retry is every 50 ms and a
    /// device that is gone stays gone. A device that is gone for good says so on
    /// the paths that have somewhere to report it.
    pub(super) fn emit_preview(&mut self) -> bool {
        let (width, height) = self.renderer.size();
        let rgba = match self.renderer.read_preview_pixels() {
            Ok(rgba) => rgba,
            Err(e) => {
                if !self.preview.readback_failed {
                    self.preview.readback_failed = true;
                    warn!(error = %e, "the preview frame could not be read back");
                }
                return false;
            }
        };
        self.preview.readback_failed = false;
        self.emit(EngineEvent::PreviewFrame {
            rgba,
            width,
            height,
            short_edge: self.drawn_short_edge,
            instant: self.drawn_instant,
        });
        true
    }
}

/// The size of the screen a wallpaper plan would be anchored to, the one the
/// preview is framed for, or `None` where the list has no screen with pixels.
pub(super) fn preview_screen_of(
    monitors: &[sunlit_platform::display::Monitor],
    anchor: Option<&str>,
) -> Option<(u32, u32)> {
    let anchor = layout::resolve_anchor(monitors, anchor)?;
    let monitor = &monitors[anchor.index];
    (monitor.width > 0 && monitor.height > 0).then_some((monitor.width, monitor.height))
}

/// Clamp a requested preview size to the tier's cap, keeping the aspect ratio
/// as closely as whole pixels allow, and never below one pixel either way.
///
/// Every preview frame drawn after a [`SetPreviewSize`] of `requested` has this
/// size, which is how a client tells the frame for the size it sent last from
/// one drawn before.
///
/// [`SetPreviewSize`]: super::EngineCommand::SetPreviewSize
#[must_use]
pub fn preview_target_size(requested: (u32, u32), quality: QualityTier) -> (u32, u32) {
    let (mut w, mut h) = requested;
    let max_w = quality.max_preview_width();
    if w > max_w {
        let scaled = (u64::from(h) * u64::from(max_w) + u64::from(w) / 2) / u64::from(w);
        h = scaled.try_into().unwrap_or(u32::MAX);
        w = max_w;
    }
    (w.max(1), h.max(1))
}

/// How often the sky schedule redraws a scene drawn at live time, for a
/// preview framed on a short edge of `preview_short_edge` pixels
/// ([`framing::preview_short_edge`]) that is shown or not.
///
/// [`SKY_INTERVAL`], except for a Sun-fixed camera under live time with the
/// preview shown: the surface beneath that camera crosses the frame at about
/// `focal * EARTH_TURN / (distance - 1)` pixels a second, so the interval is
/// the time it takes to move one pixel, clamped between [`SKY_FLOOR`] and
/// [`SKY_INTERVAL`]. A hidden preview has nobody to show a frame to, and an
/// Earth-fixed camera or an overridden instant does not move with the turn.
pub(super) fn sky_interval(
    params: &SceneParams,
    excursion: bool,
    preview_short_edge: f32,
    shown: bool,
) -> Duration {
    if !shown || !params.sun_fixed || !params.time.is_live() || excursion {
        return SKY_INTERVAL;
    }
    let camera = &params.camera;
    let distance = crate::scene::camera::zoom_to_distance(camera.zoom);
    let focal = preview_short_edge / (2.0 * (camera.fov_deg.to_radians() / 2.0).tan());
    let pixels_a_second = focal * EARTH_TURN / (distance - 1.0);
    Duration::try_from_secs_f32(pixels_a_second.recip())
        .map_or(SKY_INTERVAL, |pixel| pixel.clamp(SKY_FLOOR, SKY_INTERVAL))
}

#[cfg(test)]
mod tests;
