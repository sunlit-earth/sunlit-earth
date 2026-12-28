//! The texture files a guest and a release bundle are given, and whether this
//! checkout holds them or only their Git LFS pointers.

use std::path::{Path, PathBuf};

/// The flat texture files the app resolves, the Moon and the Milky Way, and
/// therefore the ones the guest needs beside the cube.
///
/// `resolve_textures` in the app names these two, and nothing else connects
/// the two crates, so `the_staged_textures_are_the_ones_the_app_asks_for`
/// reads that function and asserts both are still spelled this way.
pub const TEXTURE_FILES: [&str; 2] = ["lroc_color_poles_1k.jxl", "milkyway_2020_4k.jxl"];

/// What an empty texture file is: not a pointer, which has a few hundred bytes
/// to say what it stands for, but a copy that stopped before it wrote anything.
fn empty(name: &str) -> String {
    format!(
        "{name} is empty, which neither an asset nor a Git LFS pointer is; an interrupted copy leaves one"
    )
}

/// Smaller than any real asset here and far larger than a Git LFS pointer.
const TEXTURE_MIN_BYTES: u64 = 64 * 1024;

/// Whether a textures directory holds the assets or something that only looks
/// like them.
///
/// `textures/**` is Git LFS, and a checkout without the objects leaves pointer
/// files of a couple of hundred bytes, which are there as far as anything that
/// only asks whether the file exists is concerned. Staging those would be worse
/// than staging nothing: the app would fail to decode them, and a failed decode
/// leaves the slot without a texture for the rest of the run. Size is what
/// tells the two apart, since the smaller of the two real assets is over
/// 250 KiB.
pub fn textures_verdict(sizes: [Option<u64>; TEXTURE_FILES.len()]) -> Result<(), String> {
    for (name, size) in TEXTURE_FILES.iter().zip(sizes) {
        match size {
            None => return Err(format!("there is no {name} in it")),
            Some(0) => return Err(empty(name)),
            Some(bytes) if bytes < TEXTURE_MIN_BYTES => {
                return Err(format!(
                    "{name} is {bytes} bytes, which is a Git LFS pointer rather than \
                     the asset; `git lfs pull` fetches it"
                ));
            }
            Some(_) => {}
        }
    }
    Ok(())
}

/// The core's spelling of the cube files, compiled into this crate from the
/// core's own source, since the two crates share no dependency.
#[path = "../../../sunlit-core/src/assets/cube_names.rs"]
mod cube_names;

/// The cube files relative to the textures directory: `day/2004MM/<face>.jxl`
/// for the twelve months, then `night/` and `mask/`.
pub fn cube_texture_files() -> Vec<String> {
    cube_names::all_files()
}

/// Everything a bundle carries under `textures/`: the two flat maps and the
/// cube.
pub fn bundle_texture_files() -> Vec<String> {
    TEXTURE_FILES
        .iter()
        .map(|name| (*name).to_owned())
        .chain(cube_texture_files())
        .collect()
}

/// Whether a file is a Git LFS pointer, which no cube face is small enough to
/// be mistaken for by size alone.
fn is_lfs_pointer(path: &Path) -> bool {
    use std::io::Read;
    const PREFIX: &[u8] = b"version https://git-lfs.github.com/spec/v1";
    let mut head = Vec::with_capacity(PREFIX.len());
    std::fs::File::open(path)
        .and_then(|file| file.take(PREFIX.len() as u64).read_to_end(&mut head))
        .is_ok_and(|_| head == PREFIX)
}

/// What is wrong with the cube files in a textures directory, if anything.
pub fn cube_verdict(dir: &Path) -> Result<(), String> {
    for name in cube_texture_files() {
        let path = dir.join(&name);
        match std::fs::metadata(&path) {
            Err(_) => return Err(format!("there is no {name} in it")),
            Ok(meta) if meta.len() == 0 => return Err(empty(&name)),
            Ok(_) if is_lfs_pointer(&path) => {
                return Err(format!(
                    "{name} is a Git LFS pointer rather than the asset; `git lfs pull` fetches it"
                ));
            }
            Ok(_) => {}
        }
    }
    Ok(())
}

/// The repository's textures directory, if it is worth copying in.
///
/// Reports what it decided either way, because the render case samples the
/// Sahara and the Atlantic: with the assets it tests the real map, and without
/// them it tests the procedural grid and says so, which is the same thing that
/// happens to `cargo e2e` on a host in this state.
pub fn host_textures(repo: &Path) -> Option<PathBuf> {
    match textures_present(repo) {
        Ok(dir) => Some(dir),
        Err(why) => {
            println!("not staging {}: {why}", repo.join("textures").display());
            println!("  the guest will render the procedural grid, as this host would");
            None
        }
    }
}

/// The same question without the commentary, for a caller with its own to make:
/// the two flat maps and every cube face.
///
/// `dist` and `bundle` ask it about the release bundle rather than about
/// staging, and what they have to say when the answer is no is decision 33's
/// sentence rather than this one's. The globe is drawn from the cube, so a
/// directory without every face is one the render case would see the
/// procedural grid in.
pub fn textures_present(repo: &Path) -> Result<PathBuf, String> {
    let dir = repo.join("textures");
    // An array rather than a vector, so the sizes and the names cannot get
    // out of step with each other.
    let sizes = TEXTURE_FILES.map(|name| std::fs::metadata(dir.join(name)).ok().map(|m| m.len()));
    textures_verdict(sizes)?;
    cube_verdict(&dir).map(|()| dir)
}

#[cfg(test)]
mod tests;
