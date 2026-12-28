//! What crosses the engine's channel in each direction.
//!
//! One file for both halves because they are one contract: a client sends an
//! [`EngineCommand`] and hears back through an [`EngineEvent`], and neither is
//! useful without the other.

use std::path::PathBuf;
use std::time::Duration;

use crossbeam_channel::Sender;

use crate::memory_report::MemoryReport;
use crate::params::SceneParams;

use super::excursion::{ExcursionCommand, ExcursionState};

/// Things a client asks the engine to do.
pub enum EngineCommand {
    /// Replace the scene parameters. Coalesced: only the newest survives a
    /// backlog, because intermediate drag positions are not worth rendering.
    UpdateParams(Box<SceneParams>),
    /// Resize the preview target, capped in width by the quality tier.
    SetPreviewSize(u32, u32),
    /// Turn preview frames on or off. Off saves the readback when nothing is
    /// looking (the window is hidden, or the client is the render subcommand).
    SetPreviewEnabled(bool),
    /// Render at the sink's native resolution and publish it now.
    RenderWallpaperNow,
    /// Play, pause, skip or end the preview's excursion from the time
    /// setting. Only the preview follows it; every export draws at the
    /// setting, or at the held instant while the scene is held.
    Excursion(ExcursionCommand),
    /// Hold the scene still, or let it go. While held, the preview and every
    /// export draw at the instant the preview showed when the hold began, a
    /// running excursion is paused and stays paused, and wallpaper publishes
    /// wait for the release. Taking the hold announces `TexturesReady` afresh.
    Hold(bool),
    /// Render to a PNG file at an explicit size and report back.
    RenderToFile {
        path: PathBuf,
        width: u32,
        height: u32,
        reply: Sender<Result<(), ExportError>>,
    },
    /// Render at an explicit size and hand the raw pixels back: the export
    /// sheet's image and thumbnail, and the e2e `export-test` probe.
    ExportPixels {
        width: u32,
        height: u32,
        reply: Sender<Result<Vec<u8>, ExportError>>,
    },
    /// Reload the file-backed textures at a different width.
    ///
    /// Not part of `UpdateParams`: the width does not describe what to draw, it
    /// decides which pixels to load, and acting on it means freeing GPU
    /// textures and re-reading files, which a parameter push cannot express.
    SetTextureResolution(u32),
    /// Assemble a memory report and hand it back.
    ///
    /// Answered on the engine thread because the device is owned there, in the
    /// same reply-channel shape as `ExportPixels`. With `settled`, the writes
    /// staged since the last submit go out first and the GPU is waited for,
    /// so wgpu's counters count what is kept rather than the staging buffers
    /// a submission has yet to give back; without it they count both.
    ReportMemory {
        reply: Sender<Box<MemoryReport>>,
        settled: bool,
    },
    /// Say what the tile loader holds and wants, `None` where the globe is
    /// not drawn from the cube surface.
    ReportTiles {
        reply: Sender<Option<Box<super::TileReport>>>,
    },
    /// Answer once the tick after this command is over. A report answers from
    /// the middle of the queue instead, before the commands taken with it have
    /// been acted on.
    FinishTick { reply: Sender<()> },
    /// Turn the unattended wallpaper refresh on or off.
    SetAutoRefresh { enabled: bool, interval: Duration },
    /// Make the wallpaper as if the auto-refresh fell due now, so it waits
    /// for a cover, which `RenderWallpaperNow` does not. Nothing while the
    /// auto-refresh is off.
    AutoRefreshNow,
    /// Keep `AutoRefreshPaused` current between refreshes, or stop: a client
    /// shows it. On asks the probe at once, also when it was on already, and
    /// then every [`COVER_RECHECK`](super::COVER_RECHECK).
    WatchCover(bool),
    /// Replace the mode and the anchor a wallpaper is planned with.
    ///
    /// Not part of `UpdateParams` for the same reason `SetTextureResolution` is
    /// not: neither field describes what to draw, so neither belongs in
    /// `SceneParams` or in the digest that decides whether a frame is worth
    /// rendering. Both are read only when a wallpaper is published.
    SetDisplayPlan {
        mode: sunlit_platform::display::layout::DisplayMode,
        anchor: Option<String>,
    },
    /// The display layout may have moved. A hint and nothing more: it carries
    /// no list, because the watcher that sends it has no opinion about what
    /// changed and the engine asks the sink itself once the burst has settled.
    DisplaysChanged,
    /// Re-evaluate the schedule now. Tests send this after advancing a mock
    /// clock; production uses it as a "something happened" nudge.
    Poke,
    /// Finish the current iteration and stop.
    Shutdown,
}

/// Why an export on request was not made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportError {
    /// The device cannot render or read back an image of this size.
    TooLarge(ExportLimit),
    /// The render, the readback or the file failed; the text says which.
    Failed(String),
}

/// Which of the device's limits an export of `width` by `height` is past.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportLimit {
    /// A side is longer than the largest texture the device makes.
    Side {
        width: u32,
        height: u32,
        max_side: u32,
    },
    /// The image is more than the device reads back at once; `largest_square`
    /// is the side of the largest square image it does.
    Readback {
        width: u32,
        height: u32,
        largest_square: u32,
    },
}

impl std::fmt::Display for ExportLimit {
    /// The sentence the export sheet and the `render` subcommand show.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Self::Side {
                width,
                height,
                max_side,
            } => write!(
                f,
                "{width} × {height} is larger than this GPU can render \
                 ({max_side} pixels on a side)."
            ),
            Self::Readback {
                width,
                height,
                largest_square,
            } => write!(
                f,
                "{width} × {height} is more than this GPU can read back at once \
                 ({largest_square} × {largest_square} is the largest square)."
            ),
        }
    }
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge(limit) => limit.fmt(f),
            Self::Failed(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for ExportError {}

impl From<String> for ExportError {
    fn from(reason: String) -> Self {
        Self::Failed(reason)
    }
}

impl From<sunlit_platform::image_file::WriteError> for ExportError {
    fn from(error: sunlit_platform::image_file::WriteError) -> Self {
        Self::Failed(error.to_string())
    }
}

/// Things the engine tells its clients about.
pub enum EngineEvent {
    /// A freshly rendered preview frame, as tightly packed RGBA8.
    PreviewFrame {
        rgba: Vec<u8>,
        width: u32,
        height: u32,
        /// The short edge the frame was framed on, in frame pixels: the
        /// length the settings' fields of view and pan are measured on.
        short_edge: f32,
        /// The instant the frame shows: the excursion's while there is one,
        /// the time setting's otherwise.
        instant: time::OffsetDateTime,
    },
    /// The excursion started, changed or ended: running or paused with its
    /// rate and kind, or `None` once the preview is back at the setting.
    Excursion(Option<ExcursionState>),
    /// Every texture the current mode needs has finished loading. Fires once
    /// per set of textures, so again after a resolution change has reloaded
    /// them.
    TexturesReady,
    /// A wallpaper publish attempt finished.
    ///
    /// `Ok` carries what the desktop could not do, and is empty where it did
    /// exactly what the mode asked. A desktop with one wallpaper for every
    /// screen has not failed by giving them all the same image, but somebody
    /// looking at three identical screens deserves the sentence that says why.
    WallpaperSet(Result<String, String>),
    /// The monitors this session has, after a hint turned out to be a real
    /// change. Carries the list the engine will plan its next wallpaper with,
    /// so a client showing the layout does not have to query for itself.
    MonitorsChanged(Vec<sunlit_platform::display::Monitor>),
    /// The auto-refresh is on and waits for this cover, or would if it fell
    /// due now; `None` once it does not. Sent when that changes, the cover
    /// included. Between refreshes it is known only under `WatchCover`.
    AutoRefreshPaused(Option<sunlit_platform::cover::Cover>),
    /// Loading-indicator text; empty when nothing is loading.
    Status(String),
    /// The cloud layer's first answer, sent once per engine: `drawn` when the
    /// map and its clear-sky background are both uploaded, and not when the
    /// worker's first attempt found no cached map and a failed poll. Never
    /// sent without a cloud source, or while the layer is switched off and no
    /// poll has been made.
    CloudsSettled { drawn: bool },
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The unbounded-channel justification at the `start` declaration rests on
    /// commands being small. This pin catches inline-size regressions such as
    /// un-boxing `SceneParams` (about 200 bytes). It cannot catch a variant
    /// that carries a heap buffer (`Vec<u8>` is 24 bytes inline), so a command
    /// that transported pixels would pass; the review guard for that is the
    /// justification comment itself, which any such variant must update.
    #[test]
    fn command_payload_is_small() {
        let size = std::mem::size_of::<EngineCommand>();
        assert!(
            size <= 64,
            "EngineCommand grew to {size} bytes inline; revisit the unbounded \
             channel justification in `start`"
        );
    }
}
