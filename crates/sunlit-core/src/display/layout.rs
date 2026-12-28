//! What to draw for a set of monitors: how large, how framed, and which image
//! goes to which screen.
//!
//! Every function here is pure. A monitor list arrives as fabricated data in a
//! unit test exactly as it arrives from `EnumDisplayMonitors` or from xrandr, so
//! the whole model is exercised on a machine with no display attached, and the
//! only per-OS work left is filling the list in and handing the finished images
//! back out.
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
//! - The sky lens is stereographic and anchored the other way: `sphere.wgsl`
//!   builds its NDC as `radial * r / edge * vec2(1, aspect)`, which puts the
//!   frame's *horizontal* edge at `tan(sky_fov / 4)`, so its scale is
//!   `width / (2 * tan(sky_fov / 4))` and does not depend on the height.
//! - The pan is in NDC, halves of the frame on each axis.
//!
//! [`output_framing`] is the one translation from the first set of units to
//! the second, and [`OutputParams`] is the proof that a render went through it.

use serde::{Deserialize, Serialize};

use super::Monitor;
use crate::params::{OutputParams, SceneParams};

/// How the monitors of one session relate to each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DisplayMode {
    /// One screen gets the picture; the rest are left as they are.
    OneScreen,
    /// The same view on every screen, each at its own size and aspect ratio.
    ///
    /// The default, and identical to [`DisplayMode::OneScreen`] on a session
    /// with one monitor, which is why no migration is needed for one.
    #[default]
    EveryScreen,
    /// One continuous view over the whole virtual desktop, cut per monitor.
    AcrossScreens,
}

impl DisplayMode {
    /// Every mode, in the order the main window offers them.
    pub const ALL: [Self; 3] = [Self::OneScreen, Self::EveryScreen, Self::AcrossScreens];

    /// What the main window calls this.
    ///
    /// One or two words, because the combo is narrow enough to cut a sentence
    /// off: the row's hint is where the sentence lives. `Mirror` and `Extend`
    /// are what a display settings panel already calls these two arrangements,
    /// so they read as the terms they are rather than as abbreviations.
    pub fn label(self) -> &'static str {
        match self {
            Self::OneScreen => "One screen",
            Self::EveryScreen => "Mirror",
            Self::AcrossScreens => "Extend",
        }
    }

    /// This mode's position in [`DisplayMode::ALL`].
    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|mode| *mode == self)
            .expect("every mode is in ALL")
    }

    /// The mode at a position in [`DisplayMode::ALL`], or the default.
    pub fn from_index(index: i32) -> Self {
        usize::try_from(index)
            .ok()
            .and_then(|index| Self::ALL.get(index).copied())
            .unwrap_or_default()
    }

    /// The name this takes in the config file.
    pub fn name(self) -> &'static str {
        match self {
            Self::OneScreen => "one-screen",
            Self::EveryScreen => "every-screen",
            Self::AcrossScreens => "across-screens",
        }
    }

    /// The mode a config file's name refers to, where it names one.
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        let name = name.trim();
        Self::ALL.into_iter().find(|mode| mode.name() == name)
    }
}

impl Serialize for DisplayMode {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

/// A name nothing answers to is the default rather than a load failure.
///
/// The rest of the config is worth keeping: a file written by a newer build, or
/// one somebody edited by hand, must not cost a person every other setting they
/// have. The same reasoning `sanitize` applies to a number out of range.
impl<'de> Deserialize<'de> for DisplayMode {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Ok(Self::from_name(&name).unwrap_or_else(|| {
            tracing::warn!(
                mode = %name,
                "the config names a display mode this build does not have; \
                 using the default"
            );
            Self::default()
        }))
    }
}

/// A rectangle in the virtual desktop, in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    /// The first column past this rectangle, wide enough not to wrap.
    fn right(&self) -> i64 {
        i64::from(self.x) + i64::from(self.width)
    }

    /// The first row past this rectangle.
    fn bottom(&self) -> i64 {
        i64::from(self.y) + i64::from(self.height)
    }

    /// How many pixels this rectangle shares with another.
    ///
    /// Half-open on the far edges, so a rectangle whose left edge is exactly
    /// this one's right edge shares none.
    pub(crate) fn overlap_area(&self, other: &Self) -> u64 {
        let width = self.right().min(other.right()) - i64::from(self.x.max(other.x));
        let height = self.bottom().min(other.bottom()) - i64::from(self.y.max(other.y));
        u64::try_from(width).unwrap_or(0) * u64::try_from(height).unwrap_or(0)
    }

    /// Whether this rectangle has any pixels in it.
    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    /// This rectangle relative to another one's origin.
    #[must_use]
    pub(crate) fn relative_to(&self, origin: &Self) -> Self {
        Self {
            x: self.x - origin.x,
            y: self.y - origin.y,
            width: self.width,
            height: self.height,
        }
    }
}

/// The smallest rectangle containing every monitor that has pixels.
///
/// `None` for a list with nothing usable in it, which is a list with no
/// monitors or one where every monitor has a zero dimension. A monitor with a
/// zero dimension is dropped rather than allowed to pull the bounding box
/// toward its own origin, because a screen with no pixels is not somewhere a
/// wallpaper goes.
pub fn bounds_of(monitors: &[Monitor]) -> Option<Rect> {
    let mut rects = monitors
        .iter()
        .map(Monitor::rect)
        .filter(|rect| !rect.is_empty());
    let first = rects.next()?;
    let (mut left, mut top) = (i64::from(first.x), i64::from(first.y));
    let (mut right, mut bottom) = (first.right(), first.bottom());
    for rect in rects {
        left = left.min(i64::from(rect.x));
        top = top.min(i64::from(rect.y));
        right = right.max(rect.right());
        bottom = bottom.max(rect.bottom());
    }
    Some(Rect {
        x: clamp_to_i32(left),
        y: clamp_to_i32(top),
        width: clamp_to_u32(right - left),
        height: clamp_to_u32(bottom - top),
    })
}

fn clamp_to_i32(value: i64) -> i32 {
    i32::try_from(value).unwrap_or(if value < 0 { i32::MIN } else { i32::MAX })
}

fn clamp_to_u32(value: i64) -> u32 {
    u32::try_from(value).unwrap_or(if value < 0 { 0 } else { u32::MAX })
}

/// Which monitor a plan is built around, and whether it is the one that was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Anchor {
    /// Its position in the monitor list.
    pub index: usize,
    /// A stored anchor named a monitor this session does not have.
    ///
    /// The plan is built around the system primary instead, and the status line
    /// says so: drawing on a different screen without a word is the failure this
    /// flag exists to prevent.
    pub fell_back: bool,
}

/// The monitor a plan is anchored to.
///
/// A stored id that is still here wins; anything else falls back to the system
/// primary, or to the first monitor where nothing is marked primary, which is
/// the fallback [`super::primary_of`] already makes for xrandr.
pub fn resolve_anchor(monitors: &[Monitor], stored: Option<&str>) -> Option<Anchor> {
    let asked = stored.filter(|id| !id.is_empty());
    if let Some(index) = asked.and_then(|id| monitors.iter().position(|m| m.id == id)) {
        return Some(Anchor {
            index,
            fell_back: false,
        });
    }
    let index = monitors
        .iter()
        .position(|monitor| monitor.primary)
        .or_else(|| (!monitors.is_empty()).then_some(0))?;
    Some(Anchor {
        index,
        fell_back: asked.is_some(),
    })
}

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

/// The widest sky the shader will accept, and the narrowest.
///
/// `sphere.wgsl` clamps `sky_fov` to this range before taking the lens radius,
/// so a derived value outside it is a value the shader silently will not honor
/// and the derivation has to say so instead.
///
/// Neither end is the slider's. The slider means the short edge; this bounds
/// the horizontal value an output derives from it. A wide output or a span
/// derives a wider one, and what bounds that is the stereographic lens going
/// singular at 360 rather than anything happening at 180. What is linear in
/// output pixels is `tan(sky_fov / 4)`, so the derived angle self-limits as
/// the output widens, and 330 clears a seven-wide span at the widest slider
/// position. A narrow output derives a narrower one, down to 7.5 degrees for
/// the narrowest slider position on a 1:4 preview, so the lower end's only job
/// is keeping the tangent off zero. `docs/rendering.md` carries the measured
/// widths.
pub(crate) const SKY_FOV_MIN: f32 = 1.0;
pub(crate) const SKY_FOV_MAX: f32 = 330.0;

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

/// One export, and the monitors it is the image for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderGroup {
    pub width: u32,
    pub height: u32,
    /// Positions in the monitor list this one render covers.
    pub monitors: Vec<usize>,
}

/// Every export a mode needs, and which monitors each one is for.
///
/// "Distinct" is a distinct size, since the scene is otherwise identical across
/// screens: two monitors of the same resolution cost one render and two files,
/// and mirrored monitors, which are two entries with the same rectangle, come
/// out of this as one group for free.
///
/// [`DisplayMode::AcrossScreens`] answers with a single group at the canvas size
/// covering every monitor, because that mode is one export and a set of crops.
pub fn render_groups(monitors: &[Monitor], mode: DisplayMode, anchor: usize) -> Vec<RenderGroup> {
    let usable = |index: &usize| {
        monitors
            .get(*index)
            .is_some_and(|monitor| !monitor.rect().is_empty())
    };
    match mode {
        DisplayMode::OneScreen => (0..monitors.len())
            .filter(|index| *index == anchor)
            .filter(usable)
            .map(|index| RenderGroup {
                width: monitors[index].width,
                height: monitors[index].height,
                monitors: vec![index],
            })
            .collect(),
        DisplayMode::EveryScreen => {
            let mut groups: Vec<RenderGroup> = Vec::new();
            for index in (0..monitors.len()).filter(usable) {
                let (width, height) = (monitors[index].width, monitors[index].height);
                match groups
                    .iter_mut()
                    .find(|group| group.width == width && group.height == height)
                {
                    Some(group) => group.monitors.push(index),
                    None => groups.push(RenderGroup {
                        width,
                        height,
                        monitors: vec![index],
                    }),
                }
            }
            groups
        }
        DisplayMode::AcrossScreens => bounds_of(monitors)
            .into_iter()
            .map(|canvas| RenderGroup {
                width: canvas.width,
                height: canvas.height,
                monitors: (0..monitors.len()).filter(usable).collect(),
            })
            .collect(),
    }
}

/// Cut one rectangle out of an RGBA8 buffer.
///
/// `rect` is in the canvas's own coordinates, which is a monitor's rectangle
/// relative to the canvas origin. `None` rather than a partial copy where the
/// buffer is not the size it claims or the rectangle reaches outside it: a crop
/// that silently returns black is a wallpaper nobody can explain.
pub fn crop(pixels: &[u8], canvas_width: u32, canvas_height: u32, rect: Rect) -> Option<Vec<u8>> {
    let stride = (canvas_width as usize).checked_mul(4)?;
    if pixels.len() != stride.checked_mul(canvas_height as usize)? {
        return None;
    }
    if rect.is_empty()
        || rect.x < 0
        || rect.y < 0
        || rect.right() > i64::from(canvas_width)
        || rect.bottom() > i64::from(canvas_height)
    {
        return None;
    }
    let left = usize::try_from(rect.x).ok()? * 4;
    let top = usize::try_from(rect.y).ok()?;
    let row = (rect.width as usize) * 4;
    let mut out = Vec::with_capacity(row * rect.height as usize);
    for y in 0..rect.height as usize {
        let start = (top + y) * stride + left;
        out.extend_from_slice(&pixels[start..start + row]);
    }
    Some(out)
}

#[cfg(test)]
#[expect(
    clippy::cast_precision_loss,
    reason = "the fabricated screen sizes in these tests are small integers"
)]
mod tests;
