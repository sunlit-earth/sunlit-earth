//! GPU integration tests for the full render pipeline (vertex + fragment shaders).
//!
//! Tests the production `sphere.wgsl` and `blend.wgsl` shaders end-to-end,
//! rendering to a small offscreen texture and asserting behavioral invariants.

#[path = "../common/mod.rs"]
mod common;

mod basics;
mod clouds;
mod color;
mod context;
mod cube;
mod ocean_color;
mod pack_tiles;
mod panorama;
mod shared_rules;
mod shells;
mod tiles;
mod uniforms;
mod water;
