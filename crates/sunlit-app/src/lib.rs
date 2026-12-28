pub mod about;
pub mod activation;
pub mod autostart;
pub mod camera_controls;
pub mod displays;
pub mod engine_client;
pub mod events;
pub mod export;
pub mod full_screen;
pub mod geometry;
pub mod install;
pub mod ipc;
pub mod menu;
pub mod mouse_math;
pub mod open;
pub mod session_end;
pub mod time_bar;
pub mod tray;
pub mod ui_callbacks;
pub mod update;
pub mod viewport;
pub mod window_state;

mod app;
mod auto_refresh;
mod camera_callbacks;
mod cli;
mod combo;
mod convert;
mod datetime_fields;
mod headless;
mod logging;
mod percent;
mod signals;
mod startup;
mod window_bridge;

pub use app::run;

pub use sunlit_ui::*;

/// The scratch-directory helper, shared with the other crates' tests.
///
/// `sunlit_platform::test_support` is `#[cfg(test)]`, so it is not on the library's
/// public surface; the file is taken by path the same way the integration
/// targets take it.
#[cfg(test)]
#[path = "../../sunlit-platform/src/test_support.rs"]
mod test_support;
