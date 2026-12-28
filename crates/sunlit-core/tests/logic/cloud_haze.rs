use sunlit_core::assets::cloud_haze::*;
use sunlit_core::assets::texture_loader::{Channels, DecodedImage, Pixels};
use sunlit_core::config::TEXTURE_RESOLUTIONS;

fn map(width: u32, height: u32, pixel: impl Fn(u32, u32) -> u8) -> DecodedImage {
    let pixels = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .map(|(x, y)| pixel(x, y))
        .collect();
    DecodedImage {
        pixels: Pixels::new(pixels),
        width,
        height,
        channels: Channels::Red,
    }
}

fn uniform(width: u32, height: u32, value: u8) -> DecodedImage {
    map(width, height, |_, _| value)
}

/// Bright ones included: the cap is the shader's, so the estimate keeps
/// what polar ground reads above it.
#[test]
fn a_uniform_map_is_its_own_background() {
    for level in [100, 240, 255] {
        let estimate = background(&uniform(1024, 512, level));
        assert!(
            estimate.pixels.iter().all(|&value| value == level),
            "{level}"
        );
    }
}

/// Dense cloud over half the map, in patches smaller than the window, over
/// a haze level: the estimate finds the haze.
#[test]
fn dense_patches_smaller_than_the_window_leave_the_haze_level() {
    let haze = 90;
    // Cells of 4 grid pixels at 2 map pixels a grid pixel.
    let patch = 8;
    let estimate = background(&map(1024, 512, |x, y| {
        if (x / patch + y / patch) % 2 == 0 {
            255
        } else {
            haze
        }
    }));
    for &value in estimate.pixels.iter() {
        assert!(
            value.abs_diff(haze) <= 1,
            "a background of {value} over a haze of {haze}"
        );
    }
}

/// Rotating the map by half its width rotates the background by half its
/// width, which holds only when every filter wraps.
#[test]
fn the_estimate_wraps_across_the_antimeridian() {
    let mut state = 0x2545_f491_u32;
    let mut noise = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state
    };
    let (width, height) = (1024u32, 512u32);
    let source: Vec<u8> = (0..width * height)
        .map(|_| u8::try_from(noise() >> 24).expect("a byte"))
        .collect();
    let at = |x: u32, y: u32| source[(y * width + x) as usize];
    let original = background(&map(width, height, at));
    let rotated = background(&map(width, height, |x, y| at((x + width / 2) % width, y)));
    for y in 0..GRID_HEIGHT {
        for x in 0..GRID_WIDTH {
            let turned = (x + GRID_WIDTH / 2) % GRID_WIDTH;
            assert_eq!(
                rotated.pixels[y * GRID_WIDTH + x],
                original.pixels[y * GRID_WIDTH + turned],
                "at {x}, {y}"
            );
        }
    }
}

/// The poles are clamped rather than wrapped: a band of haze along the top
/// edge stays there and does not reach the bottom.
#[test]
fn the_estimate_clamps_at_the_poles() {
    let estimate = background(&map(1024, 512, |_, y| if y < 64 { 200 } else { 0 }));
    let row = |y: usize| estimate.pixels[y * GRID_WIDTH];
    assert!(row(0) > 150, "the top row is {}", row(0));
    assert_eq!(row(GRID_HEIGHT - 1), 0);
}

#[test]
fn every_size_comes_to_the_grid() {
    let sizes = TEXTURE_RESOLUTIONS
        .iter()
        .map(|&width| (width, width / 2))
        .chain([(1000, 500), (300, 150)]);
    for (width, height) in sizes {
        let estimate = background(&uniform(width, height, 60));
        assert_eq!(
            (estimate.width as usize, estimate.height as usize),
            (GRID_WIDTH, GRID_HEIGHT),
            "{width} x {height}"
        );
        assert_eq!(estimate.pixels.len(), GRID_WIDTH * GRID_HEIGHT);
        assert!(
            estimate.pixels.iter().all(|&value| value == 60),
            "{width} x {height}: an area average of a uniform map is uniform"
        );
    }
}
