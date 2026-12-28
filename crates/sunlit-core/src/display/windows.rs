//! Windows: the monitor query, and the device paths the shell addresses a
//! screen by.

use std::ptr;

use tracing::debug;
use windows_sys::Win32::Foundation::{LPARAM, RECT, TRUE};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
use windows_sys::core::BOOL;

use super::{Monitor, Output};

/// `IDesktopWallpaper` behind a small safe wrapper.
///
/// The COM interface is the only way to address one monitor:
/// `SystemParametersInfoW` sets the wallpaper of a whole session and has no
/// parameter for which screen. It is Windows 8 and later, which is everything
/// this ships to.
///
/// Every call is `unsafe` in the generated bindings and every one of them is
/// wrapped here, so the rest of the module never writes `unsafe` and the
/// invariants are argued once each rather than at every call site.
pub(crate) mod shell;

/// Every monitor, or `None` where Windows would not list them.
pub(super) fn monitors() -> Option<Vec<Monitor>> {
    match enumerate_monitors() {
        Ok(monitors) => Some(monitors),
        Err(e) => {
            tracing::warn!(error = %e, "cannot enumerate the monitors");
            None
        }
    }
}

/// Windows has no display server to describe its outputs.
pub(super) fn outputs() -> Option<Vec<Output>> {
    None
}

/// Declare this process per-monitor DPI aware, once, before anything asks Win32
/// where a monitor is.
///
/// `rcMonitor` is in virtual-screen coordinates, and those are physical pixels
/// only for a per-monitor aware process; a DPI-unaware one is handed the
/// virtualized rectangle instead, so under mixed scaling every monitor's size
/// and position would be wrong. winit does set
/// `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2`, but only from `EventLoop::new`,
/// which is reached when the main window is built and never at all in a
/// headless run: `sunlit-earth displays` and `render` create no window, and
/// `displays` is precisely the command that exists to report these rectangles.
/// So the declaration is made here rather than left to whoever creates a window
/// first.
///
/// Idempotent by construction. A process whose awareness is already set refuses
/// the call with `ERROR_ACCESS_DENIED`, which is the case where winit got here
/// first and is the outcome this wants either way, so the return value is not an
/// error to report.
pub(crate) fn ensure_dpi_awareness() {
    use std::sync::Once;

    use windows_sys::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
    };

    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: SetProcessDpiAwarenessContext takes one of the predefined
        // pseudo-handles by value and touches nothing of ours. It is safe to
        // call on any thread and at any time; it merely fails where the
        // awareness is already set.
        #[allow(unsafe_code)]
        let set =
            unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        debug!(
            already_aware = set == 0,
            "declared this process per-monitor DPI aware"
        );
    });
}

/// One monitor as `GetMonitorInfoW` describes it.
pub(crate) struct ActiveMonitor {
    /// `szDevice`, `\\.\DISPLAY1`.
    pub(crate) device: String,
    /// `rcMonitor`, in virtual-screen coordinates, which are physical pixels
    /// for a per-monitor DPI aware process; see `docs/platforms.md` for what
    /// makes this one aware.
    pub(crate) rect: RECT,
    pub(crate) primary: bool,
}

/// Every active monitor, from `EnumDisplayMonitors` and `GetMonitorInfoW`.
///
/// Only Win32, so a caller that must not open COM on its thread can ask too.
pub(crate) fn active_monitors() -> Result<Vec<ActiveMonitor>, String> {
    #[allow(unsafe_code)]
    unsafe extern "system" fn collect(
        hmonitor: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        // SAFETY: lparam is the &mut Vec<HMONITOR> passed below, and this
        // callback runs synchronously on that thread inside
        // EnumDisplayMonitors, while the Vec is borrowed for nothing else.
        #[allow(unsafe_code)]
        let handles = unsafe { &mut *(lparam as *mut Vec<HMONITOR>) };
        handles.push(hmonitor);
        TRUE
    }

    ensure_dpi_awareness();
    let mut handles: Vec<HMONITOR> = Vec::new();
    // SAFETY: a null HDC and clip rectangle enumerate every monitor. The
    // callback gets a pointer to `handles`, which outlives the call, and runs
    // only before EnumDisplayMonitors returns.
    #[allow(unsafe_code)]
    let ok = unsafe {
        EnumDisplayMonitors(
            ptr::null_mut(),
            ptr::null(),
            Some(collect),
            (&raw mut handles) as LPARAM,
        )
    };
    if ok == 0 {
        return Err("EnumDisplayMonitors failed".to_owned());
    }
    Ok(handles.into_iter().filter_map(describe).collect())
}

/// What `hmonitor` is, or `None` for one that went away since it was listed.
fn describe(hmonitor: HMONITOR) -> Option<ActiveMonitor> {
    // SAFETY: MONITORINFOEXW is a plain C struct of integers, for which all
    // zeros is a valid value.
    #[allow(unsafe_code)]
    let mut info: MONITORINFOEXW = unsafe { std::mem::zeroed() };
    info.monitorInfo.cbSize = u32::try_from(size_of::<MONITORINFOEXW>()).unwrap_or(0);
    // SAFETY: hmonitor comes from EnumDisplayMonitors, and info is a
    // MONITORINFOEXW with cbSize set to its size, which GetMonitorInfoW fills
    // as the extended structure.
    #[allow(unsafe_code)]
    let ok = unsafe { GetMonitorInfoW(hmonitor, (&raw mut info).cast::<MONITORINFO>()) };
    (ok != 0).then(|| ActiveMonitor {
        device: wide_to_string(&info.szDevice),
        rect: info.monitorInfo.rcMonitor,
        primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
    })
}

/// Every monitor Windows has, with the rectangle each occupies.
///
/// The `id` is `szDevice` until [`adopt_device_paths`] can improve on it:
/// `IDesktopWallpaper` addresses a monitor by a device path that survives a
/// reboot, and `szDevice` does not.
#[expect(
    clippy::cast_sign_loss,
    reason = "a monitor rectangle arrives in Win32's signed pixels and a Monitor holds unsigned extents"
)]
fn enumerate_monitors() -> Result<Vec<Monitor>, String> {
    let mut monitors: Vec<Monitor> = active_monitors()?
        .into_iter()
        .enumerate()
        .map(
            |(
                index,
                ActiveMonitor {
                    device,
                    rect,
                    primary,
                },
            )| Monitor {
                label: display_label(&device, index),
                id: device,
                x: rect.left,
                y: rect.top,
                width: (rect.right - rect.left) as u32,
                height: (rect.bottom - rect.top) as u32,
                primary,
            },
        )
        .collect();
    adopt_device_paths(&mut monitors);
    debug!(count = monitors.len(), "enumerated the monitors");
    Ok(monitors)
}

/// Replace each monitor's id with the device path the shell addresses it by.
///
/// The two enumerations have no key in common, so the rectangle is the join:
/// `GetMonitorRECT` and `rcMonitor` describe the same screen in the same
/// coordinates. Mirrored monitors are two entries with one rectangle, and each
/// path takes the first monitor not already claimed, which keeps the mapping a
/// bijection where a rectangle alone would be ambiguous.
///
/// A failure anywhere leaves `szDevice` in place. That is a name the shell will
/// not take, so a publish that needs to address a monitor says so rather than
/// setting the wrong screen's wallpaper.
fn adopt_device_paths(monitors: &mut [Monitor]) {
    let api = match shell::DesktopWallpaperApi::open() {
        Ok(api) => api,
        Err(e) => {
            debug!(error = %e, "no shell wallpaper interface; keeping the display device names");
            return;
        }
    };
    let paths = match api.monitor_paths() {
        Ok(paths) => paths,
        Err(e) => {
            debug!(error = %e, "the shell listed no monitor device paths");
            return;
        }
    };
    let placed = paths
        .into_iter()
        .filter_map(|path| api.monitor_rect(&path).ok().map(|rect| (path, rect)));
    assign_device_paths(monitors, placed);
}

/// Give each monitor the device path whose rectangle is its own.
///
/// An empty path is skipped. The shell can list one carrying a monitor's
/// rectangle beside that monitor's real path, whose own rectangle it then
/// cannot read, and an empty id addresses nothing, so the monitor keeps its
/// display device name instead.
fn assign_device_paths(
    monitors: &mut [Monitor],
    placed: impl IntoIterator<Item = (String, (i32, i32, i32, i32))>,
) {
    let mut claimed = vec![false; monitors.len()];
    for (path, (left, top, right, bottom)) in placed {
        if path.is_empty() {
            continue;
        }
        let matched = monitors.iter().enumerate().position(|(index, monitor)| {
            !claimed[index]
                && monitor.x == left
                && monitor.y == top
                && i64::from(monitor.width) == i64::from(right) - i64::from(left)
                && i64::from(monitor.height) == i64::from(bottom) - i64::from(top)
        });
        if let Some(index) = matched {
            claimed[index] = true;
            monitors[index].id = path;
        }
    }
}

/// A null-terminated fixed-width UTF-16 field as a `String`.
fn wide_to_string(field: &[u16]) -> String {
    let end = field.iter().position(|&c| c == 0).unwrap_or(field.len());
    String::from_utf16_lossy(&field[..end])
}

/// What to call a Windows monitor in the main window.
///
/// `\\.\DISPLAY2` is what Windows answers with and is not what its own display
/// settings show anybody, so the digit is lifted out of it and the position in
/// the enumeration stands in where there is no digit to lift.
fn display_label(device: &str, index: usize) -> String {
    let number = device
        .rsplit('\\')
        .next()
        .and_then(|name| name.strip_prefix("DISPLAY"))
        .and_then(|digits| digits.parse::<u32>().ok());
    match number {
        Some(number) => format!("Display {number}"),
        None => format!("Display {}", index + 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Windows half of the platform seam, asserted against whatever this
    /// machine has: shape rather than values, because the values are the
    /// machine's.
    ///
    /// One enumeration, not three: on Windows an enumeration is
    /// `EnumDisplayMonitors`, a `GetMonitorInfoW` per monitor, and a COM object
    /// opened for the device paths.
    #[test]
    fn every_monitor_is_enumerated_with_a_rectangle_and_one_of_them_is_primary() {
        let monitors = enumerate_monitors().expect("Windows can enumerate its monitors");
        assert!(!monitors.is_empty(), "a desktop session has a monitor");
        for monitor in &monitors {
            assert!(
                monitor.width > 0 && monitor.height > 0,
                "a monitor with no pixels: {monitor:?}"
            );
            assert!(!monitor.id.is_empty(), "nothing to address: {monitor:?}");
            assert!(monitor.label.starts_with("Display "), "{monitor:?}");
        }
        assert_eq!(
            monitors.iter().filter(|m| m.primary).count(),
            1,
            "Windows marks exactly one monitor primary: {monitors:?}"
        );
        let primary = monitors.iter().find(|m| m.primary).unwrap();
        assert!(
            primary.width >= 640 && primary.height >= 480,
            "a desktop nobody could use: {primary:?}"
        );
    }

    #[test]
    fn a_display_device_is_labeled_by_its_own_number() {
        assert_eq!(display_label(r"\\.\DISPLAY2", 0), "Display 2");
        // A device path with no number to lift falls back to where it came in
        // the enumeration rather than to a name that addresses nothing.
        assert_eq!(display_label("", 3), "Display 4");
        assert_eq!(display_label(r"\\.\WEIRD", 0), "Display 1");
    }

    #[test]
    fn a_fixed_width_device_field_stops_at_its_terminator() {
        let mut field = [0u16; 32];
        for (slot, c) in field.iter_mut().zip("ok".encode_utf16()) {
            *slot = c;
        }
        assert_eq!(wide_to_string(&field), "ok");
        assert_eq!(wide_to_string(&[]), "");
    }

    fn monitor(device: &str, x: i32, width: u32) -> Monitor {
        Monitor {
            id: device.to_owned(),
            label: display_label(device, 0),
            x,
            y: 0,
            width,
            height: 1440,
            primary: x == 0,
        }
    }

    #[test]
    fn each_monitor_takes_the_device_path_with_its_rectangle() {
        let mut monitors = [
            monitor(r"\\.\DISPLAY1", 0, 3440),
            monitor(r"\\.\DISPLAY2", 3440, 2560),
        ];
        assign_device_paths(
            &mut monitors,
            [
                (r"\\?\DISPLAY#B".to_owned(), (3440, 0, 6000, 1440)),
                (r"\\?\DISPLAY#A".to_owned(), (0, 0, 3440, 1440)),
            ],
        );
        assert_eq!(monitors[0].id, r"\\?\DISPLAY#A");
        assert_eq!(monitors[1].id, r"\\?\DISPLAY#B");
    }

    #[test]
    fn an_empty_device_path_is_not_taken() {
        let mut monitors = [monitor(r"\\.\DISPLAY1", 0, 3440)];
        assign_device_paths(&mut monitors, [(String::new(), (0, 0, 3440, 1440))]);
        assert_eq!(
            monitors[0].id, r"\\.\DISPLAY1",
            "an empty path addresses nothing, so the display device name stays"
        );
    }
}
