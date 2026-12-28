//! The Slint shell's side of the engine boundary: the channel the UI sends its
//! commands over, and what this run knows about the engine behind it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crossbeam_channel::Sender;

use sunlit_core::engine::{EngineCommand, ExportError};
use sunlit_core::memory_report::MemoryReport;

use crate::MainWindow;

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
