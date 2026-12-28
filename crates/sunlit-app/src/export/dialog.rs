//! The platform's save dialog, for the sheet's Browse button.

use std::time::{Duration, Instant};

use slint::ComponentHandle;
use tracing::warn;

use sunlit_core::config::{self, ExportFormat};

use super::fields::{export_target, format_of_path, stored_path};
use super::{Controller, format_at, format_index, with};
use crate::ExportState;

/// A save dialog that answers sooner than this did not open: nobody cancels
/// that fast.
const NO_PICKER: Duration = Duration::from_millis(300);

/// Ask where to save through the platform's dialog, parented on the main
/// window, starting from the path in the field.
pub(super) fn browse() {
    let Some((window, path, format)) = with(|c| {
        if c.dialog_open {
            return None;
        }
        let window = c.window()?;
        let state = window.global::<ExportState>();
        let format = format_at(state.get_format_index());
        let path = state.get_path().to_string();
        c.dialog_open = true;
        Some((window.clone_strong(), path, format))
    })
    .flatten() else {
        return;
    };
    let target = export_target(&path, format);
    let mut dialog = rfd::AsyncFileDialog::new().set_title("Export Image");
    if let Some(folder) = target.parent().filter(|folder| folder.is_dir()) {
        dialog = dialog.set_directory(folder);
    }
    if let Some(name) = target.file_name() {
        dialog = dialog.set_file_name(name.to_string_lossy());
    }
    let filters: [(ExportFormat, &str, &[&str]); 2] = [
        (ExportFormat::Png, "PNG image", &["png"]),
        (ExportFormat::Jpeg, "JPEG image", &["jpg", "jpeg"]),
    ];
    for (_, name, extensions) in filters.iter().filter(|(f, _, _)| *f == format) {
        dialog = dialog.add_filter(*name, extensions);
    }
    for (_, name, extensions) in filters.iter().filter(|(f, _, _)| *f != format) {
        dialog = dialog.add_filter(*name, extensions);
    }
    dialog = dialog.set_parent(&window.window().window_handle());
    let opened = Instant::now();
    let spawned = slint::spawn_local(async move {
        let picked = dialog.save_file().await;
        with(|c| {
            c.dialog_open = false;
            let Some(window) = c.window() else {
                return;
            };
            match picked {
                Some(file) => {
                    let picked = file.path().to_path_buf();
                    let text = picked.display().to_string();
                    let state = window.global::<ExportState>();
                    let format = format_of_path(&text)
                        .unwrap_or_else(|| format_at(state.get_format_index()));
                    let full = export_target(&text, format);
                    state.set_format_index(format_index(format));
                    state.set_path(full.display().to_string().into());
                    let mut stored = config::load_config();
                    stored.export_path = stored_path(&full);
                    config::save_config(&stored);
                    Controller::check_replace(&window);
                    c.changed(&window);
                }
                None if opened.elapsed() < NO_PICKER => {
                    warn!("the save dialog answered at once; no file picker is available");
                    Controller::show_status(
                        &window,
                        "No file picker opened. Type the path above.",
                        false,
                    );
                }
                None => {}
            }
        });
    });
    if let Err(e) = spawned {
        warn!("the save dialog could not be opened: {e}");
        with(|c| c.dialog_open = false);
    }
}
