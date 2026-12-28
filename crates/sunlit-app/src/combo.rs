//! The combo box rows of the settings panel.

use slint::ComponentHandle;

use sunlit_core::config::{self, AppConfig};

use crate::MainWindow;
use crate::displays;

/// Every `ComboBox` index a config decides.
#[derive(Clone, Copy)]
pub struct ComboIndices {
    pub aa: i32,
    pub texture: i32,
    pub texture_resolution: i32,
    pub display_mode: i32,
    pub display_anchor: i32,
}

impl ComboIndices {
    /// The rows a config asks for.
    ///
    /// `texture_resolution` is passed rather than read off the config because
    /// the engine may have started at a width `--texture-resolution` chose.
    /// `screen_ids` is what the window's screen combo offers, which is where a
    /// stored anchor id becomes a row number, and an id this session does not
    /// have lands on the automatic row.
    pub fn of(
        config: &AppConfig,
        aa_counts: &[u32],
        texture_resolution: u32,
        screen_ids: &[String],
    ) -> Self {
        Self {
            aa: config::find_sample_count_index(aa_counts, config.sample_count),
            texture: config.texture_index,
            texture_resolution: config::find_texture_resolution_index(texture_resolution),
            display_mode: i32::try_from(config.display_mode.index()).unwrap_or_default(),
            display_anchor: displays::anchor_index(screen_ids, &config.anchor_monitor),
        }
    }

    /// The rows the window is on right now.
    ///
    /// What a caller that is changing one combo needs, so the second write
    /// puts every other combo back where it already was instead of reading a
    /// config the window may be ahead of.
    pub fn of_window(window: &MainWindow) -> Self {
        Self {
            aa: window.get_aa_index(),
            texture: window.get_texture_index(),
            texture_resolution: window.get_texture_resolution_index(),
            display_mode: window.get_display_mode_index(),
            display_anchor: window.get_display_anchor_index(),
        }
    }

    fn apply_to(self, window: &MainWindow) {
        window.set_aa_index(self.aa);
        window.set_texture_index(self.texture);
        window.set_texture_resolution_index(self.texture_resolution);
        window.set_display_mode_index(self.display_mode);
        window.set_display_anchor_index(self.display_anchor);
    }
}

/// Set the `ComboBox` indices now, and again once Slint has processed the
/// model changes made in this turn, which can move them.
///
/// The second write is the one that sticks. The first is what a push of the
/// window's scene in the same turn reads, as the startup's and load-defaults'
/// do: the sample count and the texture mode are combo rows.
pub fn set_combobox_indices(window_weak: &slint::Weak<MainWindow>, indices: ComboIndices) {
    if let Some(win) = window_weak.upgrade() {
        indices.apply_to(&win);
    }
    let weak = window_weak.clone();
    slint::invoke_from_event_loop(move || {
        if let Some(win) = weak.upgrade() {
            indices.apply_to(&win);
            win.window().request_redraw();
        }
    })
    .ok();
}
