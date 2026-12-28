//! The tiles above the floor.

use wgpu::util::DeviceExt;

use sunlit_core::assets::tiles::{Geometry, PackKind, TileKey};
use sunlit_core::renderer::tiles::{
    CellLevels, PageEntry, PageSurface, PageTable, TileId, TileLayers,
};
use sunlit_core::renderer::uniforms::Uniforms;

use crate::context::{
    FLAG_NIGHT_ALONE, bind_group_with, close, create_solid_cube, create_solid_texture,
    looking_along, looking_along_from, middle_pixel, normal_under_pixel, render_ctx, render_with,
};
use crate::cube::{
    AXES, CODED_FACE, MIP_MARKER, SEAM_FRAME, assert_no_seam, coded_color, coded_face,
    create_marked_cube, to_byte,
};

/// What the direction-coded tiles are cut to: two levels of 16 px tiles with a
/// 4 px gutter over faces of 64 texels, above a floor of 16.
const CODED_TILES: Geometry = Geometry {
    face: 64,
    levels: 2,
    tile: 16,
    gutter: 4,
    floor: 16,
    mask: 32,
};

/// The uniforms `base` names with the surface drawn from the cube and a tile's
/// sizes from `geometry`.
#[expect(
    clippy::cast_precision_loss,
    reason = "a tile's sizes are a few texels"
)]
pub(crate) fn with_tiles(base: &Uniforms, geometry: &Geometry) -> Uniforms {
    Uniforms {
        tile_texels: geometry.tile as f32,
        tile_gutter: geometry.gutter as f32,
        ..*base
    }
}

/// The layer of the direction-coded tile at `key`: every texel, the gutter's
/// too, holds the coded color of the direction through its center on the
/// face's grid extended past the face's edges, which is what the cutter's
/// gutter samples from the neighboring face.
fn coded_layer(key: TileKey, geometry: &Geometry) -> Vec<u8> {
    use sunlit_core::geometry::cube;
    let size = 1_u32 << key.level;
    let layer = geometry.layer();
    let origin =
        |index: u16| i64::from(u32::from(index) * geometry.tile) - i64::from(geometry.gutter);
    let (top, left) = (origin(key.row), origin(key.col));
    let mut texels = Vec::with_capacity((layer * layer * 4) as usize);
    for y in 0..i64::from(layer) {
        for x in 0..i64::from(layer) {
            let direction = cube::direction(
                usize::from(key.face),
                cube::texel_center(left + x, size),
                cube::texel_center(top + y, size),
            );
            let color = coded_color(direction);
            texels.extend([to_byte(color.x), to_byte(color.y), to_byte(color.z), 255]);
        }
    }
    texels
}

/// An RGBA8 tile array of one layer per entry of `layers`, each of its two
/// levels given as texels.
fn create_tile_array(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    geometry: &Geometry,
    layers: &[[Vec<u8>; 2]],
) -> wgpu::TextureView {
    let size = geometry.layer();
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("test_tile_array"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: u32::try_from(layers.len()).expect("a few layers"),
        },
        mip_level_count: 2,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (layer, levels) in (0..).zip(layers) {
        for (level, texels) in (0..).zip(levels) {
            let width = size >> level;
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: level,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                texels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * width),
                    rows_per_image: Some(width),
                },
                wgpu::Extent3d {
                    width,
                    height: width,
                    depth_or_array_layers: 1,
                },
            );
        }
    }
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    })
}

/// The page table texture `table` describes.
fn create_page_table(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    table: &PageTable,
) -> wgpu::TextureView {
    let cells = table.cells();
    device
        .create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("test_page_table"),
                size: wgpu::Extent3d {
                    width: cells,
                    height: cells,
                    depth_or_array_layers: 6,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R32Uint,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            bytemuck::cast_slice(table.entries()),
        )
        .create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        })
}

/// The cell of the finest level the normal `n` lies in, and where within the
/// cell, 0 to 1 along a row and down a column.
pub(crate) fn cell_under(n: glam::DVec3, cells: u32) -> (u8, u32, u32, glam::DVec2) {
    use sunlit_core::geometry::cube;
    let (face, s, t) = cube::locate(n);
    let place = glam::DVec2::new(s, t).map(|w| f64::midpoint(w, 1.0) * f64::from(cells));
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a coordinate on the face, clamped to its cells"
    )]
    let index = |v: f64| (v.floor() as u32).min(cells - 1);
    let (col, row) = (index(place.x), index(place.y));
    (
        u8::try_from(face).expect("six faces"),
        row,
        col,
        place - glam::DVec2::new(f64::from(col), f64::from(row)),
    )
}

/// The tiles the coded case makes resident: on every face a checker of the
/// coarse level, and finest tiles at every third cell, so that its frames meet
/// every pairing of the floor and the two levels, and meet them across the
/// face edges too.
fn coded_resident_set(geometry: &Geometry) -> Vec<TileId> {
    let finest = Geometry::level_of(geometry.face);
    let cells = u16::try_from(geometry.face / geometry.tile).expect("a few cells");
    let mut tiles = Vec::new();
    for face in 0..6_u8 {
        let id = |level, row, col| TileId {
            pack: PackKind::Day(0),
            key: TileKey {
                level,
                face,
                row,
                col,
            },
        };
        for row in 0..cells {
            for col in 0..cells {
                let (up_row, up_col) = (row / 2, col / 2);
                if row % 2 == 0 && col % 2 == 0 && (u16::from(face) + up_row + up_col) % 2 == 0 {
                    tiles.push(id(finest - 1, up_row, up_col));
                }
                if (u16::from(face) + row + 2 * col) % 3 == 0 {
                    tiles.push(id(finest, row, col));
                }
            }
        }
    }
    tiles
}

/// Every frame the seam case draws: along each axis, at the middle of each
/// edge, and at each corner, with the fewest faces each has to show.
fn seam_frames() -> Vec<(glam::Vec3, usize)> {
    let mut frames: Vec<(glam::Vec3, usize)> = AXES.iter().map(|&axis| (axis, 1)).collect();
    let axes = |signs: &[f32]| glam::Vec3::from_slice(signs).normalize();
    for (a, b) in [(0, 1), (0, 2), (1, 2)] {
        for sa in [1.0, -1.0] {
            for sb in [1.0, -1.0] {
                let mut signs = [0.0_f32; 3];
                signs[a] = sa;
                signs[b] = sb;
                frames.push((axes(&signs), 2));
            }
        }
    }
    for corner in 0..8_u32 {
        let signs = [0, 1, 2].map(|bit| if corner >> bit & 1 == 0 { 1.0 } else { -1.0 });
        frames.push((axes(&signs), 3));
    }
    frames
}

/// The floor and both tiled levels meet without a seam.
///
/// The direction-coded floor, marked below its finest level, and
/// direction-coded tiles, marked below theirs, are drawn through a page table
/// the production rewrite made from a fixed resident set, and every frame of
/// the seam case is held to the same placement, finest-level and neighbor
/// rules. A tile read at the wrong place in its layer, a gutter that does not
/// continue its neighbor, or gradients that send the sampler to a coarser level
/// fail it, at a face edge as anywhere else.
#[test]
fn the_floor_and_the_two_tile_levels_meet_without_a_seam() {
    let ctx = render_ctx();
    let geometry = CODED_TILES;
    let floor = create_marked_cube(&ctx.device, &ctx.queue, CODED_FACE, |face| {
        coded_face(face, CODED_FACE)
    });

    let resident = coded_resident_set(&geometry);
    let mut layers = TileLayers::new(u32::try_from(resident.len()).expect("a few tiles"));
    let marker = MIP_MARKER.repeat((geometry.layer() / 2).pow(2) as usize);
    let mut texels = Vec::new();
    for &id in &resident {
        let (layer, _) = layers.claim(id, None).expect("room for every tile");
        assert_eq!(layer as usize, texels.len(), "layers are taken in order");
        texels.push([coded_layer(id.key, &geometry), marker.clone()]);
    }
    let ocean = std::collections::HashSet::new();
    let day = PageSurface {
        pack: PackKind::Day(0),
        ocean: &ocean,
    };
    let mut table = PageTable::new(geometry);
    table.rewrite([Some(day), None], &layers, &CellLevels::finest(&geometry));

    let tiles = create_tile_array(&ctx.device, &ctx.queue, &geometry, &texels);
    let pages = create_page_table(&ctx.device, &ctx.queue, &table);
    let flat = create_solid_texture(&ctx.device, &ctx.queue, [0, 0, 0, 255]);
    let dummy = &ctx.setup.placeholders.cube;
    let bind_group = bind_group_with(
        &ctx,
        &flat,
        &ctx.setup.surface_sampler,
        [&floor, dummy, dummy],
        [&tiles, &pages],
    );
    let render = |uniforms: &Uniforms| {
        render_with(
            &ctx,
            &with_tiles(uniforms, &geometry),
            &bind_group,
            SEAM_FRAME,
            SEAM_FRAME,
        )
    };

    let mut drawn = std::collections::BTreeMap::new();
    for (axis, faces) in seam_frames() {
        for normal in assert_no_seam(axis, faces, render) {
            let (face, row, col, _) = cell_under(normal, table.cells());
            let kind = match table.at(face, row, col)[0].expect("an entry") {
                PageEntry::Floor => "the floor",
                PageEntry::Ocean => "ocean",
                PageEntry::Tile { steps: 0, .. } => "a finest tile",
                PageEntry::Tile { .. } => "a coarse tile",
            };
            *drawn.entry(kind).or_insert(0_usize) += 1;
        }
    }
    println!("pixels drawn from each source: {drawn:?}");
    for kind in ["the floor", "a finest tile", "a coarse tile"] {
        assert!(
            drawn.get(kind).copied().unwrap_or(0) > 10_000,
            "too few pixels were drawn from {kind} for the case to mean anything: {drawn:?}"
        );
    }
}

/// With the night drawn alone, the cube at the day's binding is the night
/// floor and the page table's night half is what refines it; otherwise the
/// day half is.
#[test]
fn the_night_drawn_alone_reads_the_night_half_of_the_page_table() {
    let ctx = render_ctx();
    let geometry = CODED_TILES;
    let finest = Geometry::level_of(geometry.face);
    let cells = u16::try_from(geometry.face / geometry.tile).expect("a few cells");
    let everywhere: std::collections::HashSet<TileKey> = (0..6_u8)
        .flat_map(|face| {
            (0..cells).flat_map(move |row| {
                (0..cells).map(move |col| TileKey {
                    level: finest,
                    face,
                    row,
                    col,
                })
            })
        })
        .collect();
    let mut table = PageTable::new(geometry);
    table.rewrite(
        [
            None,
            Some(PageSurface {
                pack: PackKind::Night,
                ocean: &everywhere,
            }),
        ],
        &TileLayers::new(1),
        &CellLevels::finest(&geometry),
    );
    let pages = create_page_table(&ctx.device, &ctx.queue, &table);
    let floor = create_solid_cube(&ctx.device, &ctx.queue, [[200, 40, 40, 255]; 6]);
    let flat = create_solid_texture(&ctx.device, &ctx.queue, [0, 0, 0, 255]);
    let dummy = &ctx.setup.placeholders.cube;
    let bind_group = bind_group_with(
        &ctx,
        &flat,
        &ctx.setup.surface_sampler,
        [&floor, dummy, dummy],
        [&ctx.setup.placeholders.tiles[0], &pages],
    );
    let size = 64;
    let night_ocean = [5, 5, 15, 255];
    let base = Uniforms {
        day_ocean: u32::from_le_bytes([90, 90, 90, 255]),
        night_ocean: u32::from_le_bytes(night_ocean),
        ..with_tiles(&looking_along(size, glam::Vec3::Z), &geometry)
    };

    let day = middle_pixel(&render_with(&ctx, &base, &bind_group, size, size), size);
    assert!(
        close(day, [200, 40, 40], 2),
        "the day half is all floor: {day:?}"
    );
    let night_alone = Uniforms {
        flags: base.flags | FLAG_NIGHT_ALONE,
        ..base
    };
    let night = middle_pixel(
        &render_with(&ctx, &night_alone, &bind_group, size, size),
        size,
    );
    let [r, g, b, _] = night_ocean;
    assert!(
        close(night, [r, g, b], 1),
        "the night half is all ocean: {night:?}"
    );
}

/// The two levels of a tile coded by level.
const FINEST_LEVEL: [u8; 4] = [255, 0, 0, 255];

const SECOND_LEVEL: [u8; 4] = [0, 0, 255, 255];

/// How far away the face-on frames of the minified case look from, in radii:
/// where the surface faces the camera a texel of the coded tiles' 64 px faces
/// covers about half a pixel of the seam case's frame, so the footprint asks
/// for 0.93 to 1 of the way to the second level.
const FOOTPRINT_DISTANCE: f32 = 18.0;

/// How squarely the surface has to face the camera for a pixel to be held to
/// its footprint, as the cosine between its normal and the view: within about
/// 25 degrees, where the footprint is nearly round and runs along the face's
/// own axes.
const FACING: f64 = 0.9;

/// How far the level of detail a tile's pixel was read at may lie from the one
/// its footprint on the face asks for, in steps of 255 in the blue that codes
/// the second level: half a level. The tiles read within 12.6 steps of it on
/// the Radeon, and Metal's cube and array part by up to 0.38 of a level, which
/// the ray cast cannot say which of the two to blame for; gradients left
/// unscaled into the layer read the finest level, 238 steps or more away.
const FOOTPRINT_STEPS: f64 = 128.0;

/// How far away the seam case's frames look from when the minified case holds
/// the face edges: far enough that the sampler reads both levels over most of
/// the disc.
const EDGE_DISTANCE: f32 = 8.0;

/// How far one pixel quad across a face edge may read a level of detail
/// outside the range of the quads beside it inside the faces, in steps of 255
/// in the blue: 20 at most on the Radeon, WARP and lavapipe and 48.5 on Metal,
/// and 132 to 177 on the first two with the quotient rule's term for the major
/// axis left out.
const EDGE_LEVEL_STEPS: f64 = 96.0;

/// The most those quads may lie outside their neighbors' range on average:
/// 0.36 to 0.62 steps on the Radeon, WARP and lavapipe, and 4.9 to 23 with
/// the quotient rule's term left out, which on lavapipe moves no single quad
/// past 25.
const EDGE_MEAN_STEPS: f64 = 2.5;

/// A tile read at minification is read at the level of detail its footprint
/// on the face asks for, and that level runs on across a face edge.
///
/// Every finest tile is resident, its first level red and its second blue, so
/// a pixel's blue says which level of detail it was read at. The level of
/// detail comes from the gradients alone through the surface sampler's
/// isotropic form. Where the surface faces the camera in the face-on frames
/// it is held to the footprint a ray cast of the pixel and its neighbors puts
/// on the face; a floor cube is no reference, since Metal's cube reads 97
/// steps from its own array near a face's corner. A pixel quad that straddles
/// a face edge takes its derivatives across the edge, which is the one place
/// the quotient rule's term for the major axis is not zero, since the warp
/// keeps the major component of `w` at one across a face; there the tiles are
/// held to themselves, the level of detail of such a quad to the range of the
/// quads beside it inside the faces.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one case, its tiles, and its two comparisons"
)]
fn a_minified_tile_is_read_at_the_level_of_detail_its_footprint_asks_for() {
    use sunlit_core::geometry::cube;

    let ctx = render_ctx();
    let geometry = CODED_TILES;
    let solid = |color: [u8; 4], width: u32| color.repeat((width * width) as usize);
    let finest = Geometry::level_of(geometry.face);
    let cells = u16::try_from(geometry.face / geometry.tile).expect("a few cells");
    let mut layers = TileLayers::new(6 * u32::from(cells).pow(2));
    let mut texels = Vec::new();
    for face in 0..6_u8 {
        for row in 0..cells {
            for col in 0..cells {
                let id = TileId {
                    pack: PackKind::Day(0),
                    key: TileKey {
                        level: finest,
                        face,
                        row,
                        col,
                    },
                };
                let (layer, _) = layers.claim(id, None).expect("room for every tile");
                assert_eq!(layer as usize, texels.len(), "layers are taken in order");
                texels.push([
                    solid(FINEST_LEVEL, geometry.layer()),
                    solid(SECOND_LEVEL, geometry.layer() / 2),
                ]);
            }
        }
    }
    let ocean = std::collections::HashSet::new();
    let day = PageSurface {
        pack: PackKind::Day(0),
        ocean: &ocean,
    };
    let mut table = PageTable::new(geometry);
    table.rewrite([Some(day), None], &layers, &CellLevels::finest(&geometry));
    let tiles = create_tile_array(&ctx.device, &ctx.queue, &geometry, &texels);
    let pages = create_page_table(&ctx.device, &ctx.queue, &table);
    let flat = create_solid_texture(&ctx.device, &ctx.queue, [0, 0, 0, 255]);
    let dummy = &ctx.setup.placeholders.cube;
    let isotropic = ctx
        .device
        .create_sampler(&sunlit_core::renderer::surface_sampler_descriptor(true));
    let bind_group = bind_group_with(
        &ctx,
        &flat,
        &isotropic,
        [dummy, dummy, dummy],
        [&tiles, &pages],
    );
    let size = SEAM_FRAME;
    let at = |x: u32, y: u32| ((y * size + x) * 4) as usize;
    let draw = |axis: glam::Vec3, distance: f32| {
        let uniforms = with_tiles(&looking_along_from(size, axis, distance), &geometry);
        let inverse = glam::Mat4::from_cols_array(&uniforms.mvp)
            .as_dmat4()
            .inverse();
        (
            render_with(&ctx, &uniforms, &bind_group, size, size),
            inverse,
        )
    };

    let texels_per_unit = f64::from(geometry.face) / 2.0;
    let (mut held, mut footprint_worst) = (0_usize, (0.0_f64, String::new()));
    for axis in AXES {
        let (frame, inverse) = draw(axis, FOOTPRINT_DISTANCE);
        for y in 0..size - 1 {
            for x in 0..size - 1 {
                let normals = [(x, y), (x + 1, y), (x, y + 1)]
                    .map(|(px, py)| normal_under_pixel(inverse, size, px, py));
                let [Some(here), Some(right), Some(below)] = normals else {
                    continue;
                };
                if here.dot(axis.as_dvec3()) < FACING {
                    continue;
                }
                let [(face, s, t), (face_x, s_x, t_x), (face_y, s_y, t_y)] =
                    [here, right, below].map(cube::locate);
                if face_x != face || face_y != face {
                    continue;
                }
                let rho = (s_x - s).hypot(t_x - t).max((s_y - s).hypot(t_y - t)) * texels_per_unit;
                let wanted = rho.log2().clamp(0.0, 1.0) * 255.0;
                let blue = f64::from(frame[at(x, y) + 2]);
                let off = (blue - wanted).abs();
                held += 1;
                if off > footprint_worst.0 {
                    footprint_worst = (
                        off,
                        format!(
                            "looking along {axis:?}, pixel ({x}, {y}) reads a blue of {blue} from \
                             its tile where its footprint of {rho:.3} texels asks for {wanted:.1}"
                        ),
                    );
                }
            }
        }
    }

    let quads = size / 2;
    let (mut edges, mut edge_total) = (0_usize, 0.0_f64);
    let mut edge_worst = (0.0_f64, String::new());
    for (axis, _) in seam_frames() {
        let (frame, inverse) = draw(axis, EDGE_DISTANCE);
        let face_at = |x, y| normal_under_pixel(inverse, size, x, y).map(|n| cube::locate(n).0);
        // Each quad's faces, and the red and blue of its pixels averaged.
        let mut quad = Vec::with_capacity((quads * quads) as usize);
        for qy in 0..quads {
            for qx in 0..quads {
                let pixels =
                    [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dy)| (2 * qx + dx, 2 * qy + dy));
                let faces = pixels.map(|(x, y)| face_at(x, y));
                let mean = |channel: usize| {
                    pixels
                        .iter()
                        .map(|&(x, y)| f64::from(frame[at(x, y) + channel]))
                        .sum::<f64>()
                        / 4.0
                };
                quad.push((faces, mean(0), mean(2)));
            }
        }
        let inside = |(faces, red, blue): ([Option<usize>; 4], f64, f64)| {
            faces[0].is_some()
                && faces.iter().all(|&face| face == faces[0])
                && red > 3.0
                && blue > 3.0
        };
        for qy in 1..quads - 1 {
            for qx in 1..quads - 1 {
                let (faces, _, blue) = quad[(qy * quads + qx) as usize];
                let mut distinct: Vec<_> = faces.iter().flatten().collect();
                distinct.sort_unstable();
                distinct.dedup();
                // An edge between two faces, the whole quad on the globe.
                if faces.iter().any(Option::is_none) || distinct.len() != 2 {
                    continue;
                }
                let beside: Vec<f64> = (qy - 1..=qy + 1)
                    .flat_map(|ny| (qx - 1..=qx + 1).map(move |nx| (ny * quads + nx) as usize))
                    .map(|index| quad[index])
                    .filter(|&neighbor| inside(neighbor))
                    .map(|(_, _, blue)| blue)
                    .collect();
                if beside.len() < 2 {
                    continue;
                }
                let low = beside.iter().copied().fold(f64::INFINITY, f64::min);
                let high = beside.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                let outside = (low - blue).max(blue - high).max(0.0);
                edges += 1;
                edge_total += outside;
                if outside > edge_worst.0 {
                    edge_worst = (
                        outside,
                        format!(
                            "looking along {axis:?}, the quad at ({}, {}) across a face edge reads \
                             a blue of {blue:.1} from its tiles, outside the {low:.1} to {high:.1} \
                             of the quads beside it",
                            2 * qx,
                            2 * qy
                        ),
                    );
                }
            }
        }
    }
    let edge_mean = edge_total / f64::from(u32::try_from(edges).expect("a few thousand quads"));
    println!(
        "minified tiles: {held} pixels facing the camera from {FOOTPRINT_DISTANCE} radii, within \
         {:.1} steps of their footprints; {edges} quads across an edge from {EDGE_DISTANCE} radii, \
         within {:.1} steps of their neighbors' range and {edge_mean:.2} on average",
        footprint_worst.0, edge_worst.0
    );
    assert!(
        held > 1000 && edges > 500,
        "only {held} pixels face the camera and {edges} quads lie across an edge, too few for \
         the case to mean anything"
    );
    assert!(
        footprint_worst.0 <= FOOTPRINT_STEPS,
        "{}: another level of detail, {:.1} steps away",
        footprint_worst.1,
        footprint_worst.0
    );
    assert!(
        edge_mean <= EDGE_MEAN_STEPS,
        "the quads across an edge lie {edge_mean:.2} steps outside their range on average"
    );
    assert!(
        edge_worst.0 <= EDGE_LEVEL_STEPS,
        "{}: its level of detail jumps at the edge, {:.1} steps",
        edge_worst.1,
        edge_worst.0
    );
}

/// In blend mode the day half of a cell refines the day floor with the day's
/// ocean color and the night half the night floor with the night's: over a
/// table whose day half is the floor and whose night half is ocean, the lit
/// side shows the day floor and the dark side the night's ocean.
#[test]
fn blend_mode_reads_each_half_of_the_page_table_for_its_own_surface() {
    let ctx = render_ctx();
    let geometry = CODED_TILES;
    let finest = Geometry::level_of(geometry.face);
    let cells = u16::try_from(geometry.face / geometry.tile).expect("a few cells");
    let everywhere: std::collections::HashSet<TileKey> = (0..6_u8)
        .flat_map(|face| {
            (0..cells).flat_map(move |row| {
                (0..cells).map(move |col| TileKey {
                    level: finest,
                    face,
                    row,
                    col,
                })
            })
        })
        .collect();
    let nowhere = std::collections::HashSet::new();
    let mut table = PageTable::new(geometry);
    table.rewrite(
        [
            Some(PageSurface {
                pack: PackKind::Day(0),
                ocean: &nowhere,
            }),
            Some(PageSurface {
                pack: PackKind::Night,
                ocean: &everywhere,
            }),
        ],
        &TileLayers::new(1),
        &CellLevels::finest(&geometry),
    );
    let pages = create_page_table(&ctx.device, &ctx.queue, &table);
    let day_floor = create_solid_cube(&ctx.device, &ctx.queue, [[200, 40, 40, 255]; 6]);
    let night_floor = create_solid_cube(&ctx.device, &ctx.queue, [[40, 40, 200, 255]; 6]);
    let flat = create_solid_texture(&ctx.device, &ctx.queue, [0, 0, 0, 255]);
    let bind_group = bind_group_with(
        &ctx,
        &flat,
        &ctx.setup.surface_sampler,
        [&day_floor, &night_floor, &ctx.setup.placeholders.cube],
        [&ctx.setup.placeholders.tiles[0], &pages],
    );
    let size = 64;
    let night_ocean = [20, 160, 20, 255];
    let base = Uniforms {
        terminator_width: 0.2,
        day_ocean: u32::from_le_bytes([90, 90, 90, 255]),
        night_ocean: u32::from_le_bytes(night_ocean),
        ..with_tiles(&looking_along(size, glam::Vec3::Z), &geometry)
    };

    let lit = Uniforms {
        sun_dir: [0.0, 0.0, 1.0],
        ..base
    };
    let day = middle_pixel(&render_with(&ctx, &lit, &bind_group, size, size), size);
    assert!(
        close(day, [200, 40, 40], 2),
        "the lit side shows the day floor, which the day half names: {day:?}"
    );
    let dark = Uniforms {
        sun_dir: [0.0, 0.0, -1.0],
        ..base
    };
    let night = middle_pixel(&render_with(&ctx, &dark, &bind_group, size, size), size);
    let [r, g, b, _] = night_ocean;
    assert!(
        close(night, [r, g, b], 1),
        "the dark side shows the night's ocean, which the night half names: {night:?}"
    );
}
