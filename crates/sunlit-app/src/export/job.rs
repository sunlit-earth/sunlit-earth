//! A running export: its start, its worker, what it reports to the sheet and to
//! IPC, and its cancel.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use slint::ComponentHandle;
use tracing::{debug, info, warn};

use sunlit_core::config::{self, ExportFormat};
use sunlit_core::image_file::{self, ImageFormat, WriteError};

use super::fields::{check_target, export_target, stored_path};
use super::{Controller, format_at, is_open, with};
use crate::{ExportState, MainWindow};

/// Where the progress bar stands when the request has gone out, when the
/// pixels have arrived, and when the encoder is done; the rename takes the
/// rest. Measured in Step 1 of the plan: the render and the readback are a
/// tenth or less of an export at the default level.
const REQUESTED: f32 = 0.02;
const RENDERED: f32 = 0.10;
const ENCODED: f32 = 0.98;

/// How often the worker tells the sheet how far it is, at most.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(50);

/// Why the sheet does not export while a job it let go of still runs; the
/// job's end takes it off the sheet.
const STOPPING: &str = "The previous export is still stopping.";

/// What the sheet hears from an export's worker.
enum Report {
    Progress(f32),
    Done(Result<PathBuf, String>),
    Cancelled,
}

/// A running export.
pub(super) struct Job {
    id: u64,
    pub(super) cancel: Arc<AtomicBool>,
    pub(super) thread: Option<JoinHandle<()>>,
    /// The IPC command waiting for the outcome, if one asked for this export.
    ipc: bool,
    /// Cancelled by closing the sheet, so what it reports is no longer the
    /// business of whatever sheet is open now.
    pub(super) detached: bool,
    format: ExportFormat,
    size: (u32, u32),
}

impl Controller {
    /// Start the export as soon as the scene is ready, for IPC, which cannot
    /// press a button that is not enabled yet.
    pub(super) fn start_when_ready(&mut self) {
        let Some(window) = self.window() else {
            return;
        };
        if window.global::<ExportState>().get_ready() {
            self.start(true);
            return;
        }
        let timer = Rc::new(slint::Timer::default());
        let keep = Rc::clone(&timer);
        let started = Instant::now();
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(50),
            move || {
                let _keep = &keep;
                let ready = with(|c| {
                    c.window()
                        .is_some_and(|w| w.global::<ExportState>().get_ready())
                })
                .unwrap_or(false);
                if ready {
                    keep.stop();
                    with(|c| c.start(true));
                } else if started.elapsed() > Duration::from_mins(2) || !is_open() {
                    keep.stop();
                    crate::signals::signal("export_failed reason=the scene did not become ready");
                    with(Controller::close_if_answered_hidden);
                }
            },
        );
    }

    /// Whether an export started from the open sheet is running.
    pub(super) fn exporting(&self) -> bool {
        self.job.as_ref().is_some_and(|job| !job.detached)
    }

    /// Close the sheet an IPC export opened on a hidden window, now that the
    /// export has its answer, unless the window has been shown since.
    fn close_if_answered_hidden(&mut self) {
        if std::mem::take(&mut self.close_when_answered)
            && self.window().is_some_and(|w| !w.window().is_visible())
        {
            self.close();
        }
    }

    /// Say why an export did not start, in the sheet and to an IPC caller.
    fn refuse(&mut self, window: &MainWindow, text: &str, ipc: bool) {
        Self::show_status(window, text, false);
        if ipc {
            crate::signals::signal(&format!("export_failed reason={text}"));
            self.close_if_answered_hidden();
        }
    }

    /// Export with what the sheet says now.
    pub(super) fn start(&mut self, ipc: bool) {
        let Some(window) = self.window() else {
            return;
        };
        let state = window.global::<ExportState>();
        if self.exporting() {
            if ipc {
                crate::signals::signal("export_failed reason=an export is already running");
            }
            return;
        }
        if self.job.is_some() {
            self.refuse(&window, STOPPING, ipc);
            return;
        }
        let Some((width, height)) = Self::typed_size(&window) else {
            self.refuse(
                &window,
                "Type a width and a height of at least one pixel.",
                ipc,
            );
            return;
        };
        let format = format_at(state.get_format_index());
        let target = export_target(&state.get_path(), format);
        if let Err(text) = check_target(&target) {
            self.refuse(&window, &text, ipc);
            return;
        }
        let image_format = match format {
            ExportFormat::Png => ImageFormat::Png {
                compression: u8::try_from(state.get_png_level()).unwrap_or(3),
            },
            ExportFormat::Jpeg => ImageFormat::Jpeg {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "a slider from 1 to 100"
                )]
                quality: state.get_jpeg_quality().round().clamp(1.0, 100.0) as u8,
            },
        };
        let replies = match self.link.request_pixels(width, height) {
            Ok(replies) => replies,
            Err(e) => {
                self.refuse(&window, &e.to_string(), ipc);
                return;
            }
        };
        info!(width, height, path = %target.display(), "exporting an image");
        self.next_job += 1;
        let id = self.next_job;
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let worker_target = target.clone();
        // The export's worker. Its consumer is the sheet, through the event
        // loop; it runs once per export, there is at most one, and it ends
        // with the file written, a failure or the cancel. The pixel buffer
        // lives on this thread alone.
        let spawned = std::thread::Builder::new()
            .name("export-image".to_owned())
            .spawn(move || {
                let report = encode(
                    &replies,
                    &worker_target,
                    width,
                    height,
                    image_format,
                    &worker_cancel,
                    id,
                );
                post(id, report);
            });
        let thread = match spawned {
            Ok(thread) => thread,
            Err(e) => {
                self.refuse(&window, &format!("The export could not start: {e}"), ipc);
                return;
            }
        };
        self.job = Some(Job {
            id,
            cancel,
            thread: Some(thread),
            ipc,
            detached: false,
            format,
            size: (width, height),
        });
        state.set_exporting(true);
        state.set_cancelling(false);
        state.set_progress(REQUESTED);
        Self::show_status(&window, "Rendering…", true);
    }

    pub(super) fn cancel(&mut self) {
        let Some(job) = self.job.as_ref().filter(|job| !job.detached) else {
            return;
        };
        job.cancel.store(true, Ordering::Relaxed);
        if let Some(window) = self.window() {
            window.global::<ExportState>().set_cancelling(true);
            Self::show_status(&window, "Cancelling…", true);
        }
    }

    fn report(&mut self, id: u64, report: Report) {
        let Some(detached) = self
            .job
            .as_ref()
            .filter(|job| job.id == id)
            .map(|job| job.detached)
        else {
            return;
        };
        let window = if detached { None } else { self.window() };
        if let Report::Progress(fraction) = report {
            if let Some(window) = window {
                let state = window.global::<ExportState>();
                if fraction >= RENDERED && state.get_progress() < RENDERED {
                    state.set_status(
                        if state.get_cancelling() {
                            "Cancelling…"
                        } else {
                            "Saving…"
                        }
                        .into(),
                    );
                }
                state.set_progress(fraction);
            }
            return;
        }
        let Some(mut job) = self.job.take() else {
            return;
        };
        if let Some(thread) = job.thread.take() {
            let _ = thread.join();
        }
        let state = window.as_ref().map(ComponentHandle::global::<ExportState>);
        if let Some(state) = &state {
            state.set_exporting(false);
            state.set_cancelling(false);
        }
        match report {
            Report::Done(Ok(path)) => {
                info!(path = %path.display(), "image exported");
                remember(&path, job.format, job.size, state.as_ref());
                if let (Some(window), Some(state)) = (&window, &state) {
                    state.set_progress(1.0);
                    let name = path.file_name().map_or_else(
                        || path.display().to_string(),
                        |name| name.to_string_lossy().into_owned(),
                    );
                    Self::show_status(window, &format!("Saved to {name}"), true);
                    Self::check_replace(window);
                }
                if job.ipc {
                    crate::signals::signal(&format!("exported path={}", path.display()));
                }
            }
            Report::Done(Err(reason)) => {
                warn!("the export failed: {reason}");
                if let Some(window) = &window {
                    Self::show_status(window, &reason, true);
                }
                if job.ipc {
                    crate::signals::signal(&format!("export_failed reason={reason}"));
                }
            }
            Report::Cancelled => {
                debug!("the export was cancelled");
                if let Some(window) = &window {
                    Self::show_status(window, "Cancelled.", true);
                }
                if job.ipc {
                    crate::signals::signal("export_failed reason=cancelled");
                }
            }
            Report::Progress(_) => {}
        }
        if detached {
            if let Some(window) = self.window().filter(MainWindow::get_export_sheet_open)
                && window.global::<ExportState>().get_status() == STOPPING
            {
                Self::clear_status(&window);
            }
        } else {
            self.close_if_answered_hidden();
        }
    }
}

/// Wait for the pixels and encode them, telling the sheet how far it got.
fn encode(
    replies: &crossbeam_channel::Receiver<Result<Vec<u8>, sunlit_core::engine::ExportError>>,
    target: &Path,
    width: u32,
    height: u32,
    format: ImageFormat,
    cancel: &AtomicBool,
    id: u64,
) -> Report {
    let pixels = match replies.recv() {
        Ok(Ok(pixels)) => pixels,
        Ok(Err(e)) => return Report::Done(Err(e.to_string())),
        Err(_) => return Report::Done(Err("The renderer stopped before answering.".to_owned())),
    };
    if cancel.load(Ordering::Relaxed) {
        return Report::Cancelled;
    }
    post(id, Report::Progress(RENDERED));
    let last = std::cell::Cell::new(Instant::now());
    let written = image_file::write_image(
        target,
        &pixels,
        width,
        height,
        format,
        &|fraction| {
            if last.get().elapsed() >= PROGRESS_INTERVAL {
                last.set(Instant::now());
                post(
                    id,
                    Report::Progress(RENDERED + fraction * (ENCODED - RENDERED)),
                );
            }
        },
        cancel,
    );
    match written {
        Ok(()) => Report::Done(Ok(target.to_path_buf())),
        Err(WriteError::Cancelled) => Report::Cancelled,
        Err(WriteError::Failed(reason)) => Report::Done(Err(reason)),
    }
}

fn post(id: u64, report: Report) {
    let _ = slint::invoke_from_event_loop(move || {
        with(|c| c.report(id, report));
    });
}

/// Save what an export that succeeded was made with.
fn remember(path: &Path, format: ExportFormat, size: (u32, u32), state: Option<&ExportState<'_>>) {
    let mut stored = config::load_config();
    stored.export_width = Some(size.0);
    stored.export_height = Some(size.1);
    stored.export_format = format;
    stored.export_path = stored_path(path);
    if let Some(state) = state {
        stored.export_png_compression = u8::try_from(state.get_png_level()).unwrap_or(3);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a slider from 1 to 100"
        )]
        let quality = state.get_jpeg_quality().round().clamp(1.0, 100.0) as u8;
        stored.export_jpeg_quality = quality;
    }
    config::save_config(&stored);
}
