//! The tiles above the floor: one texture array whose layers hold tiles of the
//! day and of the night alike, and the page table texture the globe's fragment
//! shader reads once per fragment to learn what refines the floor there. What
//! is in the table is decided in `renderer::page_table`.
//!
//! The table is uploaded with one `write_texture` whenever it was rewritten.
//! The queue carries out every write staged before a submit ahead of that
//! submit's commands, so the tiles a rewrite names and the rewrite itself reach
//! the GPU together, and a layer given to another tile is never read through
//! the mapping of the one it held before.
//!
//! Public, like `uniforms`, so the render pipeline's tests drive the upload
//! and the rewrite the renderer uses rather than a copy of them.

use std::collections::{HashMap, HashSet};

use crate::assets::tiles::{
    BlockFormat, Geometry, Pack, PackKind, TILE_LEVELS, TileKey, blob_bytes, decode_bc7, mip_levels,
};

pub use super::page_table::{
    CellLevels, MAX_TILE_LAYERS, PageEntry, PageSurface, PageTable, TileId, TileLayers,
};
use super::surface::{CubeLevel, write_cube_level};

/// Layers the tile array is created with on a GPU where the device allows as
/// many: 1.7 times the tiles the worst 4K frame wants in view for the day and
/// 1.3 times the worst in blend mode at the default shading (plan departures
/// 18 and 22).
pub const TILE_LAYER_BUDGET: u32 = 900;

/// Layers the tile array is created with on a CPU adapter, whose layers are
/// RGBA8 in system memory, four times a BC7 layer, and whose sampler without
/// anisotropy wants fewer tiles (plan departure 22).
pub const CPU_TILE_LAYER_BUDGET: u32 = 640;

/// A tile to make resident: its texels, and the layer to put it in when the
/// caller has chosen one.
#[derive(Debug)]
pub struct TileUpload {
    pub id: TileId,
    pub texels: TileTexels,
    /// A layer another tile holds is taken from that tile. `None` keeps the
    /// layer the tile already has, or takes the lowest free one.
    pub layer: Option<u32>,
}

/// The levels of a tile's layer, finest first, in one of the two forms an
/// upload takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TileTexels {
    /// BC7 blocks, the blob as [`Pack::read`] returns it. An array in RGBA8
    /// decodes them at upload, on the thread that uploads.
    Blocks(Vec<u8>),
    /// RGBA8 texels as [`decode_tile`] makes them, for an array in RGBA8, so
    /// that the decode can happen on another thread.
    Decoded(Vec<u8>),
}

impl TileTexels {
    /// The bytes an upload hands the queue.
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::Blocks(bytes) | Self::Decoded(bytes) => bytes.len(),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Decode a tile's BC7 blob, a layer of `layer` texels and its mips, to the
/// RGBA8 levels an array in RGBA8 takes, finest first.
pub fn decode_tile(blob: &[u8], layer: u32) -> Result<Vec<u8>, String> {
    let expected = blob_bytes(BlockFormat::Bc7, layer, TILE_LEVELS);
    if blob.len() != expected {
        return Err(format!(
            "a blob of {} bytes, where a layer of {layer} px is {expected}",
            blob.len()
        ));
    }
    let mut texels = Vec::with_capacity(4 * expected);
    for mip in mip_levels(BlockFormat::Bc7, layer, TILE_LEVELS) {
        texels.extend(decode_bc7(
            &blob[mip.offset..mip.offset + mip.len],
            mip.size,
            mip.size,
        )?);
    }
    Ok(texels)
}

/// What a surface's pack says about its tiles without reading one: which are
/// constant ocean, and the color they stand for.
#[derive(Debug)]
struct OceanCells {
    color: [u8; 4],
    tiles: HashSet<TileKey>,
}

/// The tile array, the page table, and what each holds, for one device.
pub struct SurfaceTiles {
    geometry: Geometry,
    /// The format the array is created in: BC7 where the device samples the
    /// blocks, RGBA8 decoded from them where it does not.
    format: wgpu::TextureFormat,
    layers: TileLayers,
    /// Created with the first tile, so a device that never draws one never
    /// holds the array.
    array: Option<(wgpu::Texture, wgpu::TextureView)>,
    /// The day packs and the night pack handed over so far.
    ocean: HashMap<PackKind, OceanCells>,
    /// The month in force, whose day pack the day half names once it has
    /// been handed over, and no other month's; the day half draws the floor
    /// until then.
    month: Option<usize>,
    /// The finest level each cell may draw, the wanted set's; the finest
    /// tiled level everywhere until one is set.
    cap: CellLevels,
    table: PageTable,
    page: wgpu::Texture,
    page_view: wgpu::TextureView,
}

impl SurfaceTiles {
    /// A page table that draws the floor everywhere, and room for `capacity`
    /// layers once the first tile comes.
    ///
    /// # Panics
    ///
    /// If `geometry` cannot be cut, which a pack built under it would already
    /// have refused.
    #[must_use]
    pub fn new(
        device: &wgpu::Device,
        geometry: Geometry,
        format: wgpu::TextureFormat,
        capacity: u32,
    ) -> Self {
        geometry
            .check()
            .unwrap_or_else(|e| panic!("the tile geometry: {e}"));
        let table = PageTable::new(geometry);
        let page = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("page_table"),
            size: wgpu::Extent3d {
                width: table.cells(),
                height: table.cells(),
                depth_or_array_layers: 6,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Uint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let page_view = page.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        Self {
            geometry,
            format,
            layers: TileLayers::new(capacity.min(MAX_TILE_LAYERS)),
            array: None,
            ocean: HashMap::new(),
            month: None,
            cap: CellLevels::finest(&geometry),
            table,
            page,
            page_view,
        }
    }

    #[must_use]
    pub fn geometry(&self) -> Geometry {
        self.geometry
    }

    #[must_use]
    pub fn layers(&self) -> &TileLayers {
        &self.layers
    }

    #[must_use]
    pub fn table(&self) -> &PageTable {
        &self.table
    }

    #[must_use]
    pub fn page_view(&self) -> &wgpu::TextureView {
        &self.page_view
    }

    /// The array's view, once a tile has been uploaded.
    #[must_use]
    pub fn array_view(&self) -> Option<&wgpu::TextureView> {
        self.array.as_ref().map(|(_, view)| view)
    }

    /// The textures held, with the labels they carry.
    pub fn textures(&self) -> impl Iterator<Item = (&'static str, &wgpu::Texture)> {
        std::iter::once(("page_table", &self.page)).chain(
            self.array
                .as_ref()
                .map(|(texture, _)| ("tile_array", texture)),
        )
    }

    /// The constant ocean colors of the month in force's day pack and of the
    /// night, RGBA8, zero for a surface whose pack has not come.
    #[must_use]
    pub fn ocean_colors(&self) -> [[u8; 4]; 2] {
        let color = |kind: Option<PackKind>| {
            kind.and_then(|kind| self.ocean.get(&kind))
                .map_or([0; 4], |cells| cells.color)
        };
        [color(self.day()), color(Some(PackKind::Night))]
    }

    /// The day pack the day half names, the month in force's.
    fn day(&self) -> Option<PackKind> {
        self.month.map(PackKind::Day)
    }

    /// The month whose day pack the day half names, once its pack has been
    /// handed over.
    #[must_use]
    pub fn day_month(&self) -> Option<usize> {
        self.month
            .filter(|&month| self.ocean.contains_key(&PackKind::Day(month)))
    }

    /// Make `month`, January 0, the month in force, whose tiles the day half
    /// names from now on, and no other month's; until its pack has been
    /// handed over the day half draws the floor. Rewrites the table if that
    /// changes it, and returns whether it did.
    pub fn set_month(&mut self, queue: &wgpu::Queue, month: usize) -> bool {
        let before = self.day_month();
        self.month = Some(month);
        if self.day_month() == before {
            return false;
        }
        self.publish(queue);
        true
    }

    /// Every tile the table names, in either half, each once.
    #[must_use]
    pub fn named(&self) -> Vec<TileId> {
        let cells = self.table.cells();
        let mut named = HashSet::new();
        for face in 0..6_u8 {
            for row in 0..cells {
                for col in 0..cells {
                    for entry in self.table.at(face, row, col).into_iter().flatten() {
                        if let PageEntry::Tile { layer, .. } = entry
                            && let Some(id) = self.layers.holder(layer)
                        {
                            named.insert(id);
                        }
                    }
                }
            }
        }
        named.into_iter().collect()
    }

    /// Whether `pack`'s tiles are cut the way this table and array take them.
    pub fn accepts(&self, pack: &Pack) -> Result<(), String> {
        if matches!(pack.kind(), PackKind::Mask) || pack.format() != BlockFormat::Bc7 {
            return Err(format!(
                "a {:?} pack in {:?} has no tiles to draw",
                pack.kind(),
                pack.format()
            ));
        }
        let cut = (pack.tile(), pack.gutter(), pack.tile_levels());
        let drawn = (self.geometry.tile, self.geometry.gutter, TILE_LEVELS);
        if cut != drawn {
            return Err(format!(
                "the pack's tiles are {cut:?} (tile, gutter, levels), the renderer draws {drawn:?}"
            ));
        }
        Ok(())
    }

    /// Take what a day or night pack says about its tiles without reading
    /// any, beside every other month's, and rewrite the table if the pack is
    /// one it names: the night, or the day pack of the month in force, which
    /// [`Self::set_month`] names. Returns whether it rewrote the table.
    pub fn add_pack(&mut self, queue: &wgpu::Queue, pack: &Pack) -> Result<bool, String> {
        self.accepts(pack)?;
        let tiles = pack
            .entries()
            .iter()
            .filter(|entry| entry.ocean)
            .map(|entry| entry.key)
            .collect();
        let kind = pack.kind();
        self.ocean.insert(
            kind,
            OceanCells {
                color: pack.ocean(),
                tiles,
            },
        );
        let named = kind == PackKind::Night || Some(kind) == self.day();
        if named {
            self.publish(queue);
        }
        Ok(named)
    }

    /// Let go of what `kind`'s pack said about its tiles, for a floor that is
    /// let go of. The table never names a pack other than the month in force's
    /// and the night's, so nothing it draws changes.
    pub fn forget_pack(&mut self, kind: PackKind) {
        debug_assert!(
            kind != PackKind::Night && Some(kind) != self.day(),
            "{kind:?} is a pack the table names"
        );
        self.ocean.remove(&kind);
    }

    /// Make `tiles` resident and rewrite the table over them.
    ///
    /// A tile whose texels do not have the layout of the geometry's layers in
    /// a form the array takes, or that cannot be placed, is left out and
    /// returned with the reason; the others are uploaded. On a device that
    /// does not sample BC7, blocks that were not decoded already are decoded
    /// here.
    pub fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        tiles: Vec<TileUpload>,
    ) -> Vec<(TileId, String)> {
        let mut failed = Vec::new();
        for tile in tiles {
            if let Err(why) = self.place(device, queue, &tile) {
                failed.push((tile.id, why));
            }
        }
        self.publish(queue);
        failed
    }

    /// Give one tile a layer and stage the upload of its levels.
    fn place(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        tile: &TileUpload,
    ) -> Result<(), String> {
        let levels = self.levels_of(&tile.texels)?;
        let (layer, _) = self.layers.claim(tile.id, tile.layer)?;
        if self.array.is_none() {
            self.array = Some(create_array(
                device,
                &self.geometry,
                self.format,
                self.layers.capacity(),
            ));
        }
        let (texture, _) = self.array.as_ref().expect("created above");
        for (level, (size, texels)) in (0..).zip(&levels) {
            write_cube_level(
                queue,
                texture,
                CubeLevel {
                    face: layer,
                    level,
                    size: *size,
                },
                texels,
            );
        }
        Ok(())
    }

    /// Free the layers `tiles` hold and rewrite the table without them.
    pub fn evict(&mut self, queue: &wgpu::Queue, tiles: &[TileId]) {
        for &id in tiles {
            self.layers.release(id);
        }
        self.publish(queue);
    }

    /// Let go of every tile and of the array itself, whose memory goes with
    /// it, and rewrite the table without them. The next tile uploaded creates
    /// the array again.
    pub fn purge(&mut self, queue: &wgpu::Queue) {
        self.layers = TileLayers::new(self.layers.capacity());
        if let Some((texture, _)) = self.array.take() {
            texture.destroy();
        }
        self.publish(queue);
    }

    /// The finest level each cell may draw from now.
    #[must_use]
    pub fn cap(&self) -> &CellLevels {
        &self.cap
    }

    /// Hold every cell to the level `cap` names there from now on, and
    /// rewrite the table if that changes it. Returns whether it did.
    ///
    /// # Panics
    ///
    /// If `cap` is cut for another geometry.
    pub fn set_cap(&mut self, queue: &wgpu::Queue, cap: CellLevels) -> bool {
        assert_eq!(cap.cells(), self.table.cells(), "a cap for another table");
        if cap == self.cap {
            return false;
        }
        self.cap = cap;
        self.publish(queue);
        true
    }

    /// The texels or blocks of each level of a tile's layer, in the array's
    /// format, with the level's width.
    fn levels_of(&self, texels: &TileTexels) -> Result<Vec<(u32, Vec<u8>)>, String> {
        let layer = self.geometry.layer();
        let rgba = self.format == wgpu::TextureFormat::Rgba8Unorm;
        match texels {
            TileTexels::Blocks(blob) if rgba => rgba_levels(&decode_tile(blob, layer)?, layer),
            TileTexels::Blocks(blob) => {
                let expected = blob_bytes(BlockFormat::Bc7, layer, TILE_LEVELS);
                if blob.len() != expected {
                    return Err(format!(
                        "a blob of {} bytes, where a layer of {layer} px is {expected}",
                        blob.len()
                    ));
                }
                Ok(mip_levels(BlockFormat::Bc7, layer, TILE_LEVELS)
                    .into_iter()
                    .map(|mip| (mip.size, blob[mip.offset..mip.offset + mip.len].to_vec()))
                    .collect())
            }
            TileTexels::Decoded(texels) if rgba => rgba_levels(texels, layer),
            TileTexels::Decoded(_) => {
                Err(format!("decoded texels for an array in {:?}", self.format))
            }
        }
    }

    /// Rewrite the table from what is resident and stage its upload.
    fn publish(&mut self, queue: &wgpu::Queue) {
        let surface = |kind: PackKind| {
            self.ocean.get(&kind).map(|cells| PageSurface {
                pack: kind,
                ocean: &cells.tiles,
            })
        };
        let surfaces = [self.day().and_then(surface), surface(PackKind::Night)];
        self.table.rewrite(surfaces, &self.layers, &self.cap);
        let cells = self.table.cells();
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.page,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(self.table.entries()),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * cells),
                rows_per_image: Some(cells),
            },
            wgpu::Extent3d {
                width: cells,
                height: cells,
                depth_or_array_layers: 6,
            },
        );
    }
}

/// The levels of a layer of `layer` RGBA8 texels, finest first, with each
/// level's width.
fn rgba_levels(texels: &[u8], layer: u32) -> Result<Vec<(u32, Vec<u8>)>, String> {
    let sizes = (0..TILE_LEVELS).map(|level| layer >> level);
    let bytes = |size: u32| 4 * (size * size) as usize;
    let expected: usize = sizes.clone().map(bytes).sum();
    if texels.len() != expected {
        return Err(format!(
            "{} decoded bytes, where a layer of {layer} px is {expected}",
            texels.len()
        ));
    }
    let mut rest = texels;
    Ok(sizes
        .map(|size| {
            let (level, tail) = rest.split_at(bytes(size));
            rest = tail;
            (size, level.to_vec())
        })
        .collect())
}

fn create_array(
    device: &wgpu::Device,
    geometry: &Geometry,
    format: wgpu::TextureFormat,
    layers: u32,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("tile_array"),
        size: wgpu::Extent3d {
            width: geometry.layer(),
            height: geometry.layer(),
            depth_or_array_layers: layers,
        },
        mip_level_count: TILE_LEVELS,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    (texture, view)
}
