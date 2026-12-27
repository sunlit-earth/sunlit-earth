//! The Slint shell's side of the engine boundary.
//!
//! The engine runs on its own thread and hands out preview frames as pixel
//! buffers. This module parks the newest frame in a mailbox, wakes the event
//! loop once per arrival, and turns whatever is parked into a `slint::Image`.
//! Frames are replaced rather than queued: if the UI thread falls behind, only
//! the newest frame is worth showing, and an unbounded queue of 2 MB buffers is
//! exactly what this crate does not park in memory.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crossbeam_channel::Sender;
use slint::ComponentHandle;
use tracing::info;

use sunlit_core::cover::{Cover, Signal};
use sunlit_core::engine::{EngineCommand, EngineEvent, ExportError};
use sunlit_core::memory_report::MemoryReport;

use crate::MainWindow;

/// A rendered preview frame on its way to the UI thread.
struct Frame {
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    short_edge: f32,
    instant: time::OffsetDateTime,
}

/// Latest-value mailbox for preview frames, plus the flag that keeps at most
/// one wake-up in flight on the Slint event loop.
#[derive(Default)]
struct PreviewMailbox {
    slot: Mutex<Option<Frame>>,
    wake_pending: AtomicBool,
}

/// Everything the UI needs to talk to the engine.
#[derive(Clone)]
pub struct EngineLink {
    tx: Sender<EngineCommand>,
    aa_labels: Arc<Vec<String>>,
    aa_counts: Arc<Vec<u32>>,
    /// Whether the texture resolution the window shows came from
    /// `--texture-resolution` rather than from the user or the stored config.
    /// Shared by every callback that holds a clone of this link.
    resolution_from_cli: Arc<AtomicBool>,
}

impl EngineLink {
    pub fn new(tx: Sender<EngineCommand>, aa_labels: Vec<String>, aa_counts: Vec<u32>) -> Self {
        Self {
            tx,
            aa_labels: Arc::new(aa_labels),
            aa_counts: Arc::new(aa_counts),
            resolution_from_cli: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Whether a save should leave the stored texture resolution alone.
    ///
    /// A `--texture-resolution` override has to reach the window, or the window
    /// claims a width the engine is not using. It must not reach the config
    /// file, because the flag is for one run. So while the window's width is
    /// the flag's, a save keeps what is on disk; the moment the width becomes
    /// the user's, through the combo box, a reset, or load-defaults, this
    /// clears and saves behave normally again.
    pub fn resolution_is_one_run_only(&self) -> bool {
        self.resolution_from_cli.load(Ordering::Relaxed)
    }

    pub fn set_resolution_is_one_run_only(&self, value: bool) {
        self.resolution_from_cli.store(value, Ordering::Relaxed);
    }

    pub fn aa_labels(&self) -> &[String] {
        &self.aa_labels
    }

    pub fn aa_counts(&self) -> &[u32] {
        &self.aa_counts
    }

    /// Send a command, ignoring the case where the engine has already stopped.
    pub fn send(&self, cmd: EngineCommand) {
        let _ = self.tx.send(cmd);
    }

    pub fn sender(&self) -> Sender<EngineCommand> {
        self.tx.clone()
    }

    /// Tell the engine whether anyone is looking at the preview.
    ///
    /// A hidden window costs a full readback plus a `SharedPixelBuffer` copy
    /// on every sun tick otherwise, which at the High tier is a 4K frame every
    /// two minutes for nothing. The engine keeps rendering either way, because
    /// the wallpaper export depends on it; only the delivery stops. The check
    /// behind the "Paused" badge runs for the same audience.
    pub fn set_preview_enabled(&self, enabled: bool) {
        self.send(EngineCommand::SetPreviewEnabled(enabled));
        self.send(EngineCommand::WatchCover(enabled));
    }

    /// Render `width` x `height` pixels on the engine thread and wait for them.
    pub fn export_pixels(&self, width: u32, height: u32) -> Result<Vec<u8>, ExportError> {
        self.request_pixels(width, height)?
            .recv()
            .map_err(|_| ExportError::Failed("engine stopped before answering".to_owned()))?
    }

    /// Ask the engine thread for `width` x `height` pixels, and hand back where
    /// they will arrive.
    pub fn request_pixels(
        &self,
        width: u32,
        height: u32,
    ) -> Result<crossbeam_channel::Receiver<Result<Vec<u8>, ExportError>>, ExportError> {
        let (reply, replies) = crossbeam_channel::bounded(1);
        self.tx
            .send(EngineCommand::ExportPixels {
                width,
                height,
                reply,
            })
            .map_err(|_| ExportError::Failed("engine has stopped".to_owned()))?;
        Ok(replies)
    }

    /// Ask the engine thread for a memory report and wait for it.
    pub fn memory_report(&self) -> Result<Box<MemoryReport>, String> {
        let (reply, replies) = crossbeam_channel::bounded(1);
        self.tx
            .send(EngineCommand::ReportMemory {
                reply,
                settled: false,
            })
            .map_err(|_| "engine has stopped".to_owned())?;
        replies
            .recv()
            .map_err(|_| "engine stopped before answering".to_owned())
    }

    /// Read the window into `SceneParams` and push it to the engine.
    ///
    /// This is the only path by which UI changes reach the renderer, so every
    /// change callback ends here instead of poking a redraw. The sliders whose
    /// number is not their own value read it back from here, which is what
    /// keeps a label and the renderer on one curve.
    pub fn push_params(&self, window: &MainWindow) {
        let params = crate::ui_callbacks::read_params_from_window(window, &self.aa_counts);
        window.set_zoom_display_distance(sunlit_core::scene::camera::zoom_to_distance(
            params.camera.zoom,
        ));
        window.set_day_gamma_value(params.day_gamma);
        window.set_night_gamma_value(params.night_gamma);
        crate::ui_callbacks::update_solar_time_label(window);
        self.send(EngineCommand::UpdateParams(Box::new(params)));
        crate::time_bar::refresh(window);
    }
}

/// Build the engine event callback that feeds a Slint window.
///
/// The returned closure runs on the engine thread; everything it does to the
/// window goes through `invoke_from_event_loop`. `screens` is the window's own
/// monitor list, which a layout change replaces.
pub fn event_forwarder(
    window: &MainWindow,
    screens: &crate::displays::SharedMonitors,
    on_textures_ready: impl Fn() + Send + Sync + 'static,
) -> Arc<dyn Fn(EngineEvent) + Send + Sync> {
    let mailbox = Arc::new(PreviewMailbox::default());
    let weak = window.as_weak();
    let screens = Arc::clone(screens);
    let first_frame = AtomicBool::new(true);

    Arc::new(move |event| match event {
        EngineEvent::PreviewFrame {
            rgba,
            width,
            height,
            short_edge,
            instant,
        } => {
            *mailbox.slot.lock().expect("preview mailbox poisoned") = Some(Frame {
                rgba,
                width,
                height,
                short_edge,
                instant,
            });
            // One wake-up per burst: the closure below always takes whatever is
            // parked, so queueing a second one would only duplicate work.
            if mailbox.wake_pending.swap(true, Ordering::AcqRel) {
                return;
            }
            let mailbox = Arc::clone(&mailbox);
            let weak = weak.clone();
            let announce = first_frame.swap(false, Ordering::Relaxed);
            let _ = slint::invoke_from_event_loop(move || {
                mailbox.wake_pending.store(false, Ordering::Release);
                let parked = mailbox
                    .slot
                    .lock()
                    .expect("preview mailbox poisoned")
                    .take();
                if let (Some(frame), Some(win)) = (parked, weak.upgrade()) {
                    win.set_rendered_image(to_image(&frame));
                    show_framing(&win, &frame);
                    crate::time_bar::frame_shown(&win, frame.instant);
                    if announce {
                        println!("SIGNAL:first_frame_rendered");
                    }
                }
            });
        }
        EngineEvent::Status(text) => {
            crate::ipc::signal(&format!("loading_text {text}"));
            let weak = weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(win) = weak.upgrade() {
                    win.set_loading_text(text.into());
                }
            });
        }
        EngineEvent::AutoRefreshPaused(paused_by) => show_pause(&weak, paused_by.as_ref()),
        EngineEvent::TexturesReady => {
            on_textures_ready();
            let _ = slint::invoke_from_event_loop(crate::export::textures_ready);
        }
        EngineEvent::MonitorsChanged(monitors) => {
            // The count first, so the suite can wait for the reaction instead
            // of sleeping and hoping. In the voice of `wallpaper_set`.
            crate::ipc::signal(&format!("displays_changed monitors={}", monitors.len()));
            let weak = weak.clone();
            let screens = Arc::clone(&screens);
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(win) = weak.upgrade() {
                    // The stored anchor rather than the row the combo is on: a
                    // screen that was unplugged shows as automatic, and this is
                    // what puts its own row back when it returns.
                    let stored = sunlit_core::config::load_config().anchor_monitor;
                    crate::displays::replace_monitors(&win, &screens, monitors, &stored);
                }
            });
        }
        EngineEvent::WallpaperSet(Ok(note)) => {
            info!("wallpaper updated");
            // What the desktop could not do is not a failure and does not go to
            // the error path, but it is the one thing the person looking at
            // three identical screens wants to read.
            if !note.is_empty() {
                let weak = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(win) = weak.upgrade() {
                        win.set_loading_text(note.into());
                    }
                });
            }
            crate::ipc::signal("wallpaper_set");
        }
        EngineEvent::WallpaperSet(Err(e)) => {
            tracing::error!("wallpaper update failed: {e}");
            crate::ipc::signal("wallpaper_failed");
        }
        // The engine's own publish gate waits for the layer's first answer,
        // so no wallpaper the running app asks for needs this event. The
        // export sheet does, since its exports are not publishes; the
        // one-shot commands read it to say why a picture has no clouds.
        EngineEvent::CloudsSettled { .. } => {
            crate::export::CLOUDS.settled.store(true, Ordering::Relaxed);
            let _ = slint::invoke_from_event_loop(crate::export::clouds_settled);
        }
        EngineEvent::Excursion(state) => {
            let weak = weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(win) = weak.upgrade() {
                    crate::time_bar::excursion_changed(&win, state);
                }
            });
        }
    })
}

/// Show in the window what the auto-refresh waits for, or that it does not.
fn show_pause(window: &slint::Weak<MainWindow>, paused_by: Option<&Cover>) {
    let reason = paused_by.map_or_else(String::new, pause_reason);
    let window = window.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(win) = window.upgrade() {
            win.set_auto_refresh_pause_reason(reason.into());
        }
    });
}

/// Why the auto-refresh is paused, as the hover text says it.
fn pause_reason(cover: &Cover) -> String {
    let application = cover.application.as_deref().map_or_else(
        || "another application".to_owned(),
        |name| {
            let stem = name.len().saturating_sub(4);
            match name.get(stem..) {
                Some(end) if stem > 0 && end.eq_ignore_ascii_case(".exe") => {
                    name[..stem].to_owned()
                }
                _ => name.to_owned(),
            }
        },
    );
    match cover.signal {
        Signal::FullScreenState | Signal::Geometry | Signal::ExclusiveDirect3D => {
            format!("{application} is in full screen")
        }
        Signal::PresentationMode => "Windows is in presentation mode".to_owned(),
        Signal::IdleInhibited => format!("{application} is keeping the screen awake"),
    }
}

/// Copy a frame into a Slint image.
fn to_image(frame: &Frame) -> slint::Image {
    let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        &frame.rgba,
        frame.width,
        frame.height,
    );
    slint::Image::from_rgba8(buffer)
}

/// Tell the window how the frame it now shows was framed, so the frame guides
/// and the slow drag follow the frame on screen rather than the panel.
fn show_framing(window: &MainWindow, frame: &Frame) {
    let int = |value: u32| i32::try_from(value).unwrap_or(i32::MAX);
    window.set_frame_width(int(frame.width));
    window.set_frame_height(int(frame.height));
    window.set_frame_short_edge(frame.short_edge);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cover(application: Option<&str>, signal: Signal) -> Cover {
        Cover {
            application: application.map(str::to_owned),
            pid: None,
            monitor: None,
            signal,
        }
    }

    #[test]
    fn the_pause_reason_names_the_application_without_its_extension() {
        for (name, shown) in [("vlc.exe", "vlc"), ("VLC.EXE", "VLC"), ("vlc", "vlc")] {
            assert_eq!(
                pause_reason(&cover(Some(name), Signal::Geometry)),
                format!("{shown} is in full screen")
            );
        }
    }

    #[test]
    fn the_pause_reason_does_without_a_name() {
        assert_eq!(
            pause_reason(&cover(None, Signal::FullScreenState)),
            "another application is in full screen"
        );
    }

    #[test]
    fn an_idle_inhibitor_is_not_called_full_screen() {
        let reason = pause_reason(&cover(Some("vlc"), Signal::IdleInhibited));
        assert!(!reason.contains("full screen"), "{reason}");
        assert!(reason.contains("vlc"), "{reason}");
    }
}
