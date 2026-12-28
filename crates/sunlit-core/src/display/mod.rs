//! What the displays are.
//!
//! Two questions need the same answer: how large to render a wallpaper, and
//! whether a saved window position is still somewhere a person can reach.
//! [`monitors`] asks the system: Win32 on Windows, `CoreGraphics` on macOS and
//! `xrandr` on Linux, one file each. [`layout`] is the geometry over the list
//! it answers with, and [`watch`] says when to ask again.

pub mod layout;
mod linux;
#[cfg(target_os = "macos")]
pub(crate) mod macos;
pub mod watch;
#[cfg(windows)]
pub(crate) mod windows;

#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
use unsupported as platform;
#[cfg(windows)]
use windows as platform;

#[cfg(windows)]
pub(crate) use windows::ensure_dpi_awareness;

/// One connected output with a mode assigned, as xrandr describes it. On macOS
/// it is a display in points.
///
/// The geometry is post-rotation: xrandr reports a rotated output as the shape
/// it presents, so a portrait monitor is taller than it is wide here and nothing
/// downstream has to know about rotation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub name: String,
    /// Whether xrandr marked this one primary. At most one output is.
    pub primary: bool,
    pub width: u32,
    pub height: u32,
    /// Position in the X screen's coordinate space, which is what makes a
    /// multi-monitor bounds check possible at all.
    pub x: i32,
    pub y: i32,
}

/// The output a wallpaper is sized for: the primary one, or the first there is.
///
/// Falling back to the first rather than refusing, because a single-output
/// session is not always marked primary and that is the commonest case here.
pub fn primary_of(outputs: &[Output]) -> Option<&Output> {
    outputs
        .iter()
        .find(|output| output.primary)
        .or_else(|| outputs.first())
}

/// One monitor a wallpaper can be put on.
///
/// The same shape on every platform, which is the point: everything above this
/// is a pure function over a list of these, and the only per-OS work left is
/// filling the list in and handing the finished images back out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Monitor {
    /// Stable per connector, and the key a setter needs: the xrandr output name
    /// on Linux, the display device path on Windows, the `ColorSync` UUID on
    /// macOS.
    pub id: String,
    /// What the UI shows. Never used to address anything.
    pub label: String,
    /// Virtual-desktop coordinates in physical pixels, post-rotation.
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

impl Monitor {
    /// This monitor's rectangle in the virtual desktop.
    pub fn rect(&self) -> layout::Rect {
        layout::Rect {
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
        }
    }
}

impl From<Output> for Monitor {
    /// An xrandr output is already a monitor; the connector name is both the
    /// key a setter needs and the name a person recognizes.
    fn from(output: Output) -> Self {
        Self {
            label: output.name.clone(),
            id: output.name,
            x: output.x,
            y: output.y,
            width: output.width,
            height: output.height,
            primary: output.primary,
        }
    }
}

/// Every monitor this session has, in the order the platform lists them.
///
/// Three-valued the way [`outputs`] is, and load-bearing in the same way:
/// `None` where there is no way to ask, an empty list where the query answered
/// with nothing usable, and a list otherwise.
pub fn monitors() -> Option<Vec<Monitor>> {
    platform::monitors()
}

/// The outputs as the display server describes them, before anything makes
/// monitors of them.
///
/// `None` where there is no way to ask, which is always so on Windows, and an
/// empty list where the query answered with no usable output, which is what a
/// headless run looks like. The two are deliberately different: a caller that
/// cannot ask keeps whatever it did before, and a caller that asked and got
/// nothing knows there is no display.
pub fn outputs() -> Option<Vec<Output>> {
    platform::outputs()
}

/// A system this program has no display query for.
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod unsupported {
    pub(super) fn monitors() -> Option<Vec<super::Monitor>> {
        None
    }

    pub(super) fn outputs() -> Option<Vec<super::Output>> {
        None
    }
}

#[cfg(test)]
mod tests;
