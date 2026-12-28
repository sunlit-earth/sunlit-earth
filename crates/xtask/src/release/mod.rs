//! What `dist`, `bundle` and the other release commands share: the platforms a
//! release is for, the record written beside a build, and how a render proves
//! that a bundle finds its textures.

pub mod platform;
pub mod record;
pub mod render;
