//! Headless core of Sunlit Earth.
//!
//! Everything in this crate must run without a window and without Slint: scene
//! math, asset loading, the wgpu pipeline, and (from Step 4 on) the engine that
//! owns them. The Slint shell in `sunlit-app` is one client of this crate.

pub mod assets;
pub mod clock;
pub mod color;
pub mod config;
pub mod engine;
pub mod geometry;
pub mod memory;
pub mod memory_report;
pub mod params;
pub mod renderer;
mod sample_count;
pub mod scene;
#[cfg(test)]
mod test_support;
mod thread_priority;
pub mod update;
pub mod wgpu_init;

pub use sunlit_platform::{
    cover, desktop, display, env_override, image_file, user_state, wallpaper,
};
