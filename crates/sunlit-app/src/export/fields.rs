//! What the sheet's fields offer and what they come to: the sizes, the levels,
//! and the path an export is written to.

use std::path::{Path, PathBuf};

use sunlit_core::config::ExportFormat;
use sunlit_core::display::Monitor;

/// The PNG deflate levels the sheet offers. Level 4 is left out: on the
/// renders measured it was never smaller than level 3 and always slower
/// (`docs/plans/2026-11-08-export-image-research.md`, Measurements).
pub const PNG_LEVELS: [u8; 8] = [1, 2, 3, 5, 6, 7, 8, 9];

/// The common sizes the Size list offers after the main display's.
const COMMON_SIZES: [(u32, u32); 9] = [
    (1920, 1080),
    (2560, 1440),
    (3840, 2160),
    (5120, 2880),
    (7680, 4320),
    (2560, 1600),
    (3440, 1440),
    (1290, 2796),
    (2048, 2048),
];

/// The size an export starts from with no monitor and no saved size.
pub(super) const FALLBACK_SIZE: (u32, u32) = (1920, 1080);

/// The long edge of the thumbnail.
const THUMBNAIL_EDGE: u32 = 200;

/// The file name an export starts with before the first one.
const DEFAULT_NAME: &str = "sunlit-earth";

/// One entry of the Size list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preset {
    pub label: String,
    /// `None` for Custom, the last entry.
    pub size: Option<(u32, u32)>,
}

/// The Size list: the main display's size first, the anchor the preview is
/// framed for; then the common sizes but the one that equals it; then Custom.
/// Other monitors are not listed.
///
/// :param monitors: the session's monitors
/// :param anchor: the stored anchor monitor's id, or `None` for the primary
/// :returns: the list, Custom last
#[must_use]
pub fn presets(monitors: &[Monitor], anchor: Option<&str>) -> Vec<Preset> {
    let main = sunlit_core::display::layout::resolve_anchor(monitors, anchor)
        .map(|anchor| (monitors[anchor.index].width, monitors[anchor.index].height))
        .filter(|&(width, height)| width > 0 && height > 0);
    main.into_iter()
        .chain(COMMON_SIZES.into_iter().filter(|&size| Some(size) != main))
        .map(|(width, height)| Preset {
            label: format!("{width} × {height}"),
            size: Some((width, height)),
        })
        .chain(std::iter::once(Preset {
            label: "Custom".to_owned(),
            size: None,
        }))
        .collect()
}

/// The entry of `presets` that is `size`, or Custom.
#[must_use]
pub fn preset_index(presets: &[Preset], size: (u32, u32)) -> usize {
    presets
        .iter()
        .position(|preset| preset.size == Some(size))
        .unwrap_or(presets.len().saturating_sub(1))
}

/// The format a recognized extension of `path` names: `png`, `jpg` or
/// `jpeg` in any case.
#[must_use]
pub fn format_of_path(path: &str) -> Option<ExportFormat> {
    let extension = Path::new(path).extension()?.to_str()?;
    if extension.eq_ignore_ascii_case("png") {
        Some(ExportFormat::Png)
    } else if extension.eq_ignore_ascii_case("jpg") || extension.eq_ignore_ascii_case("jpeg") {
        Some(ExportFormat::Jpeg)
    } else {
        None
    }
}

/// The extension a file of `format` is given.
#[must_use]
pub fn extension_of(format: ExportFormat) -> &'static str {
    match format {
        ExportFormat::Png => "png",
        ExportFormat::Jpeg => "jpg",
    }
}

/// `path` with a recognized extension of another format replaced by
/// `format`'s, for the path field when the format is chosen. A path with no
/// recognized extension, or with `format`'s own in any spelling, is left as
/// it is.
#[must_use]
pub fn with_format(path: &str, format: ExportFormat) -> String {
    match format_of_path(path) {
        Some(found) if found != format => {
            let stem_len = path.len() - Path::new(path).extension().map_or(0, std::ffi::OsStr::len);
            format!("{}{}", &path[..stem_len], extension_of(format))
        }
        _ => path.to_owned(),
    }
}

/// The file an export of `format` to the path typed as `path` writes: the
/// path as it is when its extension is `format`'s, with the extension
/// replaced when it is the other format's, and with `format`'s appended
/// otherwise. A trailing dot is not an extension.
#[must_use]
pub fn export_target(path: &str, format: ExportFormat) -> PathBuf {
    let path = path.trim();
    match format_of_path(path) {
        Some(found) if found == format => PathBuf::from(path),
        Some(_) => PathBuf::from(with_format(path, format)),
        None => PathBuf::from(format!(
            "{}.{}",
            path.strip_suffix('.').unwrap_or(path),
            extension_of(format)
        )),
    }
}

/// What is wrong with exporting to `target`, if anything: a relative path or
/// a folder that does not exist.
pub fn check_target(target: &Path) -> Result<(), String> {
    if !target.is_absolute() {
        return Err("Type a full path, starting from a drive or the root folder.".to_owned());
    }
    match target.parent() {
        Some(folder) if folder.is_dir() => Ok(()),
        Some(folder) => Err(format!("The folder {} does not exist.", folder.display())),
        None => Err("Type a file name after the folder.".to_owned()),
    }
}

/// The path the field and the save dialog start from: the remembered one
/// where its folder still exists, else the remembered name in `fallback`, or
/// `sunlit-earth` there before the first export, with `format`'s extension.
///
/// :param stored: `export_path` from the config, without an extension
/// :param fallback: where to start when the remembered folder is gone
/// :param format: the format whose extension the name is given
#[must_use]
pub fn starting_path(stored: &str, fallback: &Path, format: ExportFormat) -> String {
    let stored = Path::new(stored.trim());
    let path = match (stored.parent(), stored.file_name()) {
        (Some(folder), Some(_)) if folder.is_dir() && stored.is_absolute() => stored.to_path_buf(),
        (_, Some(name)) => fallback.join(name),
        _ => fallback.join(DEFAULT_NAME),
    };
    format!("{}.{}", path.display(), extension_of(format))
}

/// `path` as the config remembers it: without a recognized extension.
#[must_use]
pub fn stored_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    if format_of_path(&text).is_some() {
        path.with_extension("").to_string_lossy().into_owned()
    } else {
        text.into_owned()
    }
}

/// The size of a thumbnail of an export of `size`: [`THUMBNAIL_EDGE`] on
/// its long edge.
#[must_use]
pub fn thumbnail_size((width, height): (u32, u32)) -> (u32, u32) {
    let long = u64::from(width.max(height));
    let scale = |side: u32| {
        u32::try_from((u64::from(side) * u64::from(THUMBNAIL_EDGE) + long / 2) / long)
            .unwrap_or(1)
            .max(1)
    };
    (scale(width), scale(height))
}

#[cfg(test)]
mod tests;
