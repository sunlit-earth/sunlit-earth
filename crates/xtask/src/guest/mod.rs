//! Work into and out of a guest: building the artifacts on the host, the job
//! scripts that run them inside, and the ssh/scp plumbing between the two.

pub mod artifacts;
pub mod build;
pub mod builder;
pub mod cargo_json;
pub mod handover;
pub mod job;
pub mod ssh;
pub mod textures;
pub mod toolchain;
