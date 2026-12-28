use super::*;

/// A grid and a globe are far apart; two renders of the same globe seconds
/// apart are not. Both directions, because a floor nothing can fail is not
/// a check.
#[test]
fn the_two_renders_are_told_apart_by_how_far_they_are_from_each_other() {
    let flat = |value: u8| {
        let mut png = Vec::new();
        let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([value, value, value, 255]));
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .expect("encodes");
        png
    };
    // The alpha channel is equal in both, so a difference of `d` over three
    // channels of four is three quarters of `d`.
    let far = render_difference(&flat(0), &flat(200)).expect("both decode");
    assert!(far > TEXTURE_LOOKUP_FLOOR, "{far}");
    let near = render_difference(&flat(120), &flat(121)).expect("both decode");
    assert!(near < TEXTURE_LOOKUP_FLOOR, "{near}");
    assert!(render_difference(&flat(9), &flat(9)).expect("identical") < 1e-9);

    // Two renders of different sizes are not two renders of one scene.
    let mut wide = Vec::new();
    image::DynamicImage::ImageRgba8(image::RgbaImage::new(9, 8))
        .write_to(
            &mut std::io::Cursor::new(&mut wide),
            image::ImageFormat::Png,
        )
        .expect("encodes");
    assert!(render_difference(&flat(0), &wide).is_err());
    assert!(render_difference(b"not a png", &flat(0)).is_err());

    let refusal = grid_refusal(0.3, Path::new("/t/results"));
    assert!(refusal.contains("0.30"), "{refusal}");
    assert!(
        refusal.contains("/t/results") || refusal.contains(r"\t\results"),
        "{refusal}"
    );
    assert!(refusal.contains("resolve_textures_dir"), "{refusal}");
}

/// A `render` that failed after opening its output leaves a file behind, so
/// the check is on the header rather than on the size.
#[test]
fn a_png_is_measured_from_its_header_and_anything_else_is_refused() {
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    png.extend_from_slice(&13u32.to_be_bytes());
    png.extend_from_slice(b"IHDR");
    png.extend_from_slice(&640u32.to_be_bytes());
    png.extend_from_slice(&360u32.to_be_bytes());
    assert_eq!(png_size(&png), Some((640, 360)));

    assert_eq!(png_size(&[]), None);
    assert_eq!(png_size(b"not a png at all, but long enough to read"), None);
    let mut truncated = png.clone();
    truncated.truncate(20);
    assert_eq!(png_size(&truncated), None);
    // A file whose signature is right and whose first chunk is not IHDR is
    // not something to read a size out of.
    let mut wrong_chunk = png.clone();
    wrong_chunk[12..16].copy_from_slice(b"IDAT");
    assert_eq!(png_size(&wrong_chunk), None);
}
