//! The Win32 and COM half of the wallpaper path: `IDesktopWallpaper`, which
//! sets one screen's picture, and the `SystemParametersInfoW` call that makes a
//! file the whole session's.

use std::path::{Path, PathBuf};

use tracing::{debug, info, warn};
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SPI_SETDESKWALLPAPER, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SystemParametersInfoW,
};

use super::{Painted, begin_publication};
use crate::display::windows::shell;

/// The names the two setters that take no monitor go by in the record of what
/// may be on a disconnected one.
const SYSTEM_PARAMETERS: &str = "system-parameters";
const SPAN: &str = "span";

/// Make a finished job the Windows desktop's wallpaper.
///
/// A session with one monitor keeps `SystemParametersInfoW` and the registry
/// style write exactly as they were, so the one configuration that is
/// regression-tested on every desktop and in the Hyper-V guest does not move.
/// Everything beyond one screen goes through `IDesktopWallpaper`, which is the
/// only interface that can address a monitor.
///
/// Addressing one needs the device path the monitor query maps onto it, and that
/// mapping is a rectangle comparison nothing guarantees: `GetMonitorRECT`
/// and `rcMonitor` disagreeing under mixed DPI would leave every screen holding
/// the `szDevice` name it came in with, which the shell does not take. Three
/// answers follow, and none of them is failing the publish. A screen with no
/// device path keeps the wallpaper it has and the note says which. A screen the
/// shell refuses costs that screen alone, because an unplug between the
/// enumeration and the call looks exactly like that from here and the screens
/// still there should not pay for it. And where *no* screen could be addressed,
/// this falls back to the single-monitor path with the anchor's picture: that is
/// what every session did before this feature, and losing the primary's
/// wallpaper on a configuration nobody has verified is the worst outcome
/// available.
pub(crate) fn set_wallpaper_job(
    job: &crate::wallpaper::sink::WallpaperJob,
) -> Result<String, String> {
    use crate::display::layout::DisplayMode;

    let spanning = job.mode == DisplayMode::AcrossScreens;
    let screen_ids = || -> Vec<String> { job.monitors.iter().map(|m| m.id.clone()).collect() };
    let mut publication = begin_publication()?;

    if job.monitors.len() <= 1 {
        let frame = job.anchor_image()?;
        let path = publication.write("0", &frame.pixels, frame.width, frame.height)?;
        let handover = publication.commit(
            screen_ids(),
            Painted::every(screen_ids(), SYSTEM_PARAMETERS),
        )?;
        set_wallpaper(&path)?;
        handover.confirm();
        return Ok(String::new());
    }

    if spanning {
        let canvas = job
            .canvas()
            .ok_or_else(|| "a view across the screens was asked for without a canvas".to_owned())?;
        let path = publication.write("canvas", &canvas.pixels, canvas.width, canvas.height)?;
        let handover = publication.commit(screen_ids(), Painted::every(screen_ids(), SPAN))?;
        let api = shell::DesktopWallpaperApi::open()?;
        // Windows does the cutting: one file instead of one per screen, and the
        // path it keeps consistent by itself when a monitor is unplugged.
        api.set_position(shell::Position::Span)?;
        api.set(None, &path)?;
        handover.confirm();
        info!(path = %path.display(), "spanned the wallpaper across every monitor");
        return Ok(String::new());
    }

    let written = publication.write_job(job)?;
    let anchor_path = written.anchor;
    // A screen with no picture is one this mode does not paint, and it is left
    // holding whatever it already had.
    let images: Vec<(&crate::display::Monitor, PathBuf)> = job
        .monitors
        .iter()
        .zip(written.paths)
        .filter_map(|(monitor, path)| path.map(|path| (monitor, path)))
        .collect();
    // Every screen, since the fallback below paints them all.
    let handover = publication.commit(screen_ids(), Painted::only(screen_ids()))?;

    let api = shell::DesktopWallpaperApi::open()?;
    api.set_position(shell::Position::Fill)?;
    let mut unaddressed = Vec::new();
    let mut refused = Vec::new();
    let mut painted = Vec::new();
    for (monitor, path) in &images {
        if !is_device_path(&monitor.id) {
            unaddressed.push(monitor.label.clone());
            continue;
        }
        match api.set(Some(&monitor.id), path) {
            Ok(()) => painted.push(monitor.id.clone()),
            Err(e) => {
                warn!(
                    monitor = %monitor.label,
                    error = %e,
                    "the shell would not take this screen's wallpaper"
                );
                refused.push(monitor.label.clone());
            }
        }
    }

    if painted.is_empty() {
        let path =
            anchor_path.ok_or_else(|| "this publish has no image for its own anchor".to_owned())?;
        set_wallpaper(&path)?;
        handover.confirm_as(Painted::every(screen_ids(), SYSTEM_PARAMETERS));
        let anchor = job
            .anchor_monitor()
            .map_or("the anchor", |m| m.label.as_str());
        return Ok(format!(
            "Windows would not take a wallpaper for any screen by name, so every \
             screen got {anchor}'s picture the way they all did before"
        ));
    }

    info!(screens = painted.len(), "set a wallpaper per monitor");
    handover.confirm_as(Painted::only(painted));
    let mut notes = Vec::new();
    if !unaddressed.is_empty() {
        notes.push(format!(
            "Windows named no device for {}, so those screens kept the wallpaper they had",
            unaddressed.join(", ")
        ));
    }
    if !refused.is_empty() {
        notes.push(format!(
            "Windows would not take a wallpaper for {}, which is what a screen \
             unplugged since the layout was read looks like from here",
            refused.join(", ")
        ));
    }
    Ok(notes.join("; "))
}

/// Whether a monitor id is one `IDesktopWallpaper` will take.
///
/// Every id starts life as `szDevice` (`\\.\DISPLAY1`) and
/// `display::windows` replaces the ones the shell could be matched to with the
/// device path it addresses that screen by. So an id still in the
/// `\\.\` shape is one the mapping did not reach, and giving it to
/// `SetWallpaper` addresses nothing at all: the interface takes the path, and a
/// display device name is not one.
fn is_device_path(id: &str) -> bool {
    !id.is_empty() && !id.starts_with(r"\\.\")
}

/// Set the wallpaper display style to "Fill" (style 10, tile 0) via the
/// registry keys `HKCU\Control Panel\Desktop\WallpaperStyle` and
/// `HKCU\Control Panel\Desktop\TileWallpaper`.
fn ensure_fill_style() -> Result<(), String> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};

    debug!("setting Fill wallpaper style");

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu
        .open_subkey_with_flags("Control Panel\\Desktop", KEY_SET_VALUE)
        .map_err(|e| format!("Failed to open Desktop registry key: {e}"))?;

    key.set_value("WallpaperStyle", &"10")
        .map_err(|e| format!("Failed to set WallpaperStyle: {e}"))?;
    key.set_value("TileWallpaper", &"0")
        .map_err(|e| format!("Failed to set TileWallpaper: {e}"))?;

    Ok(())
}

/// Set the given image file as the Windows desktop wallpaper.
///
/// Verifies the file exists and is non-empty, sets "Fill" display style,
/// then calls `SystemParametersInfoW` with `SPI_SETDESKWALLPAPER`.
pub(crate) fn set_wallpaper(path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;

    let metadata = std::fs::metadata(path).map_err(|e| format!("Wallpaper file not found: {e}"))?;
    if metadata.len() == 0 {
        return Err("Wallpaper file is empty".to_owned());
    }

    let abs_path =
        std::fs::canonicalize(path).map_err(|e| format!("Failed to canonicalize path: {e}"))?;

    ensure_fill_style()?;

    info!(path = %abs_path.display(), "applying wallpaper via SystemParametersInfoW");

    let mut wide_path: Vec<u16> = abs_path.as_os_str().encode_wide().collect();
    // Strip the \\?\ prefix that canonicalize adds on Windows
    let unc_prefix: [u16; 4] = [
        u16::from(b'\\'),
        u16::from(b'\\'),
        u16::from(b'?'),
        u16::from(b'\\'),
    ];
    if wide_path.starts_with(&unc_prefix) {
        wide_path = wide_path[4..].to_vec();
    }
    wide_path.push(0); // null terminator

    // SAFETY: wide_path is a valid null-terminated UTF-16 string pointing to
    // an existing, non-empty file. SystemParametersInfoW with SPI_SETDESKWALLPAPER
    // reads the string and sets the wallpaper. SPIF_UPDATEINIFILE persists the
    // setting across reboots; SPIF_SENDCHANGE notifies other windows.
    #[allow(unsafe_code)]
    let result = unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            wide_path.as_mut_ptr().cast(),
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
    };

    if result == 0 {
        // SAFETY: GetLastError is a trivial Win32 function that reads the
        // calling thread's last-error code. No preconditions.
        #[allow(unsafe_code)]
        let err = unsafe { GetLastError() };
        return Err(format!("SystemParametersInfoW failed (error code {err})"));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_display_device_name_is_not_something_the_shell_can_be_given() {
        assert!(!is_device_path(r"\\.\DISPLAY1"));
        assert!(!is_device_path(""));
        assert!(is_device_path(
            r"\\?\DISPLAY#GSM5B09#5&d0e4e51&0&UID4353#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}"
        ));
    }

    #[test]
    fn set_wallpaper_rejects_a_file_it_cannot_hand_over() {
        assert!(
            set_wallpaper(Path::new(r"C:\nonexistent\fake_wallpaper.png")).is_err(),
            "a file that is not there is not a wallpaper"
        );

        let scratch = crate::test_support::ScratchDir::new("wallpaper_empty_file");
        let empty_file = scratch.join("empty.png");
        std::fs::write(&empty_file, b"").unwrap();
        assert!(
            set_wallpaper(&empty_file).is_err(),
            "an empty file is not a wallpaper"
        );
    }
}
