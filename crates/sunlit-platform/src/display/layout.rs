//! What to draw for a set of monitors: how large, and which image goes to which
//! screen.
//!
//! Every function here is pure. A monitor list arrives as fabricated data in a
//! unit test exactly as it arrives from `EnumDisplayMonitors` or from xrandr, so
//! the whole model is exercised on a machine with no display attached, and the
//! only per-OS work left is filling the list in and handing the finished images
//! back out.

use serde::{Deserialize, Serialize};

use super::Monitor;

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
    pub fn overlap_area(&self, other: &Self) -> u64 {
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
    pub fn relative_to(&self, origin: &Self) -> Self {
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
mod tests {
    use super::*;

    #[test]
    fn the_modes_round_trip_through_their_positions_and_their_names() {
        for mode in DisplayMode::ALL {
            assert_eq!(
                DisplayMode::from_index(i32::try_from(mode.index()).unwrap()),
                mode
            );
            let text = toml::to_string(&Wrapper { mode }).unwrap();
            assert!(text.contains(mode.name()), "{text}");
            assert_eq!(toml::from_str::<Wrapper>(&text).unwrap().mode, mode);
            assert_eq!(DisplayMode::from_name(mode.name()), Some(mode));
            assert_ne!(mode.label(), "");
        }
        // A name nothing answers to costs the default rather than the rest of
        // the config file.
        assert_eq!(DisplayMode::from_name("every-other-screen"), None);
        assert_eq!(
            toml::from_str::<Wrapper>("mode = \"every-other-screen\"")
                .unwrap()
                .mode,
            DisplayMode::default()
        );
        // Out of range is the default rather than a panic: the combo's index
        // arrives from the UI, and -1 is what an empty combo answers with.
        assert_eq!(DisplayMode::from_index(-1), DisplayMode::default());
        assert_eq!(DisplayMode::from_index(99), DisplayMode::default());
    }

    #[derive(Serialize, Deserialize)]
    struct Wrapper {
        mode: DisplayMode,
    }
}
