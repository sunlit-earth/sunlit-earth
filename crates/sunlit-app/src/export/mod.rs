//! File > Export Image…: the sheet's controller.
//!
//! The sheet (`overlays/export-sheet.slint`) is drawn inside the main window
//! and talks to this module through the `ExportState` global. Opening it holds
//! the engine's scene (`EngineCommand::Hold`), so what the preview shows is
//! what every export draws, and closing it lets go. An export asks the engine
//! for its pixels and encodes them on a worker thread of its own, one at a
//! time; the sheet is the worker's consumer and hears its progress through the
//! event loop.
//!
//! The controller lives in a thread local on the UI thread, so the tray, the
//! IPC handler and the window's hide paths can close the sheet without being
//! handed it.

mod dialog;
mod fields;
mod job;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use slint::ComponentHandle;
use tracing::{debug, warn};

use sunlit_core::config::{self, ExportFormat};
use sunlit_core::engine::EngineCommand;

use crate::displays::SharedMonitors;
use crate::engine_client::EngineLink;
use crate::{ExportState, MainWindow};

use dialog::browse;
use fields::{
    FALLBACK_SIZE, PNG_LEVELS, Preset, export_target, format_of_path, preset_index, presets,
    starting_path, with_format,
};
use job::Job;

pub use fields::thumbnail_size;

/// How long the aspect must hold before the thumbnail is drawn again.
const THUMBNAIL_SETTLE: Duration = Duration::from_millis(300);

/// Whether the cloud layer's first answer has come, for the sheet's wait: a
/// layer with no source never answers, so it is never waited for.
pub struct CloudGate {
    pub has_source: AtomicBool,
    pub settled: AtomicBool,
}

/// The cloud layer of this process's engine, which `app.rs` and the event
/// forwarder keep from startup, since `CloudsSettled` is sent once.
pub static CLOUDS: CloudGate = CloudGate {
    has_source: AtomicBool::new(false),
    settled: AtomicBool::new(false),
};

struct Controller {
    window: slint::Weak<MainWindow>,
    link: EngineLink,
    screens: SharedMonitors,
    presets: Vec<Preset>,
    textures_ready: bool,
    next_job: u64,
    job: Option<Job>,
    thumbnail_timer: Rc<slint::Timer>,
    thumbnail_shown: Option<(u32, u32)>,
    dialog_open: bool,
    /// An IPC export arrived while the window was hidden, so the sheet goes
    /// once that export has its answer.
    close_when_answered: bool,
}

thread_local! {
    static CONTROLLER: RefCell<Option<Controller>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Controller) -> R) -> Option<R> {
    CONTROLLER.with(|slot| slot.borrow_mut().as_mut().map(f))
}

/// Wire the sheet to `window`, the engine behind `link` and the monitors in
/// `screens`.
pub fn register(window: &MainWindow, link: &EngineLink, screens: &SharedMonitors) {
    CONTROLLER.with(|slot| {
        *slot.borrow_mut() = Some(Controller {
            window: window.as_weak(),
            link: link.clone(),
            screens: Arc::clone(screens),
            presets: Vec::new(),
            textures_ready: false,
            next_job: 0,
            job: None,
            thumbnail_timer: Rc::new(slint::Timer::default()),
            thumbnail_shown: None,
            dialog_open: false,
            close_when_answered: false,
        });
    });
    let state = window.global::<ExportState>();
    state.set_png_levels(slint::ModelRc::new(slint::VecModel::from(
        PNG_LEVELS
            .iter()
            .map(|&level| i32::from(level))
            .collect::<Vec<_>>(),
    )));
    window.on_open_export_sheet(open);
    state.on_close(close);
    state.on_size_chosen(|index| {
        with(|c| c.size_chosen(usize::try_from(index).unwrap_or(0)));
    });
    state.on_size_edited(|| {
        with(Controller::size_edited);
    });
    state.on_format_chosen(|index| {
        with(|c| c.format_chosen(index));
    });
    state.on_path_edited(|| {
        with(Controller::path_edited);
    });
    state.on_browse(browse);
    state.on_export(|| {
        with(|c| c.start(false));
    });
    state.on_cancel(|| {
        with(Controller::cancel);
    });
}

/// Open the sheet: hold the scene, fill the fields from the config, and wait
/// for the scene to be ready before Export is enabled.
pub fn open() {
    with(Controller::open);
}

/// Close the sheet if it is open, cancelling a running export and letting
/// the scene go. Every path that hides the main window comes through here.
pub fn close() {
    with(Controller::close);
}

/// Whether the sheet is open.
#[must_use]
pub fn is_open() -> bool {
    with(|c| c.window().is_some_and(|w| w.get_export_sheet_open())).unwrap_or(false)
}

/// The engine announced `TexturesReady`.
pub fn textures_ready() {
    with(|c| {
        c.textures_ready = true;
        c.update_ready();
    });
}

/// The engine announced `CloudsSettled`.
pub fn clouds_settled() {
    with(Controller::update_ready);
}

/// Cancel a running export and wait for its worker, after the engine has
/// stopped and answered whatever it was rendering. The last thing a run does
/// with the sheet, so a temporary file is never left behind by Quit.
pub fn shutdown() {
    let job = with(|c| c.job.take()).flatten();
    if let Some(mut job) = job {
        job.cancel.store(true, Ordering::Relaxed);
        if let Some(thread) = job.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Start an export the way the sheet's Export button does, with the fields
/// set from an IPC `export-image` command, opening the sheet first if it is
/// closed. The outcome is printed as `SIGNAL:exported path=<path>` or
/// `SIGNAL:export_failed reason=<text>`. On a hidden window the sheet closes
/// again once the export has its answer, so the scene is not left held.
pub fn export_from_ipc(path: &str, width: u32, height: u32, format: ExportFormat, value: u8) {
    let started = with(|c| {
        let Some(window) = c.window() else {
            return Err("the window is gone".to_owned());
        };
        if !window.get_export_sheet_open() {
            c.open();
        }
        c.close_when_answered = !window.window().is_visible();
        let state = window.global::<ExportState>();
        state.set_width_text(width.to_string().into());
        state.set_height_text(height.to_string().into());
        c.size_edited();
        state.set_format_index(format_index(format));
        match format {
            ExportFormat::Png => {
                let position = PNG_LEVELS
                    .iter()
                    .position(|&level| level >= value)
                    .unwrap_or(PNG_LEVELS.len() - 1);
                #[expect(clippy::cast_precision_loss, reason = "a slider position")]
                state.set_png_position(position as f32);
            }
            ExportFormat::Jpeg => state.set_jpeg_quality(f32::from(value.clamp(1, 100))),
        }
        state.set_path(path.into());
        c.path_edited();
        c.start_when_ready();
        Ok(())
    });
    match started {
        Some(Ok(())) => {}
        Some(Err(reason)) => crate::signals::signal(&format!("export_failed reason={reason}")),
        None => crate::signals::signal("export_failed reason=the export sheet is not wired"),
    }
}

/// Cancel the running export, as the sheet's Cancel button does.
pub fn cancel_from_ipc() {
    with(Controller::cancel);
}

fn format_index(format: ExportFormat) -> i32 {
    match format {
        ExportFormat::Png => 0,
        ExportFormat::Jpeg => 1,
    }
}

fn format_at(index: i32) -> ExportFormat {
    if index == 1 {
        ExportFormat::Jpeg
    } else {
        ExportFormat::Png
    }
}

impl Controller {
    fn window(&self) -> Option<MainWindow> {
        self.window.upgrade()
    }

    fn open(&mut self) {
        let Some(window) = self.window() else {
            return;
        };
        if window.get_export_sheet_open() {
            return;
        }
        debug!("export sheet opened");
        let stored = config::load_config();
        let monitors = crate::displays::monitors_of(&self.screens);
        self.presets = presets(&monitors, stored.anchor().as_deref());
        let size = match (stored.export_width, stored.export_height) {
            (Some(width), Some(height)) if width > 0 && height > 0 => (width, height),
            _ => self.presets[0].size.unwrap_or(FALLBACK_SIZE),
        };
        let state = window.global::<ExportState>();
        state.set_sizes(slint::ModelRc::new(slint::VecModel::from(
            self.presets
                .iter()
                .map(|preset| slint::SharedString::from(preset.label.as_str()))
                .collect::<Vec<_>>(),
        )));
        state.set_width_text(size.0.to_string().into());
        state.set_height_text(size.1.to_string().into());
        state.set_size_index(index_i32(preset_index(&self.presets, size)));
        state.set_format_index(format_index(stored.export_format));
        let position = PNG_LEVELS
            .iter()
            .position(|&level| level >= stored.export_png_compression)
            .unwrap_or(PNG_LEVELS.len() - 1);
        #[expect(clippy::cast_precision_loss, reason = "a slider position")]
        state.set_png_position(position as f32);
        state.set_jpeg_quality(f32::from(stored.export_jpeg_quality.clamp(1, 100)));
        let fallback = sunlit_core::user_state::pictures_dir().unwrap_or_default();
        state.set_path(starting_path(&stored.export_path, &fallback, stored.export_format).into());
        state.set_thumbnail(slint::Image::default());
        self.thumbnail_shown = None;
        self.textures_ready = false;
        state.set_ready(false);
        state.set_exporting(false);
        state.set_cancelling(false);
        Self::clear_status(&window);
        Self::check_replace(&window);

        self.link.send(EngineCommand::Hold(true));
        window.set_export_sheet_open(true);
        crate::time_bar::refresh(&window);
    }

    fn close(&mut self) {
        let Some(window) = self.window() else {
            return;
        };
        if !window.get_export_sheet_open() {
            return;
        }
        debug!("export sheet closed");
        if let Some(job) = &mut self.job {
            job.cancel.store(true, Ordering::Relaxed);
            job.detached = true;
        }
        self.close_when_answered = false;
        self.thumbnail_timer.stop();
        self.thumbnail_shown = None;
        window
            .global::<ExportState>()
            .set_thumbnail(slint::Image::default());
        self.link.send(EngineCommand::Hold(false));
        window.set_export_sheet_open(false);
        crate::time_bar::refresh(&window);
    }

    /// Whether the cloud layer still owes the answer an export waits for.
    fn clouds_pending(&self, window: &MainWindow) -> bool {
        CLOUDS.has_source.load(Ordering::Relaxed)
            && !CLOUDS.settled.load(Ordering::Relaxed)
            && crate::window_bridge::read_params_from_window(window, self.link.aa_counts())
                .draws_clouds()
    }

    fn update_ready(&mut self) {
        let Some(window) = self.window() else {
            return;
        };
        if !window.get_export_sheet_open() {
            return;
        }
        let ready = self.textures_ready && !self.clouds_pending(&window);
        let state = window.global::<ExportState>();
        if ready && !state.get_ready() {
            state.set_ready(true);
            self.request_thumbnail();
        }
    }

    fn typed_size(window: &MainWindow) -> Option<(u32, u32)> {
        let state = window.global::<ExportState>();
        let width = state.get_width_text().trim().parse::<u32>().ok()?;
        let height = state.get_height_text().trim().parse::<u32>().ok()?;
        (width > 0 && height > 0).then_some((width, height))
    }

    fn size_chosen(&mut self, index: usize) {
        let Some(window) = self.window() else {
            return;
        };
        if let Some(Some((width, height))) = self.presets.get(index).map(|preset| preset.size) {
            let state = window.global::<ExportState>();
            state.set_width_text(width.to_string().into());
            state.set_height_text(height.to_string().into());
        }
        self.changed(&window);
    }

    fn size_edited(&mut self) {
        let Some(window) = self.window() else {
            return;
        };
        if let Some(size) = Self::typed_size(&window) {
            let index = preset_index(&self.presets, size);
            window
                .global::<ExportState>()
                .set_size_index(index_i32(index));
        } else {
            window
                .global::<ExportState>()
                .set_size_index(index_i32(self.presets.len().saturating_sub(1)));
        }
        self.changed(&window);
    }

    fn format_chosen(&mut self, index: i32) {
        let Some(window) = self.window() else {
            return;
        };
        let state = window.global::<ExportState>();
        let path = with_format(&state.get_path(), format_at(index));
        state.set_path(path.into());
        Self::check_replace(&window);
        self.changed(&window);
    }

    fn path_edited(&mut self) {
        let Some(window) = self.window() else {
            return;
        };
        let state = window.global::<ExportState>();
        if let Some(format) = format_of_path(&state.get_path()) {
            state.set_format_index(format_index(format));
        }
        Self::check_replace(&window);
        self.changed(&window);
    }

    /// Something in the sheet changed: the outcome of the last export goes,
    /// the replace notice comes back if it applies, and the thumbnail follows
    /// the size once it has settled.
    fn changed(&mut self, window: &MainWindow) {
        if !self.exporting() {
            Self::clear_status(window);
            Self::check_replace(window);
        }
        self.schedule_thumbnail();
    }

    fn clear_status(window: &MainWindow) {
        let state = window.global::<ExportState>();
        state.set_status_shown(false);
        state.set_progress_shown(false);
        state.set_status("".into());
        state.set_progress(0.0);
    }

    fn show_status(window: &MainWindow, text: &str, progress: bool) {
        let state = window.global::<ExportState>();
        state.set_status_shown(true);
        state.set_progress_shown(progress);
        state.set_status(text.into());
    }

    fn check_replace(window: &MainWindow) {
        let state = window.global::<ExportState>();
        let path = state.get_path();
        let target = export_target(&path, format_at(state.get_format_index()));
        let notice = match target.file_name() {
            Some(name) if !path.trim().is_empty() && target.is_file() => {
                format!("{} exists and will be replaced.", name.to_string_lossy())
            }
            _ => String::new(),
        };
        state.set_replace_notice(notice.into());
    }

    fn schedule_thumbnail(&mut self) {
        self.thumbnail_timer
            .start(slint::TimerMode::SingleShot, THUMBNAIL_SETTLE, || {
                with(Controller::request_thumbnail);
            });
    }

    /// Draw the thumbnail at the aspect of the typed size, unless it is
    /// already drawn at that aspect or the scene is not ready.
    fn request_thumbnail(&mut self) {
        let Some(window) = self.window() else {
            return;
        };
        let state = window.global::<ExportState>();
        if !window.get_export_sheet_open() || !state.get_ready() {
            return;
        }
        let Some(size) = Self::typed_size(&window) else {
            return;
        };
        let small = thumbnail_size(size);
        if self.thumbnail_shown == Some(small) {
            return;
        }
        self.thumbnail_shown = Some(small);
        let Ok(replies) = self.link.request_pixels(small.0, small.1) else {
            return;
        };
        // One short-lived thread per thumbnail. Its consumer is the sheet,
        // which drops a thumbnail that arrives after it was closed; it runs
        // whenever the aspect changes while the sheet is open, and ends with
        // the engine's answer.
        let spawned = std::thread::Builder::new()
            .name("export-thumbnail".to_owned())
            .spawn(move || {
                let Ok(Ok(pixels)) = replies.recv() else {
                    return;
                };
                let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                    &pixels, small.0, small.1,
                );
                drop(pixels);
                let _ = slint::invoke_from_event_loop(move || {
                    with(|c| {
                        if let Some(window) = c.window()
                            && window.get_export_sheet_open()
                            && c.thumbnail_shown == Some(small)
                        {
                            window
                                .global::<ExportState>()
                                .set_thumbnail(slint::Image::from_rgba8(buffer));
                        }
                    });
                });
            });
        if let Err(e) = spawned {
            warn!("the thumbnail could not be drawn: {e}");
        }
    }
}

fn index_i32(index: usize) -> i32 {
    i32::try_from(index).unwrap_or(0)
}
