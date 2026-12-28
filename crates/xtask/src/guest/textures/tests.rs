use super::*;
use crate::store;
use crate::test_support::Scratch;

#[test]
fn a_git_lfs_pointer_is_not_mistaken_for_a_texture() {
    // All real: the sizes of the two flat assets in this repository.
    let real = [Some(285_458), Some(501_115)];
    assert_eq!(textures_verdict(real), Ok(()));

    // A pointer file is a few hundred bytes and is otherwise a file like
    // any other, so existence is not the question to ask. The Moon's
    // 285 KB clears the floor by a wide margin.
    let mut pointer = real;
    pointer[0] = Some(130);
    let err = textures_verdict(pointer).unwrap_err();
    assert!(err.contains("lroc_color_poles_1k.jxl"), "{err}");
    assert!(err.contains("git lfs pull"), "{err}");

    // Missing is reported as missing rather than as a pointer. The
    // panorama is not sampled by the render case, but a guest without it
    // draws an empty sky.
    let mut absent = real;
    absent[1] = None;
    let err = textures_verdict(absent).unwrap_err();
    assert!(err.contains("milkyway_2020_4k.jxl"), "{err}");
    assert!(!err.contains("pointer"), "{err}");

    // And empty as empty: no pointer is, and fetching from LFS would not
    // repair a copy that stopped short.
    let mut empty = real;
    empty[1] = Some(0);
    let err = textures_verdict(empty).unwrap_err();
    assert!(err.contains("milkyway_2020_4k.jxl is empty"), "{err}");
    assert!(!err.contains("git lfs pull"), "{err}");
}

/// The app decides which files it loads; the xtask decides which files the
/// guest gets. Nothing else connects the two, so a rename in the app would
/// otherwise surface as the render case sampling the procedural grid in a
/// guest that was told it had textures.
#[test]
fn the_staged_textures_are_the_ones_the_app_asks_for() {
    let startup = std::fs::read_to_string(
        store::repo_root()
            .join("crates")
            .join("sunlit-app")
            .join("src")
            .join("startup.rs"),
    )
    .expect("the app's startup.rs");
    let resolver = startup
        .split("fn resolve_textures(")
        .nth(1)
        .expect("resolve_textures is where the app names its textures");
    let body = &resolver[..resolver.find("\n}").unwrap_or(resolver.len())];
    for name in TEXTURE_FILES {
        assert!(
            body.contains(name),
            "the app no longer resolves {name}, so staging it is pointless"
        );
    }
    // Every slot, and no further one the guest would be missing.
    assert_eq!(body.matches(".jxl").count(), TEXTURE_FILES.len());
}

/// The list is the core's own, compiled from its source, and the core's
/// tests hold its resolve to the same list; these are the spellings a
/// release archive and a user's checkout have to agree on.
#[test]
fn the_cube_is_eighty_four_distinct_files() {
    let files = cube_texture_files();
    assert_eq!(files.len(), 84);
    let mut sorted = files.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), 84);
    assert_eq!(files[0], "day/200401/px.jxl");
    assert_eq!(files[6 * 9 + 3], "day/200410/ny.jxl");
    assert_eq!(files[6 * 11 + 5], "day/200412/nz.jxl");
    assert_eq!(files[6 * 12 + 2], "night/py.jxl");
    assert_eq!(files[83], "mask/nz.jxl");
    assert_eq!(bundle_texture_files().len(), 86);
}

fn cube_dir(name: &str) -> Scratch {
    let dir = Scratch::new(&format!("cube_{name}"));
    for file in cube_texture_files() {
        let path = dir.join(&file);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
        std::fs::write(path, b"jxl stand-in").expect("write");
    }
    dir
}

#[test]
fn a_complete_cube_is_accepted() {
    let dir = cube_dir("complete");
    assert_eq!(cube_verdict(&dir), Ok(()));
}

#[test]
fn a_missing_cube_face_is_named() {
    let dir = cube_dir("missing");
    std::fs::remove_file(dir.join("night/pz.jxl")).expect("remove");
    let err = cube_verdict(&dir).unwrap_err();
    assert!(err.contains("night/pz.jxl"), "{err}");
}

/// The faces are smaller than the flat maps' threshold, so a pointer has to
/// be told from a face by what it says.
#[test]
fn a_cube_face_pointer_is_not_a_face() {
    let dir = cube_dir("pointer");
    std::fs::write(
        dir.join("day/200406/ny.jxl"),
        b"version https://git-lfs.github.com/spec/v1
oid sha256:0
size 9
",
    )
    .expect("write");
    let err = cube_verdict(&dir).unwrap_err();
    assert!(
        err.contains("day/200406/ny.jxl") && err.contains("git lfs pull"),
        "{err}"
    );
}

#[test]
fn an_empty_cube_face_is_empty_rather_than_a_pointer() {
    let dir = cube_dir("empty");
    std::fs::write(dir.join("mask/px.jxl"), b"").expect("write");
    let err = cube_verdict(&dir).unwrap_err();
    assert!(err.contains("mask/px.jxl is empty"), "{err}");
    assert!(!err.contains("pointer rather"), "{err}");
    assert!(!err.contains("git lfs pull"), "{err}");
}

fn repo_with_textures(name: &str) -> Scratch {
    let repo = Scratch::new(&format!("repo_{name}"));
    let textures = repo.join("textures");
    std::fs::create_dir_all(&textures).expect("mkdir");
    for name in TEXTURE_FILES {
        let size = usize::try_from(TEXTURE_MIN_BYTES).expect("a size") + 1;
        std::fs::write(textures.join(name), vec![0_u8; size]).expect("write");
    }
    for file in cube_texture_files() {
        let path = textures.join(&file);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
        std::fs::write(path, b"jxl stand-in").expect("write");
    }
    repo
}

#[test]
fn the_textures_are_present_when_the_flat_maps_and_every_face_are() {
    let repo = repo_with_textures("present");
    assert_eq!(textures_present(&repo), Ok(repo.join("textures")));
}

#[test]
fn the_textures_are_not_present_without_a_cube_face() {
    let repo = repo_with_textures("no_face");
    std::fs::remove_file(repo.join("textures/day/200406/ny.jxl")).expect("remove");
    let err = textures_present(&repo).unwrap_err();
    assert!(err.contains("day/200406/ny.jxl"), "{err}");
}
