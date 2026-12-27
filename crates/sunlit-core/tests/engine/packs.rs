//! The packs the cases start from, each built once and shared.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;

use rayon::prelude::*;
use sunlit_core::assets::cube_layout::CubeTextures;
use sunlit_core::assets::tiles::{self, Geometry, PackKind};

use crate::groups::FIXTURES;
use crate::test_support::{self, ScratchDir};
use crate::tiles::EARTH;

/// Every pack of the year cut from the Earth fixture, in a cache that outlives
/// the run. A pack names the sources and the versions it was built from, so
/// one an earlier run left is used only while it is what a build would make.
static EARTH_PACKS: LazyLock<PathBuf> = LazyLock::new(|| {
    let textures = FIXTURES.join("earth");
    test_support::write_earth_fixture(&textures);
    let cache = test_support::scratch_root().join("engine_earth_cache");
    ensure_year(&cache, &CubeTextures::resolve(&textures), &EARTH);
    cache
});

/// Have every pack of the year in `cache`, building the missing ones side by
/// side.
pub(crate) fn ensure_year(cache: &Path, textures: &CubeTextures, geometry: &Geometry) {
    let kinds: Vec<PackKind> = PackKind::all().collect();
    kinds.par_iter().for_each(|&kind| {
        tiles::ensure_pack(cache, kind, textures, geometry, &AtomicBool::new(false))
            .unwrap_or_else(|e| panic!("build the {kind:?} pack: {e:?}"));
    });
}

/// Every pack of the year in `dir`'s cache before the engine starts, for the
/// Earth fixture `test_support::write_earth_fixture` wrote into it.
pub(crate) fn build_every_pack(dir: &ScratchDir) {
    let cache = dir.join("cache");
    for kind in PackKind::all() {
        let to = tiles::pack_path(&cache, kind);
        std::fs::create_dir_all(to.parent().expect("a directory")).expect("create the cache");
        std::fs::copy(tiles::pack_path(&EARTH_PACKS, kind), &to).expect("copy the pack");
    }
    ensure_year(
        &cache,
        &CubeTextures::resolve(&dir.join("textures")),
        &EARTH,
    );
}
