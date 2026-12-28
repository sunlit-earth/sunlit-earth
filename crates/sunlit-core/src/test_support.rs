//! Helpers shared by the library's own tests and by the integration targets.
//!
//! The library reaches it as a `#[cfg(test)]` module; the integration targets
//! reach the same file through a `#[path]` attribute,
//! so both sides name and clean up their scratch directories the same way.
//! Nothing here may depend on crate internals, because in an integration target
//! it is compiled outside the crate.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

#[path = "../../sunlit-platform/src/test_support.rs"]
mod scratch;
#[allow(unused_imports)]
pub use scratch::{ScratchDir, scratch_root};

/// The texture pipeline's committed fixture bake: cube faces of 16 texels,
/// lossless, for January and July, the night and the water mask, in the
/// layout the textures directory has.
///
/// No Rust JPEG XL encoder is in the dependency tree, so the tests read the
/// files the pipeline's own fixture test keeps equal to a fresh bake rather
/// than writing their own.
pub fn cube_fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/texture-pipeline/tests/fixtures/cube")
}

/// Lay the fixture bake out under `dir` as a complete cube texture set: the
/// first six months of the year from January's faces and the last six from
/// July's, the night and the mask as they are.
pub fn write_cube_fixture(dir: &Path) {
    let source = cube_fixture_dir();
    for month in 1..=12 {
        let from = if month <= 6 { "200401" } else { "200407" };
        copy_files(
            &source.join("day").join(from),
            &dir.join(format!("day/2004{month:02}")),
        );
    }
    copy_files(&source.join("night"), &dir.join("night"));
    copy_files(&source.join("mask"), &dir.join("mask"));
}

/// The shipped cube at an eighth of its size: March's and July's day faces,
/// the night and the water mask, area-averaged to 256 texels, which the texture pipeline's
/// `test_earth_fixture.py` keeps equal to the shipped faces. Unlike the
/// fixture bake it shows the real continents, so a picture of it says which
/// way round a face is.
pub fn earth_fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/earth")
}

/// The ocean colors the Earth fixture's packs carry, the day's in every month
/// and the night's. The day's is a level redder than the shipped packs' (10,
/// 30, 60), so a test that draws the fixture with the default ocean colors
/// sees its water move by that level; one that has to see none sets these.
pub const EARTH_FIXTURE_OCEAN: [[u8; 3]; 2] = [[11, 30, 60], [5, 5, 15]];

/// Lay the Earth fixture out under `dir` as a complete cube texture set, with
/// March's faces for March and July's standing in for every other month.
pub fn write_earth_fixture(dir: &Path) {
    let source = earth_fixture_dir();
    for month in 1..=12 {
        let faces = if month == 3 {
            "day/200403"
        } else {
            "day/200407"
        };
        copy_files(
            &source.join(faces),
            &dir.join(format!("day/2004{month:02}")),
        );
    }
    copy_files(&source.join("night"), &dir.join("night"));
    copy_files(&source.join("mask"), &dir.join("mask"));
}

fn copy_files(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap_or_else(|e| panic!("create {}: {e}", to.display()));
    let entries =
        std::fs::read_dir(from).unwrap_or_else(|e| panic!("read {}: {e}", from.display()));
    for entry in entries {
        let entry = entry.unwrap_or_else(|e| panic!("list {}: {e}", from.display()));
        std::fs::copy(entry.path(), to.join(entry.file_name()))
            .unwrap_or_else(|e| panic!("copy {}: {e}", entry.path().display()));
    }
}
