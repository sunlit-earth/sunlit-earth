//! Headless Slint UI integration tests.
//!
//! These tests exercise property bindings, callback wiring, conditional
//! visibility, preset application, and default restoration using the
//! `i-slint-backend-testing` crate. No GPU or display is required.
#[path = "../../../sunlit-platform/src/test_support.rs"]
mod test_support;

mod support;

mod about;
mod bar_layout;
mod camera_panel;
mod config;
mod displays;
mod eclipse;
mod export;
mod full_screen;
mod guides;
mod held_keys;
mod hints;
mod menu;
mod ocean;
mod panel;
mod params;
mod resets;
mod shuttle;
mod sun_fixed;
mod time_bar;
mod update;
mod update_layout;

/// The sample counts the tests' adapter offers, in the AA combo box's order.
const AA_COUNTS: [u32; 4] = [1, 2, 4, 8];
