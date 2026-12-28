//! Being told that the display layout moved, rather than finding out later.
//!
//! One watcher per process, waiting for the platform's own notification and
//! calling a closure once per hint: on a thread of its own on Windows and Linux,
//! on the main thread's run loop on macOS. It has no opinion about what a hint
//! means: whether anything actually changed is settled by asking
//! [`super::monitors`] again, which is the engine's job and not this module's.
//!
//! Nothing already in the process could be reused. winit selects `RandR` input on
//! the root for its own monitor cache and surfaces no event for it, and handles
//! `WM_SETTINGCHANGE` for the theme and nothing for `WM_DISPLAYCHANGE`; Slint
//! has no monitor API at all. So the subscription has to be the program's own,
//! and it has to live somewhere that exists whether or not a window does. That
//! is the same conclusion `session_end.rs` in the app reached for the shutdown
//! messages, and the Windows half here has the same shape as a result.
//!
//! A watcher that cannot start is not an error: the monitor list is re-queried
//! on every publish either way.

use std::sync::Arc;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

/// Called once per hint the platform gives, on the thread it arrives on.
///
/// It may run for changes that turn out to be nothing, so a consumer has to be
/// cheap about a hint that leads nowhere.
pub type NotifyFn = Arc<dyn Fn() + Send + Sync>;

#[cfg(target_os = "linux")]
pub use linux::{Watcher, start};
#[cfg(target_os = "macos")]
pub use macos::{Watcher, start};
#[cfg(windows)]
pub use windows::{Watcher, start};

/// `RandR` on Linux, `WM_DISPLAYCHANGE` on Windows,
/// `CGDisplayRegisterReconfigurationCallback` on macOS, and nothing anywhere
/// else.
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
#[derive(Debug)]
pub struct Watcher;

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
impl Watcher {
    pub fn stop(self) {}
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn start(_notify: NotifyFn) -> Option<Watcher> {
    tracing::debug!("this platform has no way to watch the displays");
    None
}
