//! GPU integration tests for the full render pipeline (vertex + fragment shaders).
//!
//! Tests the production `sphere.wgsl` and `blend.wgsl` shaders end-to-end,
//! rendering to a small offscreen texture and asserting behavioral invariants.

#[path = "../support/mod.rs"]
mod support;

mod basics;
mod bc7;
mod clouds;
mod color;
mod common;
mod context;
mod cube;
mod ocean_color;
mod pack_tiles;
mod panorama;
mod shading;
mod shared_rules;
mod shells;
mod tiles;
mod uniforms;
mod water;
