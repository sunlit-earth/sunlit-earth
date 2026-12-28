use super::*;

/// Helper: create a pixel buffer from an array of RGBA tuples.
fn pixels_from(px: &[[u8; 4]]) -> Vec<u8> {
    px.iter().flat_map(|p| p.iter().copied()).collect()
}

/// Helper: extract pixel at position `i` from an RGBA buffer.
fn pixel_at(buf: &[u8], i: usize) -> [u8; 4] {
    let s = i * 4;
    [buf[s], buf[s + 1], buf[s + 2], buf[s + 3]]
}

/// A row rotates right by three quarters of its width, whatever the width,
/// and a row of one colour comes back unchanged because a rotation moves
/// pixels without altering them.
#[test]
#[expect(
    clippy::cast_possible_truncation,
    reason = "the fixture's channels are small by construction"
)]
fn a_row_rotates_right_by_three_quarters_of_its_width() {
    for width in [4usize, 8, 12] {
        let px: Vec<[u8; 4]> = (0..width)
            .map(|i| [(i * 10) as u8, (i * 10 + 1) as u8, (i * 10 + 2) as u8, 255])
            .collect();
        let mut buf = pixels_from(&px);
        shift_horizontal(&mut buf, width as u32, 1, 4);

        let shift = width * 3 / 4;
        for (i, pixel) in px.iter().enumerate() {
            assert_eq!(
                pixel_at(&buf, (i + shift) % width),
                *pixel,
                "pixel {i} of {width}"
            );
        }
    }

    let mut uniform = [128, 64, 32, 255].repeat(4);
    let original = uniform.clone();
    shift_horizontal(&mut uniform, 4, 1, 4);
    assert_eq!(uniform, original, "a row of one colour cannot rotate");
}

#[test]
fn shift_4px_two_rows_independent() {
    let row1 = [
        [1, 2, 3, 4],
        [5, 6, 7, 8],
        [9, 10, 11, 12],
        [13, 14, 15, 16],
    ];
    let row2 = [
        [17, 18, 19, 20],
        [21, 22, 23, 24],
        [25, 26, 27, 28],
        [29, 30, 31, 32],
    ];
    let mut buf = pixels_from(&[row1.as_slice(), row2.as_slice()].concat());
    shift_horizontal(&mut buf, 4, 2, 4);
    // Row 0: rotate_right by 3 -> [B, C, D, A]
    assert_eq!(pixel_at(&buf, 0), row1[1]);
    assert_eq!(pixel_at(&buf, 1), row1[2]);
    assert_eq!(pixel_at(&buf, 2), row1[3]);
    assert_eq!(pixel_at(&buf, 3), row1[0]);
    // Row 1: same rotation
    assert_eq!(pixel_at(&buf, 4), row2[1]);
    assert_eq!(pixel_at(&buf, 5), row2[2]);
    assert_eq!(pixel_at(&buf, 6), row2[3]);
    assert_eq!(pixel_at(&buf, 7), row2[0]);
}

/// The setting is a cap, so a source at or under the target is left alone
/// and one above it is halved until it fits. A target of zero has no width
/// to reach, so the halving stops at one pixel instead of looping.
#[test]
fn a_source_is_halved_until_it_fits_the_target() {
    for (source, target, halvings) in [
        (8192, 8192, 0),
        (8192, 4096, 1),
        (8192, 2048, 2),
        (4096, 2048, 1),
        (2048, 8192, 0),
        (1, 8192, 0),
        (8, 0, 3),
    ] {
        assert_eq!(
            halvings_to(source, target),
            halvings,
            "{source} down to {target}"
        );
    }
}

/// A capped load is the halved source, oriented as a full-width load is,
/// and one under the cap is the full-width load itself.
#[test]
fn a_capped_load_halves_before_it_orients() {
    let scratch = crate::test_support::ScratchDir::new("texture_loader_capped");
    let path = scratch.join("source.png");
    let (width, height) = (32_u32, 16_u32);
    let source = fixture(width, height, 7);
    image::RgbaImage::from_raw(width, height, source.clone())
        .expect("buffer fits")
        .save(&path)
        .expect("write the source");

    let capped = load_capped(&path, 8).expect("a capped load");
    let mut expected = DecodedImage {
        pixels: Pixels::new(downsample_2x(
            &downsample_2x(&source, width, height),
            width / 2,
            height / 2,
        )),
        width: width / 4,
        height: height / 4,
        channels: Channels::Rgba,
    };
    orient(&mut expected);
    assert_eq!((capped.width, capped.height), (8, 4));
    assert_eq!(*capped.pixels, *expected.pixels);

    let whole = load_capped(&path, width).expect("an uncapped load");
    let mut oriented = decode(&path).expect("a decode");
    orient(&mut oriented);
    assert_eq!(*whole.pixels, *oriented.pixels);
}

#[test]
fn a_missing_source_is_an_error_rather_than_a_panic() {
    let scratch = crate::test_support::ScratchDir::new("texture_loader_missing");
    let Err(err) = load_capped(&scratch.join("absent.png"), 8) else {
        panic!("a missing source cannot load");
    };
    assert!(err.contains("absent.png"), "{err}");
}

// -----------------------------------------------------------------------
// flip_horizontal
// -----------------------------------------------------------------------

/// The flip replaced `DynamicImage::fliph`, which is what every golden
/// reference was generated with, so it has to mean exactly the same thing.
#[test]
fn flip_matches_the_image_crates_own() {
    for (w, h) in [(1u32, 1u32), (2, 3), (5, 4), (8, 8), (7, 1)] {
        let pixels: Vec<u8> = (0..w * h * 4).map(|i| (i % 251) as u8).collect();
        let expected = image::imageops::flip_horizontal(
            &image::RgbaImage::from_raw(w, h, pixels.clone()).expect("buffer fits"),
        )
        .into_raw();

        let mut ours = pixels;
        flip_horizontal(&mut ours, w, h, 4);
        assert_eq!(ours, expected, "differed at {w}x{h}");
    }
}

// -----------------------------------------------------------------------
// downsample_2x
// -----------------------------------------------------------------------

#[test]
fn downsample_2x2_checkerboard() {
    // tl=[0,0,0,255], tr=[100,0,0,255], bl=[0,100,0,255], br=[0,0,100,255]
    #[rustfmt::skip]
    let src = vec![
        0, 0, 0, 255,    100, 0, 0, 255,
        0, 100, 0, 255,  0, 0, 100, 255,
    ];
    let dst = downsample_2x(&src, 2, 2);
    assert_eq!(dst, [25, 25, 25, 255]);
}

/// Averaging four identical pixels cannot move the colour, whatever the
/// size of the image they came from.
#[test]
fn a_uniform_image_survives_being_downsampled() {
    for (w, h, colour) in [
        (2u32, 2u32, [255u8, 0, 0, 255]),
        (4, 4, [255, 255, 255, 255]),
    ] {
        let src = colour.repeat((w * h) as usize);
        let dst = downsample_2x(&src, w, h);
        assert_eq!(dst.len(), ((w / 2) * (h / 2) * 4) as usize);
        for chunk in dst.chunks(4) {
            assert_eq!(chunk, colour, "{w}x{h}");
        }
    }
}

#[test]
fn downsample_output_length() {
    for (w, h) in [(2, 2), (4, 4), (8, 6), (16, 2), (2, 16)] {
        let src = vec![128u8; (w * h * 4) as usize];
        let dst = downsample_2x(&src, w, h);
        let expected_len = ((w / 2).max(1) * (h / 2).max(1) * 4) as usize;
        assert_eq!(dst.len(), expected_len, "failed for ({w}, {h})");
    }
}

/// The red channel of an RGBA image.
fn red(rgba: &[u8]) -> Vec<u8> {
    rgba.chunks(4).map(|pixel| pixel[0]).collect()
}

/// A one-channel image is halved and oriented to the red channel of the
/// RGBA image it came from, which is what lets the clouds keep one channel
/// without the overlay moving or blurring differently.
#[test]
fn one_channel_is_halved_and_oriented_as_its_rgba_red_channel() {
    for (w, h) in [(6_u32, 4_u32), (8, 8), (5, 3), (16, 2)] {
        let rgba = fixture(w, h, 3);
        assert_eq!(
            downsample_2x_channels(&red(&rgba), w, h, 1),
            red(&downsample_2x(&rgba, w, h)),
            "halving {w}x{h}"
        );
    }
    for (w, h) in [(4_u32, 2_u32), (8, 8), (16, 3)] {
        let rgba = fixture(w, h, 5);
        let mut whole = DecodedImage {
            pixels: Pixels::new(rgba.clone()),
            width: w,
            height: h,
            channels: Channels::Rgba,
        };
        let mut one = DecodedImage {
            pixels: Pixels::new(red(&rgba)),
            width: w,
            height: h,
            channels: Channels::Red,
        };
        orient(&mut whole);
        orient(&mut one);
        assert_eq!(*one.pixels, *red(&whole.pixels), "orienting {w}x{h}");
    }
}

/// An image of `width` by `height` filled from `seed`.
///
/// Derived from the dimensions rather than generated beside them, so no
/// case is thrown away for having the wrong length.
#[expect(clippy::cast_possible_truncation, reason = "the modulo leaves a byte")]
fn fixture(width: u32, height: u32, seed: u8) -> Vec<u8> {
    (0..width as usize * height as usize * 4)
        .map(|i| (i.wrapping_mul(31).wrapping_add(seed as usize) % 251) as u8)
        .collect()
}

proptest::proptest! {
    #[test]
    fn flip_twice_is_identity_for_any_size(
        width in 1u32..=64,
        height in 1u32..=16,
        seed in proptest::num::u8::ANY,
    ) {
        let original = fixture(width, height, seed);
        let mut buf = original.clone();

        flip_horizontal(&mut buf, width, height, 4);
        flip_horizontal(&mut buf, width, height, 4);
        proptest::prop_assert_eq!(buf, original);
    }
}

proptest::proptest! {
    #[test]
    fn shift_four_times_is_identity(
        width in 1u32..=64,
        height in 1u32..=16,
        seed in proptest::num::u8::ANY,
    ) {
        let original = fixture(width, height, seed);
        let mut buf = original.clone();

        // Four shifts of 3/4 width = 3 full rotations = identity
        for _ in 0..4 {
            shift_horizontal(&mut buf, width, height, 4);
        }
        proptest::prop_assert_eq!(buf, original);
    }
}

#[test]
fn the_retired_downscales_are_removed_and_their_neighbors_kept() {
    let scratch = crate::test_support::ScratchDir::new("texture_loader_retired");
    let retired = scratch.join(RETIRED_DOWNSCALES);
    std::fs::create_dir_all(&retired).expect("the retired directory");
    std::fs::write(retired.join("world.topo.200405.2048.png"), b"a downscale")
        .expect("a retired file");
    std::fs::write(scratch.join("clouds.jpg"), b"a neighbor").expect("a neighbor");

    remove_retired_downscales(scratch.path());
    assert!(!retired.exists());
    assert!(scratch.join("clouds.jpg").exists());

    remove_retired_downscales(scratch.path());
    assert!(!retired.exists(), "a second start finds nothing to do");
}

/// The `.app`'s `Contents/Resources/textures`, which the plain candidate
/// never reaches on the way up, and the sibling layout beside it.
#[test]
fn the_walk_up_finds_an_app_bundles_resources_and_a_plain_layout_alike() {
    let scratch = crate::test_support::ScratchDir::new("texture_loader_layouts");

    let app = scratch.join("Sunlit Earth.app");
    std::fs::create_dir_all(app.join("Contents/MacOS")).expect("the executable directory");
    std::fs::create_dir_all(app.join("Contents/Resources/textures")).expect("the resources");
    assert_eq!(
        textures_near(&app.join("Contents/MacOS/sunlit-earth")),
        Some(app.join("Contents/Resources/textures"))
    );

    let plain = scratch.join("sunlit-earth-0.1.0-linux");
    std::fs::create_dir_all(plain.join("textures")).expect("the textures");
    assert_eq!(
        textures_near(&plain.join("sunlit-earth")),
        Some(plain.join("textures"))
    );

    // Where an ancestor has both, the plain one answers.
    let both = scratch.join("both");
    std::fs::create_dir_all(both.join("textures")).expect("the textures");
    std::fs::create_dir_all(both.join("Resources/textures")).expect("the resources");
    assert_eq!(
        textures_near(&both.join("sunlit-earth")),
        Some(both.join("textures"))
    );
}

/// A symlink in another directory, as Homebrew's `bin/` holds, leads to the
/// textures beside its target.
#[cfg(unix)]
#[test]
fn a_symlink_to_the_executable_finds_the_textures_beside_its_target() {
    let scratch = crate::test_support::ScratchDir::new("texture_loader_symlink");

    let install = scratch.join("libexec");
    std::fs::create_dir_all(install.join("textures")).expect("the textures");
    std::fs::write(install.join("sunlit-earth"), b"").expect("the executable");
    let bin = scratch.join("bin");
    std::fs::create_dir_all(&bin).expect("the bin directory");
    std::os::unix::fs::symlink(install.join("sunlit-earth"), bin.join("sunlit-earth"))
        .expect("the symlink");

    assert_eq!(textures_near(&bin.join("sunlit-earth")), None);
    let found = textures_for_exe(&bin.join("sunlit-earth")).expect("the textures");
    assert_eq!(
        std::fs::canonicalize(found).expect("the found directory"),
        std::fs::canonicalize(install.join("textures")).expect("the textures directory")
    );
}
