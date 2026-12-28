//! What refines the floor at each cell of the globe, on the CPU: the tiles the
//! array's layers hold, how fine each cell may draw, and the page table made
//! from the two.
//!
//! The page table is an `R32Uint` array of six layers, one per face, with one
//! cell per tile of the finest level. The low 16 bits of a cell say what the
//! day draws there and the high 16 bits what the night draws, so blend mode
//! learns both from one load. Each half is a [`PageEntry`]: the floor, the
//! constant ocean color of the surface's pack, or a layer of the array and how
//! many levels coarser than the finest the tile in it is, which is the best
//! resident ancestor of the cell. The table is rewritten whole whenever what is
//! resident changes.

use std::collections::{HashMap, HashSet};

use crate::assets::tiles::{Geometry, MAX_TILED_LEVELS, PackKind, TileKey};

const LAYER_BITS: u32 = 12;
const STEPS_SHIFT: u32 = 12;
const KIND_SHIFT: u32 = 14;
const KIND_OCEAN: u16 = 1;
const KIND_TILE: u16 = 2;

/// The most layers a page table entry can name.
pub const MAX_TILE_LAYERS: u32 = 1 << LAYER_BITS;

/// How many steps up the bits between the layer and the kind tell apart.
const STEP_VALUES: u32 = 1 << (KIND_SHIFT - STEPS_SHIFT);

const _: () = assert!(
    MAX_TILED_LEVELS <= STEP_VALUES,
    "a page table entry has too few bits for the levels a geometry may have"
);

/// What one surface draws from at one cell of the page table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageEntry {
    /// The floor cube.
    Floor,
    /// The constant ocean color of the surface's pack.
    Ocean,
    /// Layer `layer` of the tile array, which holds a tile `steps` levels
    /// coarser than the finest.
    Tile { layer: u32, steps: u32 },
}

impl PageEntry {
    /// The 16 bits the shader reads: the kind in bits 14 and 15, the steps in
    /// 12 and 13, the layer in 0 to 11.
    ///
    /// # Panics
    ///
    /// If the layer or the steps do not fit their bits, which the tile array's
    /// capacity and the geometry's check rule out: the check holds a
    /// geometry's `levels` to [`MAX_TILED_LEVELS`], and a tile is fewer steps
    /// up than there are levels.
    #[must_use]
    pub fn encode(self) -> u16 {
        match self {
            Self::Floor => 0,
            Self::Ocean => KIND_OCEAN << KIND_SHIFT,
            Self::Tile { layer, steps } => {
                assert!(
                    layer < MAX_TILE_LAYERS && steps < STEP_VALUES,
                    "layer {layer} {steps} levels up does not fit a page table entry"
                );
                let bits = u16::try_from(steps << STEPS_SHIFT | layer).expect("checked above");
                (KIND_TILE << KIND_SHIFT) | bits
            }
        }
    }

    /// The entry `bits` encode, or `None` for a kind no entry has.
    #[must_use]
    pub fn decode(bits: u16) -> Option<Self> {
        let layer = u32::from(bits) & (MAX_TILE_LAYERS - 1);
        let steps = (u32::from(bits) >> STEPS_SHIFT) & (STEP_VALUES - 1);
        match bits >> KIND_SHIFT {
            0 if bits == 0 => Some(Self::Floor),
            KIND_OCEAN if bits == KIND_OCEAN << KIND_SHIFT => Some(Self::Ocean),
            KIND_TILE => Some(Self::Tile { layer, steps }),
            _ => None,
        }
    }
}

/// A tile of one surface: the pack it comes from and where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TileId {
    pub pack: PackKind,
    pub key: TileKey,
}

/// The layers of the tile array and the tile each one holds.
#[derive(Debug)]
pub struct TileLayers {
    held: Vec<Option<TileId>>,
    resident: HashMap<TileId, u32>,
}

impl TileLayers {
    #[must_use]
    pub fn new(capacity: u32) -> Self {
        Self {
            held: vec![None; capacity as usize],
            resident: HashMap::new(),
        }
    }

    #[must_use]
    pub fn capacity(&self) -> u32 {
        u32::try_from(self.held.len()).expect("a capacity that came from a u32")
    }

    /// Layers that hold no tile.
    #[must_use]
    pub fn free(&self) -> u32 {
        self.capacity() - u32::try_from(self.resident.len()).expect("at most the capacity")
    }

    #[must_use]
    pub fn layer_of(&self, id: TileId) -> Option<u32> {
        self.resident.get(&id).copied()
    }

    #[must_use]
    pub fn holder(&self, layer: u32) -> Option<TileId> {
        self.held.get(layer as usize).copied().flatten()
    }

    /// Every resident tile and its layer.
    pub fn resident(&self) -> impl Iterator<Item = (TileId, u32)> {
        self.resident.iter().map(|(&id, &layer)| (id, layer))
    }

    /// Give `id` a layer: `layer` when the caller named one, else the one it
    /// already holds, else the lowest free one. Returns the layer, and the
    /// tile that had to give it up.
    pub fn claim(
        &mut self,
        id: TileId,
        layer: Option<u32>,
    ) -> Result<(u32, Option<TileId>), String> {
        let layer = match layer {
            Some(layer) if layer < self.capacity() => layer,
            Some(layer) => {
                return Err(format!(
                    "layer {layer} of a tile array of {}",
                    self.capacity()
                ));
            }
            None => match self.layer_of(id) {
                Some(layer) => layer,
                None => self
                    .held
                    .iter()
                    .position(Option::is_none)
                    .map(|at| u32::try_from(at).expect("an index below the capacity"))
                    .ok_or_else(|| "every layer of the tile array holds a tile".to_owned())?,
            },
        };
        if let Some(before) = self.resident.insert(id, layer)
            && before != layer
        {
            self.held[before as usize] = None;
        }
        let displaced = self.held[layer as usize]
            .replace(id)
            .filter(|&other| other != id);
        if let Some(other) = displaced {
            self.resident.remove(&other);
        }
        Ok((layer, displaced))
    }

    /// Free the layer `id` holds, and say which it was.
    pub fn release(&mut self, id: TileId) -> Option<u32> {
        let layer = self.resident.remove(&id)?;
        self.held[layer as usize] = None;
        Some(layer)
    }
}

/// The finest level the page table may name at each cell, in the table's
/// layout: the level the wanted set asks for there.
///
/// A tile is sampled at its own two levels only, so one finer than the frame
/// asks for is read at its coarser level clamped and aliases. A cell whose
/// resident tile is finer than its level falls back on a coarser resident
/// ancestor, or on the floor, instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellLevels {
    finest: u8,
    cells: u32,
    levels: Vec<u8>,
}

impl CellLevels {
    /// `level` at every cell of a table cut by `geometry`.
    #[must_use]
    pub fn uniform(geometry: &Geometry, level: u8) -> Self {
        let cells = geometry.face / geometry.tile;
        Self {
            finest: Geometry::level_of(geometry.face),
            cells,
            levels: vec![level; 6 * (cells * cells) as usize],
        }
    }

    /// No cap: the finest tiled level at every cell.
    #[must_use]
    pub fn finest(geometry: &Geometry) -> Self {
        Self::uniform(geometry, Geometry::level_of(geometry.face))
    }

    /// Cells along each side of a face.
    #[must_use]
    pub fn cells(&self) -> u32 {
        self.cells
    }

    #[must_use]
    pub fn at(&self, face: u8, row: u32, col: u32) -> u8 {
        self.levels[self.index(face, row, col)]
    }

    /// Raise every cell `key` covers to at least `key`'s level.
    ///
    /// # Panics
    ///
    /// If `key` is finer than the finest level or lies outside its face.
    pub fn raise(&mut self, key: TileKey) {
        let shift = self
            .finest
            .checked_sub(key.level)
            .unwrap_or_else(|| panic!("{key:?} is finer than level {}", self.finest));
        let span = 1_u32 << shift;
        let (row, col) = (u32::from(key.row) * span, u32::from(key.col) * span);
        assert!(
            row + span <= self.cells && col + span <= self.cells,
            "{key:?} lies outside its face"
        );
        for r in row..row + span {
            for c in col..col + span {
                let at = self.index(key.face, r, c);
                self.levels[at] = self.levels[at].max(key.level);
            }
        }
    }

    fn index(&self, face: u8, row: u32, col: u32) -> usize {
        let cells = self.cells as usize;
        (usize::from(face) * cells + row as usize) * cells + col as usize
    }
}

/// One surface as the page table sees it: the pack its tiles come from, and
/// the tiles that pack flags constant ocean.
#[derive(Clone, Copy, Debug)]
pub struct PageSurface<'a> {
    pub pack: PackKind,
    pub ocean: &'a HashSet<TileKey>,
}

/// The page table on the CPU: what each surface draws at each cell of each
/// face, in the layout the texture takes, face after face and row after row.
#[derive(Debug, Clone)]
pub struct PageTable {
    geometry: Geometry,
    entries: Vec<u32>,
}

impl PageTable {
    /// A table that draws the floor everywhere.
    #[must_use]
    pub fn new(geometry: Geometry) -> Self {
        let cells = geometry.face / geometry.tile;
        Self {
            geometry,
            entries: vec![0; 6 * (cells * cells) as usize],
        }
    }

    /// Cells along each side of a face: the tiles of the finest level.
    #[must_use]
    pub fn cells(&self) -> u32 {
        self.geometry.face / self.geometry.tile
    }

    /// Every cell, as the texture holds it.
    #[must_use]
    pub fn entries(&self) -> &[u32] {
        &self.entries
    }

    fn index(&self, face: u8, row: u32, col: u32) -> usize {
        let cells = self.cells() as usize;
        (usize::from(face) * cells + row as usize) * cells + col as usize
    }

    /// What the day and the night draw at a cell. An entry of no known kind
    /// reads as `None`.
    #[must_use]
    pub fn at(&self, face: u8, row: u32, col: u32) -> [Option<PageEntry>; 2] {
        let bits = self.entries[self.index(face, row, col)];
        [bits & 0xFFFF, bits >> 16]
            .map(|half| PageEntry::decode(u16::try_from(half).expect("sixteen bits")))
    }

    /// Point every cell of both halves at the best that is resident for it no
    /// finer than `cap` allows there: its tile at the cap's level, else the
    /// nearest ancestor that is resident, a layer or constant ocean alike,
    /// else the floor. A half with no surface draws the floor.
    ///
    /// Checked in a debug build: every cell has to name what it resolves to.
    ///
    /// # Panics
    ///
    /// If `cap` is not cut to this table's cells.
    pub fn rewrite(
        &mut self,
        surfaces: [Option<PageSurface<'_>>; 2],
        layers: &TileLayers,
        cap: &CellLevels,
    ) {
        assert_eq!(cap.cells(), self.cells(), "a cap for another table");
        let cells = self.cells();
        for face in 0..6_u8 {
            for row in 0..cells {
                for col in 0..cells {
                    let finest = self.finest_steps(cap, face, row, col);
                    let [day, night] = surfaces.map(|surface| {
                        surface.map_or(PageEntry::Floor, |surface| {
                            self.resolve(surface, layers, face, row, col, finest)
                        })
                    });
                    let at = self.index(face, row, col);
                    self.entries[at] = u32::from(day.encode()) | u32::from(night.encode()) << 16;
                }
            }
        }
        debug_assert_eq!(self.check(surfaces, layers, cap), Ok(()));
    }

    /// The fewest levels coarser than the finest a cell may draw from.
    fn finest_steps(&self, cap: &CellLevels, face: u8, row: u32, col: u32) -> u32 {
        let finest = Geometry::level_of(self.geometry.face);
        u32::from(finest.saturating_sub(cap.at(face, row, col)))
    }

    /// The tile a cell of the finest level lies in, `steps` levels coarser.
    fn ancestor(&self, face: u8, row: u32, col: u32, steps: u32) -> TileKey {
        let finest = Geometry::level_of(self.geometry.face);
        let index = |i: u32| u16::try_from(i >> steps).expect("a tile index");
        TileKey {
            level: finest - u8::try_from(steps).expect("a few levels"),
            face,
            row: index(row),
            col: index(col),
        }
    }

    fn resolve(
        &self,
        surface: PageSurface<'_>,
        layers: &TileLayers,
        face: u8,
        row: u32,
        col: u32,
        finest: u32,
    ) -> PageEntry {
        for steps in finest..self.geometry.levels {
            let key = self.ancestor(face, row, col, steps);
            let id = TileId {
                pack: surface.pack,
                key,
            };
            if let Some(layer) = layers.layer_of(id) {
                return PageEntry::Tile { layer, steps };
            }
            if surface.ocean.contains(&key) {
                return PageEntry::Ocean;
            }
        }
        PageEntry::Floor
    }

    /// Whether every cell names something that is there and no finer than
    /// `cap` allows: a layer that holds the cell's own ancestor at the level
    /// the entry says, of the surface's pack, or an ancestor the pack flags
    /// constant ocean, or the floor, which is resident whenever a surface is
    /// drawn at all.
    ///
    /// It reads the layers from the side the rewrite does not, which layer
    /// holds what rather than where a tile is, so a layer freed or given to
    /// another tile without a rewrite is caught here.
    pub fn check(
        &self,
        surfaces: [Option<PageSurface<'_>>; 2],
        layers: &TileLayers,
        cap: &CellLevels,
    ) -> Result<(), String> {
        if cap.cells() != self.cells() {
            return Err(format!(
                "a cap of {} cells a side for a table of {}",
                cap.cells(),
                self.cells()
            ));
        }
        let cells = self.cells();
        for face in 0..6_u8 {
            for row in 0..cells {
                for col in 0..cells {
                    let finest = self.finest_steps(cap, face, row, col);
                    for (half, (entry, surface)) in self
                        .at(face, row, col)
                        .into_iter()
                        .zip(surfaces)
                        .enumerate()
                    {
                        let cell = || format!("half {half} of cell ({row}, {col}) of face {face}");
                        match (entry, surface) {
                            (None, _) => return Err(format!("{} is no entry", cell())),
                            (Some(PageEntry::Floor), _) => {}
                            (Some(_), None) => {
                                return Err(format!("{} names a tile of no surface", cell()));
                            }
                            (Some(PageEntry::Ocean), Some(surface)) => {
                                let flagged = (finest..self.geometry.levels).any(|steps| {
                                    surface
                                        .ocean
                                        .contains(&self.ancestor(face, row, col, steps))
                                });
                                if !flagged {
                                    return Err(format!(
                                        "{} is ocean where {:?} flags none of its tiles \
                                         at or below its cap",
                                        cell(),
                                        surface.pack
                                    ));
                                }
                            }
                            (Some(PageEntry::Tile { steps, .. }), Some(_)) if steps < finest => {
                                return Err(format!(
                                    "{} names a tile {steps} levels up, finer than its cap of {finest}",
                                    cell()
                                ));
                            }
                            (Some(PageEntry::Tile { layer, steps }), Some(surface)) => {
                                let wanted = TileId {
                                    pack: surface.pack,
                                    key: self.ancestor(face, row, col, steps),
                                };
                                if steps >= self.geometry.levels
                                    || layers.holder(layer) != Some(wanted)
                                {
                                    return Err(format!(
                                        "{} names layer {layer} for {wanted:?}, which holds {:?}",
                                        cell(),
                                        layers.holder(layer)
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
