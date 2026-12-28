//! A fabricated repository for the tests that assemble a bundle.

use std::path::{Path, PathBuf};

use crate::commands::{bake_icon, bake_licenses};
use crate::guest::artifacts;
use crate::release::platform::Platform;
use crate::test_support::Scratch;

use super::layout::{INFO_PLIST, LICENSE, Sources, readme_source};

pub fn sources<'a>(repo: &'a Path, exe: &'a Path, textures: &'a Path) -> Sources<'a> {
    Sources {
        repo,
        exe,
        textures,
    }
}

/// A fabricated repository with everything a bundle names in it, so the
/// layout can be assembled and archived without the real assets.
pub fn fabricate(dir: &Path) -> PathBuf {
    let repo = dir.join("repo");
    let _ = std::fs::remove_dir_all(&repo);
    let write = |relative: &str, body: &[u8]| {
        let path = repo.join(relative);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
        std::fs::write(&path, body).expect("write");
    };
    write(LICENSE, b"GNU GENERAL PUBLIC LICENSE\n");
    for platform in Platform::ALL {
        write(&readme_source(platform), b"Sunlit Earth\n");
    }
    write(bake_licenses::NOTICES_PATH, b"# Third-party licenses\n");
    write("assets/linux/install-user.sh", b"#!/usr/bin/env bash\n");
    write("assets/linux/sunlit-earth.desktop", b"[Desktop Entry]\n");
    write(
        &format!("assets/icon/{}.svg", bake_icon::ICON_NAME),
        b"<svg/>",
    );
    for size in bake_icon::HICOLOR_SIZES {
        let relative = bake_icon::hicolor_path(size);
        write(
            &format!(
                "{}/{}",
                bake_icon::BAKED_DIR,
                relative.to_string_lossy().replace('\\', "/")
            ),
            b"PNG",
        );
    }
    write(INFO_PLIST, real_plist().as_bytes());
    write(
        &format!("{}/{}", bake_icon::BAKED_DIR, bake_icon::ICNS_FILE),
        b"icns",
    );
    for name in artifacts::bundle_texture_files() {
        // Deliberately compressible bytes, so a writer that deflated a JXL
        // rather than storing it would be visible in the size.
        write(&format!("textures/{name}"), &vec![b'j'; 4096]);
    }
    write("bin/sunlit-earth", &vec![b'x'; 8192]);
    write("bin/sunlit-earth.exe", &vec![b'x'; 8192]);
    repo
}

/// The committed template, so a fabricated repository's plist is the one
/// the release really uses rather than a stand-in that could drift from it.
fn real_plist() -> String {
    std::fs::read_to_string(crate::store::repo_root().join(INFO_PLIST))
        .expect("the committed Info.plist template")
}

pub fn scratch(name: &str) -> Scratch {
    Scratch::new(&format!("bundle_{name}"))
}
