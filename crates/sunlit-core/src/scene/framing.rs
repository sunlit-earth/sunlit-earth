//! How each output frames the scene.
//!
//! The settings measure both fields of view across the picture's short edge
//! and the pan in halves of it, so that every output, whether the preview, a
//! screen or an export, is the same picture scaled until the short edges match
//! and differs from the others only in how far it reaches along its long edge.
//! The renderer takes each lens on its own axis instead:
//!
//! - The Earth lens is `glam::camera::rh::proj::directx::perspective(fov_y, aspect, ..)`, so its scale in
//!   pixels per unit of tan-space is `height / (2 * tan(fov / 2))` and does not
//!   depend on the width at all.
//! - The sky lens is stereographic and anchored the other way: `sky_lens.wgsl`
//!   builds its NDC as `radial * r / edge * vec2(1, aspect)`, which puts the
//!   frame's *horizontal* edge at `tan(sky_fov / 4)`, so its scale is
//!   `width / (2 * tan(sky_fov / 4))` and does not depend on the height.
//! - The pan is in NDC, halves of the frame on each axis.
//!
//! [`output_framing`] is the one translation from the first set of units to
//! the second, and [`OutputParams`] is the proof that a render went through it.

use crate::display::layout::Rect;
use crate::params::{OutputParams, SceneParams};
use crate::scene::sky_lens::{SKY_FOV_MAX, SKY_FOV_MIN};

/// The framing values a render takes from the settings, before any output is
/// known.
///
/// Every one of them is measured on the picture's short edge, so that every
/// output is the same picture scaled until the short edges match: the two
/// fields of view span it, and the pan is in halves of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Framing {
    /// Field of view of the Earth lens across the short edge, in degrees.
    pub camera_fov: f32,
    /// Field of view of the sky lens across the short edge, in degrees.
    pub sky_fov: f32,
    /// Pan, in halves of the short edge, as `SceneParams` carries it.
    pub offset_x: f32,
    pub offset_y: f32,
}

impl From<&SceneParams> for Framing {
    /// The four values a render takes from the settings, read in one place.
    ///
    /// `sunlit-earth displays` prints the plan this leads to and the engine
    /// renders it. Two readings of `SceneParams` would let the printed plan and
    /// the drawn one drift the moment a fifth field is added here.
    fn from(params: &SceneParams) -> Self {
        Self {
            camera_fov: params.camera.fov_deg,
            sky_fov: params.sky_fov,
            offset_x: params.camera.offset_x,
            offset_y: params.camera.offset_y,
        }
    }
}

/// The framing one output is rendered with, in the units the shader takes,
/// and whether either lens could not be honored.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutputFraming {
    /// Vertical field of view of the Earth lens, in degrees.
    pub camera_fov: f32,
    /// Horizontal field of view of the sky lens, in degrees.
    pub sky_fov: f32,
    /// Pan, in the output's NDC.
    pub offset_x: f32,
    pub offset_y: f32,
    /// The derived Earth lens was wider than [`CAMERA_FOV_OUTPUT_MAX`].
    pub camera_clamped: bool,
    /// The derived sky lens was outside what the shader accepts, so the sky
    /// is drawn at another scale than the other outputs draw it.
    pub sky_clamped: bool,
}

impl OutputFraming {
    /// `params` with this framing in place of its own: what the render of one
    /// output draws, and what the wanted set of its tiles is computed from.
    ///
    /// The one way to an [`OutputParams`], which is what every render takes.
    #[must_use]
    pub fn applied_to(&self, params: &SceneParams) -> OutputParams {
        let mut framed = *params;
        framed.camera.fov_deg = self.camera_fov;
        framed.sky_fov = self.sky_fov;
        framed.camera.offset_x = self.offset_x;
        framed.camera.offset_y = self.offset_y;
        OutputParams::framed(&framed)
    }

    /// Whether either lens was clamped.
    pub fn clamped(&self) -> bool {
        self.camera_clamped || self.sky_clamped
    }
}

/// The widest Earth lens an output derives, in degrees.
///
/// Not the slider's 170: a portrait output widens the vertical lens past the
/// setting, and a span past the anchor's. The projection goes singular at 180,
/// and only a setting near the slider's top on a strongly portrait output comes
/// this close.
pub(crate) const CAMERA_FOV_OUTPUT_MAX: f32 = 179.0;

/// A pixel extent as a float.
///
/// Every extent in this module is a `u32` of pixels and every scale it takes
/// part in is an `f32`, so the narrowing happens here rather than once per
/// formula. Exact below 2^24, which is eight times the widest screen made.
#[expect(
    clippy::cast_precision_loss,
    reason = "the one place a pixel extent becomes a float"
)]
fn px(pixels: u32) -> f32 {
    pixels as f32
}

/// A pixel coordinate as a float, the same narrowing on the signed half of a
/// `Rect`.
#[expect(
    clippy::cast_precision_loss,
    reason = "the one place a pixel coordinate becomes a float"
)]
fn px_at(coordinate: i32) -> f32 {
    coordinate as f32
}

/// A perspective lens of `fov` degrees, widened or narrowed by `scale` in
/// tan-space: the lens that shows `scale` times as far out at the same
/// magnification.
fn scale_perspective(fov: f32, scale: f32) -> f32 {
    ((fov.to_radians() * 0.5).tan() * scale).atan().to_degrees() * 2.0
}

/// The stereographic counterpart of [`scale_perspective`], whose image plane
/// is linear in `tan(fov / 4)`.
fn scale_stereographic(fov: f32, scale: f32) -> f32 {
    ((fov.to_radians() * 0.25).tan() * scale)
        .atan()
        .to_degrees()
        * 4.0
}

/// The framing an output of `width` by `height` takes from the settings, with
/// `short_edge` the length in that output's pixels the settings are measured
/// on.
///
/// The Earth lens is vertical and the sky lens horizontal in the units the
/// shader takes, so each is scaled from the short edge to its own axis, and
/// the pan from halves of the short edge to the output's NDC. The principal
/// point stays at the output's center. An output with no pixels, or no short
/// edge, takes the settings as they are: there is nothing to draw it on.
pub fn output_framing(
    settings: Framing,
    width: u32,
    height: u32,
    short_edge: f32,
) -> OutputFraming {
    if width == 0 || height == 0 || short_edge <= 0.0 {
        return OutputFraming {
            camera_fov: settings.camera_fov,
            sky_fov: settings.sky_fov,
            offset_x: settings.offset_x,
            offset_y: settings.offset_y,
            camera_clamped: false,
            sky_clamped: false,
        };
    }
    let (width, height) = (px(width), px(height));
    let camera_fov = scale_perspective(settings.camera_fov, height / short_edge);
    let sky_fov = scale_stereographic(settings.sky_fov, width / short_edge);
    OutputFraming {
        camera_fov: camera_fov.min(CAMERA_FOV_OUTPUT_MAX),
        sky_fov: sky_fov.clamp(SKY_FOV_MIN, SKY_FOV_MAX),
        offset_x: settings.offset_x * short_edge / width,
        offset_y: settings.offset_y * short_edge / height,
        camera_clamped: camera_fov > CAMERA_FOV_OUTPUT_MAX,
        sky_clamped: !(SKY_FOV_MIN..=SKY_FOV_MAX).contains(&sky_fov),
    }
}

/// The framing one screen, or one export, is rendered with: its short edge is
/// the shorter of its two sides.
///
/// On a landscape output that is its height, so the Earth lens is the setting
/// itself. On a portrait one it is the width, which widens the Earth lens
/// until the horizontal extent is what the vertical one is at square: the
/// globe is contained rather than run off the sides.
pub fn screen_framing(settings: Framing, width: u32, height: u32) -> OutputFraming {
    output_framing(settings, width, height, px(width.min(height)))
}

/// The short edge the preview's frame is framed on, in frame pixels.
///
/// The anchor screen's rectangle is as tall as the frame: the frame's height
/// for a landscape screen, whatever the panel's shape, and the height times
/// the screen's aspect ratio for a portrait one, so its rectangle fits the
/// panel's height too. A panel narrower than the screen clips its sides
/// rather than shrinking the picture. With no screen known the frame's height
/// stands in.
pub fn preview_short_edge(frame_height: u32, screen: Option<(u32, u32)>) -> f32 {
    let height = px(frame_height);
    match screen {
        Some((width, screen_height)) if width > 0 && screen_height > 0 => {
            height * (px(width) / px(screen_height)).min(1.0)
        }
        _ => height,
    }
}

/// The framing that makes a canvas render, cropped to the anchor, the render the
/// anchor would have got alone.
///
/// A perspective projection has a constant scale in tan-space at the image
/// plane, so the identity reduces to keeping pixels per unit of tan-space equal
/// between the two renders and moving the principal point. Each lens is scaled
/// on the axis the shader takes it on: the Earth lens by the canvas's height
/// ratio, the sky lens by its width ratio.
///
/// The base is the anchor's *own* framing, so that what the crop reproduces is
/// the image that screen gets in every other mode.
pub fn canvas_framing(settings: Framing, anchor: Rect, canvas: Rect) -> OutputFraming {
    let base = screen_framing(settings, anchor.width, anchor.height);
    if anchor.is_empty() || canvas.is_empty() {
        return base;
    }
    let (canvas_width, canvas_height) = (px(canvas.width), px(canvas.height));
    let (anchor_width, anchor_height) = (px(anchor.width), px(anchor.height));

    let camera_fov = scale_perspective(base.camera_fov, canvas_height / anchor_height);
    let sky_fov = scale_stereographic(base.sky_fov, canvas_width / anchor_width);

    // The anchor's center in canvas pixels, then in canvas NDC, which is where
    // the principal point has to move to.
    let local = anchor.relative_to(&canvas);
    let center_x = px_at(local.x) + anchor_width * 0.5;
    let center_y = px_at(local.y) + anchor_height * 0.5;
    let ndc_x = 2.0 * center_x / canvas_width - 1.0;
    let ndc_y = 1.0 - 2.0 * center_y / canvas_height;

    OutputFraming {
        camera_fov: camera_fov.min(CAMERA_FOV_OUTPUT_MAX),
        sky_fov: sky_fov.clamp(SKY_FOV_MIN, SKY_FOV_MAX),
        // The second term carries the anchor's own pan, which is in the
        // anchor's NDC, into the canvas's.
        offset_x: -ndc_x + base.offset_x * anchor_width / canvas_width,
        offset_y: -ndc_y + base.offset_y * anchor_height / canvas_height,
        camera_clamped: base.camera_clamped || camera_fov > CAMERA_FOV_OUTPUT_MAX,
        sky_clamped: base.sky_clamped || !(SKY_FOV_MIN..=SKY_FOV_MAX).contains(&sky_fov),
    }
}

#[cfg(test)]
#[expect(
    clippy::cast_precision_loss,
    reason = "the fabricated screen sizes in these tests are small integers"
)]
mod tests;
