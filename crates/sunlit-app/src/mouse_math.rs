//! Pure math functions for mouse interaction with the globe.
//!
//! They are the arithmetic behind the callbacks `camera_callbacks` registers, kept
//! apart from the Slint window so they can be tested without one.

use sunlit_core::scene::camera::zoom_to_distance;
use sunlit_core::scene::sky_lens;

/// Wrap a longitude value into the `[-180, 180)` range.
#[must_use]
fn wrap_longitude(lon: f32) -> f32 {
    ((lon + 180.0) % 360.0 + 360.0) % 360.0 - 180.0
}

/// Wrap a tilt value into the `[-180, 180)` range.
#[must_use]
pub(crate) fn wrap_angle_180(angle: f32) -> f32 {
    ((angle + 180.0) % 360.0 + 360.0) % 360.0 - 180.0
}

/// Apply tilt-corrected globe rotation from a mouse drag, at the gain the
/// zoom implies.
///
/// A test convenience: the callbacks pass a gain of their own through
/// [`apply_globe_drag_at`], which is what the drag actually uses.
///
/// :param lon: current longitude in degrees
/// :param lat: current latitude in degrees
/// :param `tilt_deg`: current tilt in degrees
/// :param zoom: normalized zoom slider value (0.0 to 1.0)
/// :param dx: horizontal mouse delta in pixels
/// :param dy: vertical mouse delta in pixels
/// :returns: new `(longitude, latitude)` tuple
#[cfg(test)]
#[must_use]
fn apply_globe_drag(lon: f32, lat: f32, tilt_deg: f32, zoom: f32, dx: f32, dy: f32) -> (f32, f32) {
    apply_globe_drag_at(lon, lat, tilt_deg, dx, dy, coarse_drag_gain(zoom))
}

/// The same, at a gain the caller has chosen.
///
/// :param lon: current longitude in degrees
/// :param lat: current latitude in degrees
/// :param `tilt_deg`: current tilt in degrees
/// :param dx: horizontal mouse delta in pixels
/// :param dy: vertical mouse delta in pixels
/// :param `degrees_per_px`: how far the globe turns per pixel of cursor
/// :returns: new `(longitude, latitude)` tuple
#[must_use]
pub fn apply_globe_drag_at(
    lon: f32,
    lat: f32,
    tilt_deg: f32,
    dx: f32,
    dy: f32,
    degrees_per_px: f32,
) -> (f32, f32) {
    let tilt_rad = tilt_deg.to_radians();
    let cos_t = tilt_rad.cos();
    let sin_t = tilt_rad.sin();

    // Rotate the (dx, dy) vector by -tilt to undo the screen-space rotation
    let delta = [dx * cos_t + dy * sin_t, -dx * sin_t + dy * cos_t];

    let new_lon = lon - delta[0] * degrees_per_px;
    let new_lat = lat + delta[1] * degrees_per_px;

    (wrap_longitude(new_lon), new_lat.clamp(-89.0, 89.0))
}

/// Cursor speed at and below which the drag turns the globe at the fine gain,
/// in logical pixels per second: a pixel every 16 milliseconds, a hand placing
/// the cursor rather than moving it.
const FINE_DRAG_SPEED: f32 = 60.0;

/// Cursor speed at and above which it turns at the coarse gain: an ordinary
/// sweep across the globe.
const COARSE_DRAG_SPEED: f32 = 600.0;

/// How long the speed estimate takes to follow the hand, in seconds.
///
/// Deltas arrive as whole pixels at whatever rate the mouse reports, so a raw
/// per-event speed is noisy by a factor of two and the gain would flicker
/// between the two ends over one slow drag.
const DRAG_SPEED_TIME_CONSTANT: f32 = 0.06;

/// Longest interval between two moves that still counts as one drag, in
/// seconds. A pause reads as a slow start rather than as a jump.
pub const DRAG_SPEED_MAX_INTERVAL: f32 = 0.5;

/// Shortest interval an estimate divides by, in seconds. Two moves delivered
/// in the same clock tick would otherwise read as infinite speed.
const DRAG_SPEED_MIN_INTERVAL: f32 = 0.001;

/// Degrees the globe turns per pixel of an ordinary sweep.
///
/// Distance-proportional, so the painted surface moves at a fixed multiple of
/// the cursor whatever the zoom is. This is the gain the drag has always had.
///
/// :param zoom: normalized zoom slider value (0.0 to 1.0)
/// :returns: degrees per pixel
#[must_use]
pub fn coarse_drag_gain(zoom: f32) -> f32 {
    0.3 * zoom_to_distance(zoom) / 8.0
}

/// Degrees the globe turns per pixel of a deliberate hand.
///
/// Half the angle one pixel spans at the center of the sky lens, so the Sun's
/// image moves half a pixel per pixel of cursor near the frame's center and
/// about one at its edge, at every camera distance.
///
/// The sky setting spans the picture's short edge, so the gain is measured on
/// the short edge as the preview displays it, whatever the panel's shape.
///
/// :param `sky_fov_deg`: the sky lens's field of view across the short edge, in
///     degrees
/// :param `short_edge_px`: the frame's short edge as displayed, in logical pixels
/// :returns: degrees per pixel
#[must_use]
pub fn fine_drag_gain(sky_fov_deg: f32, short_edge_px: f32) -> f32 {
    let edge = sky_lens::sky_lens_edge_radius(sky_fov_deg);
    (2.0 * edge / short_edge_px.max(1.0)).to_degrees()
}

/// Blend the two gains by how fast the cursor is moving.
///
/// Smoothstep in the logarithm of the speed, because what separates a placing
/// hand from a sweeping one is a ratio rather than a difference. The fine gain
/// never exceeds the coarse one: at the nearest zoom the two cross, and a
/// slow hand there should not turn the globe faster than a fast one.
///
/// The sweeping end returns the coarse gain itself rather than the interpolation
/// evaluated at 1, because `fine + (coarse - fine)` is a rounding away from
/// `coarse` at some of the zooms the slider reaches, and a sweep has to turn the
/// globe by exactly what it always turned it by.
///
/// :param `speed_px_per_sec`: the cursor's smoothed speed
/// :param coarse: the gain for a moving hand
/// :param fine: the gain for a slow one
/// :returns: degrees per pixel
#[must_use]
pub fn drag_gain(speed_px_per_sec: f32, coarse: f32, fine: f32) -> f32 {
    let fine = fine.min(coarse);
    let speed = speed_px_per_sec.max(FINE_DRAG_SPEED);
    let t = ((speed / FINE_DRAG_SPEED).ln() / (COARSE_DRAG_SPEED / FINE_DRAG_SPEED).ln())
        .clamp(0.0, 1.0);
    if t >= 1.0 {
        return coarse;
    }
    let eased = t * t * (3.0 - 2.0 * t);
    fine + (coarse - fine) * eased
}

/// The cursor's speed, smoothed, in logical pixels per second.
///
/// One `moved` callback carries a delta and the time since the previous one
/// carries the interval, and speed is the ratio: whether the toolkit delivers
/// one event per mouse report or one per frame changes both together and
/// leaves the speed alone.
#[derive(Clone, Copy, Debug, Default)]
pub struct DragSpeed {
    speed: f32,
}

impl DragSpeed {
    /// Fold one move into the estimate and return it.
    ///
    /// :param `delta_px`: how far the cursor moved, in logical pixels
    /// :param `seconds`: how long since the previous move
    /// :returns: the smoothed speed in logical pixels per second
    pub fn observe(&mut self, delta_px: f32, seconds: f32) -> f32 {
        let interval = seconds.clamp(DRAG_SPEED_MIN_INTERVAL, DRAG_SPEED_MAX_INTERVAL);
        let instant = delta_px.abs() / interval;
        let alpha = 1.0 - (-interval / DRAG_SPEED_TIME_CONSTANT).exp();
        self.speed += alpha * (instant - self.speed);
        self.speed
    }
}

/// Apply framing offset adjustment from a right-drag.
///
/// :param `offset_x`: current horizontal offset
/// :param `offset_y`: current vertical offset
/// :param zoom: normalized zoom slider value (0.0 to 1.0)
/// :param dx: horizontal mouse delta in pixels
/// :param dy: vertical mouse delta in pixels
/// :returns: new `(offset_x, offset_y)` tuple, each within the sidebar's range
#[must_use]
pub fn apply_frame_drag(offset_x: f32, offset_y: f32, zoom: f32, dx: f32, dy: f32) -> (f32, f32) {
    use crate::camera_controls::{OFFSET_LIMIT_X, OFFSET_LIMIT_Y};

    let sensitivity = 0.002 * zoom_to_distance(zoom) / 8.0;
    let new_x = (offset_x - dx * sensitivity).clamp(-OFFSET_LIMIT_X, OFFSET_LIMIT_X);
    let new_y = (offset_y + dy * sensitivity).clamp(-OFFSET_LIMIT_Y, OFFSET_LIMIT_Y);
    (new_x, new_y)
}

/// Apply yaw/pitch adjustment from a middle-drag.
///
/// :param yaw: current yaw in degrees
/// :param pitch: current pitch in degrees
/// :param dx: horizontal mouse delta in pixels
/// :param dy: vertical mouse delta in pixels
/// :returns: new `(yaw, pitch)` tuple, clamped to `[-90.0, 90.0]`
#[must_use]
pub fn apply_orient_drag(yaw: f32, pitch: f32, dx: f32, dy: f32) -> (f32, f32) {
    let degrees_per_px = 0.2;
    let new_yaw = (yaw + dx * degrees_per_px).clamp(-90.0, 90.0);
    let new_pitch = (pitch - dy * degrees_per_px).clamp(-90.0, 90.0);
    (new_yaw, new_pitch)
}

/// Apply tilt adjustment from a left+right drag (horizontal only).
///
/// :param tilt: current tilt in degrees
/// :param dx: horizontal mouse delta in pixels
/// :returns: new tilt in degrees, wrapped to `[-180, 180)`
#[must_use]
pub fn apply_tilt_drag(tilt: f32, dx: f32) -> f32 {
    let degrees_per_px = 0.5;
    let new_tilt = tilt + dx * degrees_per_px;
    wrap_angle_180(new_tilt)
}

/// Apply zoom from a mouse scroll event.
///
/// :param zoom: current normalized zoom value (0.0 to 1.0)
/// :param delta: scroll delta (positive = scroll up)
/// :returns: new zoom value, clamped to `[0.0, 1.0]`
#[must_use]
pub fn apply_zoom_scroll(zoom: f32, delta: f32) -> f32 {
    let scroll_sensitivity = 0.0003;
    (zoom - delta * scroll_sensitivity).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests;
