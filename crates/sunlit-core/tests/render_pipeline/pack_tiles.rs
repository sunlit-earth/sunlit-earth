//! A pack's own tiles, through the renderer's upload and page table.

use sunlit_core::assets::tiles::{Geometry, PackKind, TileKey};
use sunlit_core::renderer::tiles::{CellLevels, PageEntry, TileId};
use sunlit_core::renderer::uniforms::Uniforms;

use crate::common;
use crate::context::{
    RenderContext, bind_group_with, create_cube, create_solid_texture, looking_along,
    normal_under_pixel, production_shaders, render_ctx, render_with,
};
use crate::cube::{MIP_MARKER, to_byte};
use crate::tiles::{cell_under, with_tiles};

/// What the Earth fixture's packs are cut to here, as the golden suite cuts
/// them: `EARTH_GEOMETRY` in `tests/golden.rs` says how it relates to the
/// shipped one.
const EARTH_TILES: Geometry = Geometry {
    face: 256,
    levels: 2,
    tile: 32,
    gutter: 4,
    floor: 64,
    mask: 128,
};

/// The level 0 texels of a pack entry's blob, decoded, and its width.
fn decoded_level(
    pack: &sunlit_core::assets::tiles::Pack,
    key: TileKey,
    level: usize,
) -> (u32, Vec<u8>) {
    let entry = pack.find(key).expect("the pack indexes every tile");
    let blob = pack.read(entry).expect("read a blob");
    let mip = pack.mips(entry)[level];
    let texels = sunlit_core::assets::tiles::decode_bc7(
        &blob[mip.offset..mip.offset + mip.len],
        mip.size,
        mip.size,
    )
    .expect("decode a blob");
    (mip.size, texels)
}

/// Face `face` of a surface pack at the tiled level `level` as one plane of
/// RGBA8, from the interiors of its tiles decoded, a tile the pack flags
/// constant ocean in the pack's ocean color.
fn assembled_face(pack: &sunlit_core::assets::tiles::Pack, level: u8, face: u8) -> Vec<u8> {
    let (tile, gutter) = (pack.tile() as usize, pack.gutter() as usize);
    let size = 1_usize << level;
    let per_side = u16::try_from(size / tile).expect("a few tiles");
    let mut plane = vec![0_u8; size * size * 4];
    for row in 0..per_side {
        for col in 0..per_side {
            let key = TileKey {
                level,
                face,
                row,
                col,
            };
            let entry = pack.find(key).expect("the pack indexes every tile");
            let layer = tile + 2 * gutter;
            let texels = if entry.ocean {
                pack.ocean().repeat(layer * layer)
            } else {
                decoded_level(pack, key, 0).1
            };
            for y in 0..tile {
                let from = ((y + gutter) * layer + gutter) * 4;
                let to = ((usize::from(row) * tile + y) * size + usize::from(col) * tile) * 4;
                plane[to..to + tile * 4].copy_from_slice(&texels[from..from + tile * 4]);
            }
        }
    }
    plane
}

/// A pack's floor as a cube with its full mip chain, decoded.
fn floor_cube(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pack: &sunlit_core::assets::tiles::Pack,
) -> wgpu::TextureView {
    let faces: Vec<_> = pack.entries().iter().filter(|e| e.whole_face).collect();
    let size = 1_u32 << faces[0].key.level;
    let levels = u32::try_from(pack.mips(faces[0]).len()).expect("a short chain");
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("test_floor"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 6,
        },
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (face, entry) in (0..).zip(&faces) {
        for level in 0..levels {
            let (width, texels) = decoded_level(pack, entry.key, level as usize);
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: level,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: face,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &texels,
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
        dimension: Some(wgpu::TextureViewDimension::Cube),
        ..Default::default()
    })
}

/// A compute entry point appended to the production shaders: every texel of
/// both levels of one layer of the tile array, the finest level first.
fn tile_probe(layer: u32, size: u32) -> String {
    format!(
        "
@group(1) @binding(0) var<storage, read_write> probed_texels: array<vec4<f32>>;

@compute @workgroup_size(64)
fn tile_probe(@builtin(global_invocation_id) id: vec3<u32>) {{
    let fine = {size}u * {size}u;
    let coarse = ({size}u / 2u) * ({size}u / 2u);
    if id.x >= fine + coarse {{
        return;
    }}
    if id.x < fine {{
        probed_texels[id.x] = textureLoad(tile_array, vec2<u32>(id.x % {size}u, id.x / {size}u), {layer}u, 0);
    }} else {{
        let i = id.x - fine;
        let half = {size}u / 2u;
        probed_texels[id.x] = textureLoad(tile_array, vec2<u32>(i % half, i / half), {layer}u, 1);
    }}
}}
"
    )
}

/// The RGBA8 texels the tile array holds at `layer`, both levels, as bytes.
fn probe_tile_layer(
    ctx: &RenderContext,
    array: &wgpu::TextureView,
    layer: u32,
    size: u32,
) -> Vec<u8> {
    let shader = ctx
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tile_probe_shader"),
            source: wgpu::ShaderSource::Wgsl(production_shaders(&tile_probe(layer, size)).into()),
        });
    let pipeline = ctx
        .device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("tile_probe_pipeline"),
            layout: None,
            module: &shader,
            entry_point: Some("tile_probe"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });
    let count = size * size + (size / 2) * (size / 2);
    let output_size = u64::from(count) * 16;
    let output = ctx.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("tile_probe_output"),
        size: output_size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let tiles_group = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 7,
            resource: wgpu::BindingResource::TextureView(array),
        }],
    });
    let output_group = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(1),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: output.as_entire_binding(),
        }],
    });
    let mut encoder = ctx
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: None,
            timestamp_writes: None,
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &tiles_group, &[]);
        pass.set_bind_group(1, &output_group, &[]);
        pass.dispatch_workgroups(count.div_ceil(64), 1, 1);
    }
    ctx.queue.submit(std::iter::once(encoder.finish()));
    let data = common::read_buffer(&ctx.device, &ctx.queue, &output, output_size);
    bytemuck::cast_slice::<u8, f32>(&data)
        .iter()
        .map(|&v| to_byte(f64::from(v)))
        .collect()
}

/// How far a pixel drawn from a tile may be from the same pixel drawn from a
/// cube of the texels the tile was cut from, in steps of 255 on any channel:
/// the two read the same texels through one sampler, so what is left is the
/// arithmetic that places a sample in a layer rather than on a cube face.
const TILE_MATCH: u8 = 3;

/// A day pack's tiles, uploaded through the renderer's own upload into an RGBA8
/// array, which is what a CPU adapter and an adapter without block
/// compression get, are drawn in their cells as the texels they were cut from.
///
/// The Earth fixture is cut to the golden suite's geometry, a fixed set of
/// tiles of +Z is uploaded, and the globe is drawn looking down on +Z. Each
/// pixel, by the cell the surface under it lies in, is held to what that cell
/// names: a cell of a finest tile to a frame drawn from a cube of the finest
/// level's texels, a cell of a coarse tile to one of the coarse level's, a cell
/// of constant ocean to the pack's ocean color, and a cell of the floor to a
/// frame drawn from the floor alone. The layers themselves hold the blocks
/// decoded, level for level.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one case, its setup and its three comparisons"
)]
fn a_packs_tiles_are_drawn_in_their_cells_as_the_texels_they_were_cut_from() {
    use std::sync::atomic::AtomicBool;

    use sunlit_core::assets::cube_layout::CubeTextures;
    use sunlit_core::assets::tiles::{self, Pack};
    use sunlit_core::renderer::tiles::{SurfaceTiles, TileTexels, TileUpload};

    let scratch = common::test_support::ScratchDir::new("render_pipeline_tiles");
    common::test_support::write_earth_fixture(&scratch.join("textures"));
    let textures = CubeTextures::resolve(&scratch.join("textures"));
    let cache = scratch.join("cache");
    let day = PackKind::Day(6);
    tiles::ensure_pack(
        &cache,
        day,
        &textures,
        &EARTH_TILES,
        &AtomicBool::new(false),
    )
    .expect("cut the Earth fixture's July");
    let pack = Pack::open(&tiles::pack_path(&cache, day)).expect("open it");
    let geometry = EARTH_TILES;
    let finest = Geometry::level_of(geometry.face);
    let face = 4_u8;

    let per_side = u16::try_from(geometry.face / geometry.tile).expect("a few cells");
    let mut wanted = Vec::new();
    for row in 0..per_side {
        for col in 0..per_side {
            let fine = TileKey {
                level: finest,
                face,
                row,
                col,
            };
            let coarse = TileKey {
                level: finest - 1,
                face,
                row: row / 2,
                col: col / 2,
            };
            if row % 2 == 0 && col % 2 == 0 && (row / 2 + col / 2) % 2 == 0 {
                wanted.push(coarse);
            }
            if (row + 2 * col) % 3 == 0 {
                wanted.push(fine);
            }
        }
    }
    let uploads: Vec<TileUpload> = wanted
        .iter()
        .filter_map(|&key| {
            let entry = pack.find(key).expect("the pack indexes every tile");
            (!entry.ocean).then(|| TileUpload {
                id: TileId { pack: day, key },
                texels: TileTexels::Blocks(pack.read(entry).expect("read a tile")),
                layer: None,
            })
        })
        .collect();
    let first = uploads[0].id;

    let ctx = render_ctx();
    let mut surface_tiles =
        SurfaceTiles::new(&ctx.device, geometry, wgpu::TextureFormat::Rgba8Unorm, 64);
    surface_tiles
        .add_pack(&ctx.queue, &pack)
        .expect("a day pack");
    assert!(
        surface_tiles.set_month(&ctx.queue, 6),
        "the day half names July's tiles once July is the month in force"
    );
    let failed = surface_tiles.upload(&ctx.device, &ctx.queue, uploads);
    assert!(failed.is_empty(), "every tile uploads: {failed:?}");
    let array = surface_tiles
        .array_view()
        .expect("the first tile made the array");

    let layer = surface_tiles.layers().layer_of(first).expect("resident");
    let probed = probe_tile_layer(&ctx, array, layer, geometry.layer());
    let (_, fine_texels) = decoded_level(&pack, first.key, 0);
    let (_, coarse_texels) = decoded_level(&pack, first.key, 1);
    assert!(
        probed == [fine_texels, coarse_texels].concat(),
        "layer {layer} holds {:?} decoded, level for level",
        first.key
    );

    let floor = floor_cube(&ctx.device, &ctx.queue, &pack);
    let reference = |level: u8| {
        let size = 1_u32 << level;
        let plane = assembled_face(&pack, level, face);
        create_cube(&ctx.device, &ctx.queue, size, |f| {
            if f == usize::from(face) {
                plane.clone()
            } else {
                MIP_MARKER.repeat((size * size) as usize)
            }
        })
    };
    let (fine_cube, coarse_cube) = (reference(finest), reference(finest - 1));
    let size = 256;
    let uniforms = with_tiles(&looking_along(size, glam::Vec3::Z), &geometry);
    let ocean = pack.ocean();
    let uniforms = Uniforms {
        day_ocean: u32::from_le_bytes(ocean),
        ..uniforms
    };
    let flat = create_solid_texture(&ctx.device, &ctx.queue, [0, 0, 0, 255]);
    let dummy = &ctx.setup.placeholders.cube;
    let draw = |cube: &wgpu::TextureView, tiles: [&wgpu::TextureView; 2]| {
        let group = bind_group_with(
            &ctx,
            &flat,
            &ctx.setup.surface_sampler,
            [cube, dummy, dummy],
            tiles,
        );
        render_with(&ctx, &uniforms, &group, size, size)
    };
    let [no_tiles, no_pages] = &ctx.setup.placeholders.tiles;
    let tiled = draw(&floor, [array, surface_tiles.page_view()]);
    let from_floor = draw(&floor, [no_tiles, no_pages]);
    let from_fine = draw(&fine_cube, [no_tiles, no_pages]);
    let from_coarse = draw(&coarse_cube, [no_tiles, no_pages]);

    let inverse = glam::Mat4::from_cols_array(&uniforms.mvp)
        .as_dmat4()
        .inverse();
    let pixel = |frame: &[u8], at: usize| [frame[at], frame[at + 1], frame[at + 2]];
    let apart = |a: [u8; 3], b: [u8; 3]| {
        a.iter()
            .zip(b)
            .map(|(x, y)| x.abs_diff(y))
            .max()
            .unwrap_or(0)
    };
    let mut checked = std::collections::BTreeMap::new();
    // Summed over the pixels of finest tiles: how far each is from the finest
    // level's frame, and how far that frame is from the coarse level's.
    let (mut off_finest, mut levels_apart) = (0_u64, 0_u64);
    for y in 0..size {
        for x in 0..size {
            let normal = normal_under_pixel(inverse, size, x, y).expect("the globe overfills");
            let (on, row, col, within) = cell_under(normal, surface_tiles.table().cells());
            assert_eq!(on, face, "the frame shows +Z alone");
            if within.min_element() < 0.15 || within.max_element() > 0.85 {
                continue;
            }
            let at = ((y * size + x) * 4) as usize;
            let seen = pixel(&tiled, at);
            let entry = surface_tiles.table().at(face, row, col)[0].expect("an entry");
            let (kind, expected, tolerance) = match entry {
                PageEntry::Tile { steps: 0, .. } => {
                    off_finest += u64::from(apart(seen, pixel(&from_fine, at)));
                    levels_apart +=
                        u64::from(apart(pixel(&from_fine, at), pixel(&from_coarse, at)));
                    ("a finest tile", pixel(&from_fine, at), TILE_MATCH)
                }
                PageEntry::Tile { .. } => ("a coarse tile", pixel(&from_coarse, at), TILE_MATCH),
                PageEntry::Ocean => ("ocean", [ocean[0], ocean[1], ocean[2]], 1),
                PageEntry::Floor => ("the floor", pixel(&from_floor, at), 1),
            };
            assert!(
                apart(seen, expected) <= tolerance,
                "pixel ({x}, {y}) in cell ({row}, {col}), {kind}, is {seen:?}, where {expected:?} was drawn"
            );
            *checked.entry(kind).or_insert(0_usize) += 1;
        }
    }
    println!("pixels checked against each source: {checked:?}");
    for kind in ["a finest tile", "a coarse tile", "ocean", "the floor"] {
        assert!(
            checked.get(kind).copied().unwrap_or(0) > 1_000,
            "too few pixels were drawn from {kind} to mean anything: {checked:?}"
        );
    }
    println!(
        "finest tiles: {off_finest} steps from the finest level in all, which is {levels_apart} from the coarse"
    );
    assert!(
        levels_apart > 4 * off_finest.max(1),
        "the two levels are too alike here for a match to the finest to mean anything"
    );

    // Capped at the floor, the same resident set draws the floor alone.
    let floor_level = Geometry::level_of(geometry.floor);
    let capped = CellLevels::uniform(&geometry, floor_level);
    assert!(surface_tiles.set_cap(&ctx.queue, capped.clone()));
    assert!(
        !surface_tiles.set_cap(&ctx.queue, capped),
        "the same cap again"
    );
    let array = surface_tiles.array_view().expect("still there");
    let capped = draw(&floor, [array, surface_tiles.page_view()]);
    assert!(
        capped == from_floor,
        "a cap at the floor draws the floor wherever tiles are resident"
    );
}
