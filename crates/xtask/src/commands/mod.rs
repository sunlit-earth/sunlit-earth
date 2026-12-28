//! The user-facing commands, one module per subcommand.
//!
//! What several commands need lives in the modules below them (`host`, `store`,
//! `provider`, `guest`, `session`, `release`), which import nothing from here,
//! and everything effectful goes through `runner::Runner`.

pub mod bake_icon;
pub mod bake_licenses;
pub mod bake_stars;
pub mod build_hyperv;
pub mod build_image;
pub mod build_layer;
pub mod build_watch;
pub mod bundle;
pub mod dist;
pub mod doctor;
pub mod e2e;
pub mod installer;
pub mod manifests;
pub mod setup;
pub mod status;
pub mod sweep;
pub mod teardown;
pub mod vm;
