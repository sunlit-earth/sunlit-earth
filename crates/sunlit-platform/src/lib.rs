//! What Sunlit Earth asks of the operating system and of the user's files.
//!
//! The displays, the desktop wallpaper, whether another application covers the
//! desktop, where the user's folders are, and how a file is put in place. None
//! of it knows about the scene, the renderer or the engine, so the crate builds
//! and is tested without a graphics stack.

pub mod cover;
pub mod desktop;
pub mod display;
pub mod files;
pub mod image_file;
pub mod notify;
#[cfg(test)]
mod test_support;
pub mod user_state;
pub mod wallpaper;

/// Read an environment override, treating unset and blank values as absent.
///
/// Shared by every `SUNLIT_EARTH_*` knob that carries a value (paths, URLs,
/// intervals) so they all agree on what "not set" means. Presence-only flags
/// such as `SUNLIT_EARTH_NO_CLOUDS` do not use this and activate on any value.
pub fn env_override(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
}
