use super::*;
use crate::assets::tiles::FIXTURE;

const DAY: PackKind = PackKind::Day(3);

fn uncapped() -> CellLevels {
    CellLevels::finest(&FIXTURE)
}

fn id(level: u8, face: u8, row: u16, col: u16) -> TileId {
    TileId {
        pack: DAY,
        key: TileKey {
            level,
            face,
            row,
            col,
        },
    }
}

/// The fixture geometry's two tiled levels: 16 px faces, 2 x 2 cells.
const FINE: u8 = 4;
const COARSE: u8 = 3;

#[test]
fn every_entry_survives_its_encoding() {
    for entry in [
        PageEntry::Floor,
        PageEntry::Ocean,
        PageEntry::Tile { layer: 0, steps: 0 },
        PageEntry::Tile {
            layer: MAX_TILE_LAYERS - 1,
            steps: 1,
        },
        PageEntry::Tile {
            layer: 899,
            steps: 3,
        },
    ] {
        assert_eq!(PageEntry::decode(entry.encode()), Some(entry));
    }
    assert_eq!(PageEntry::Floor.encode(), 0, "a zeroed table is all floor");
    assert_eq!(PageEntry::decode(3 << KIND_SHIFT), None);
    assert_eq!(PageEntry::decode(1), None, "a floor with a layer");
}

/// The deepest geometry the check lets through names its coarsest tiles in
/// an entry, and one more level is refused by the check rather than left
/// to panic in the encoding on the engine thread.
#[test]
fn the_deepest_geometry_the_check_allows_fits_an_entry() {
    let deepest = Geometry {
        face: 4096,
        levels: MAX_TILED_LEVELS,
        tile: 128,
        gutter: 8,
        floor: 64,
        mask: 1024,
    };
    deepest.check().expect("as many levels as an entry names");
    let coarsest = PageEntry::Tile {
        layer: MAX_TILE_LAYERS - 1,
        steps: deepest.levels - 1,
    };
    assert_eq!(PageEntry::decode(coarsest.encode()), Some(coarsest));
    let deeper = Geometry {
        levels: deepest.levels + 1,
        ..deepest
    };
    assert!(
        deeper.check().is_err(),
        "{deeper:?} has tiles an entry cannot name"
    );
}

#[test]
fn a_tile_takes_the_lowest_free_layer_and_keeps_it() {
    let mut layers = TileLayers::new(3);
    assert_eq!(layers.claim(id(FINE, 0, 0, 0), None), Ok((0, None)));
    assert_eq!(layers.claim(id(FINE, 0, 0, 1), None), Ok((1, None)));
    assert_eq!(layers.claim(id(FINE, 0, 0, 0), None), Ok((0, None)));
    assert_eq!(layers.release(id(FINE, 0, 0, 0)), Some(0));
    assert_eq!(layers.claim(id(FINE, 1, 0, 0), None), Ok((0, None)));
    assert_eq!(layers.free(), 1);
    assert_eq!(layers.claim(id(FINE, 2, 0, 0), None), Ok((2, None)));
    assert!(layers.claim(id(FINE, 3, 0, 0), None).is_err(), "full");
}

#[test]
fn a_named_layer_is_taken_from_its_tile() {
    let mut layers = TileLayers::new(2);
    layers.claim(id(FINE, 0, 0, 0), None).unwrap();
    layers.claim(id(FINE, 0, 0, 1), None).unwrap();
    assert_eq!(
        layers.claim(id(FINE, 0, 1, 0), Some(1)),
        Ok((1, Some(id(FINE, 0, 0, 1))))
    );
    assert_eq!(layers.layer_of(id(FINE, 0, 0, 1)), None);
    assert_eq!(layers.holder(1), Some(id(FINE, 0, 1, 0)));

    assert_eq!(
        layers.claim(id(FINE, 0, 1, 0), Some(0)),
        Ok((0, Some(id(FINE, 0, 0, 0))))
    );
    assert_eq!(layers.holder(1), None, "a tile moved leaves its layer free");
    assert_eq!(layers.free(), 1);
    assert!(layers.claim(id(FINE, 0, 1, 1), Some(2)).is_err());
}

fn resolved(table: &PageTable, face: u8, row: u32, col: u32) -> PageEntry {
    table.at(face, row, col)[0].expect("an entry")
}

/// A cell without its own tile draws from the resident parent that covers
/// it, else from the floor; a cell with its own tile draws that.
#[test]
fn a_cell_draws_its_own_tile_else_its_parent_else_the_floor() {
    let ocean = HashSet::new();
    let day = PageSurface {
        pack: DAY,
        ocean: &ocean,
    };
    let mut layers = TileLayers::new(8);
    let mut table = PageTable::new(FIXTURE);
    assert_eq!(table.cells(), 2);

    layers.claim(id(FINE, 4, 1, 0), None).unwrap();
    layers.claim(id(COARSE, 4, 0, 0), None).unwrap();
    layers.claim(id(FINE, 2, 0, 1), None).unwrap();
    // Another month's tile and the night's are nothing to the day half.
    layers
        .claim(
            TileId {
                pack: PackKind::Day(4),
                key: id(FINE, 0, 0, 0).key,
            },
            None,
        )
        .unwrap();
    table.rewrite([Some(day), None], &layers, &uncapped());

    assert_eq!(
        resolved(&table, 4, 1, 0),
        PageEntry::Tile { layer: 0, steps: 0 }
    );
    for (row, col) in [(0, 0), (0, 1), (1, 1)] {
        assert_eq!(
            resolved(&table, 4, row, col),
            PageEntry::Tile { layer: 1, steps: 1 },
            "({row}, {col}) of +Z falls back on the parent"
        );
    }
    assert_eq!(
        resolved(&table, 2, 0, 1),
        PageEntry::Tile { layer: 2, steps: 0 }
    );
    assert_eq!(
        resolved(&table, 2, 0, 0),
        PageEntry::Floor,
        "no parent is resident"
    );
    assert_eq!(
        resolved(&table, 0, 0, 0),
        PageEntry::Floor,
        "another month's tile"
    );
    assert!(
        table.entries().iter().all(|&bits| bits >> 16 == 0),
        "a half with no surface is all floor"
    );
}

/// Constant ocean is resident without a layer, at whichever level the pack
/// flags it, and a resident tile of a finer level wins over it.
#[test]
fn a_flagged_tile_is_drawn_as_ocean_where_nothing_finer_is_resident() {
    let ocean: HashSet<TileKey> = [id(COARSE, 5, 0, 0).key, id(FINE, 1, 1, 1).key].into();
    let night = PageSurface {
        pack: PackKind::Night,
        ocean: &ocean,
    };
    let mut layers = TileLayers::new(4);
    let fine = TileId {
        pack: PackKind::Night,
        key: id(FINE, 5, 1, 1).key,
    };
    layers.claim(fine, None).unwrap();
    let mut table = PageTable::new(FIXTURE);
    table.rewrite([None, Some(night)], &layers, &uncapped());

    let night_at = |face, row, col| table.at(face, row, col)[1].expect("an entry");
    assert_eq!(night_at(5, 0, 0), PageEntry::Ocean);
    assert_eq!(night_at(5, 1, 1), PageEntry::Tile { layer: 0, steps: 0 });
    assert_eq!(night_at(1, 1, 1), PageEntry::Ocean);
    assert_eq!(night_at(1, 0, 0), PageEntry::Floor);
    assert_eq!(table.at(5, 0, 0)[0], Some(PageEntry::Floor));
}

/// The check reads which tile a layer holds, so a layer freed or handed on
/// without a rewrite shows up as a cell naming something that is not there.
#[test]
fn the_check_catches_a_table_left_behind_by_its_layers() {
    let ocean = HashSet::new();
    let day = PageSurface {
        pack: DAY,
        ocean: &ocean,
    };
    let mut layers = TileLayers::new(2);
    layers.claim(id(COARSE, 3, 0, 0), None).unwrap();
    let mut table = PageTable::new(FIXTURE);
    table.rewrite([Some(day), None], &layers, &uncapped());
    assert_eq!(table.check([Some(day), None], &layers, &uncapped()), Ok(()));

    layers.claim(id(FINE, 0, 0, 0), Some(0)).unwrap();
    let why = table
        .check([Some(day), None], &layers, &uncapped())
        .expect_err("layer 0 now holds another tile");
    assert!(why.contains("layer 0"), "{why}");

    layers.release(id(FINE, 0, 0, 0));
    assert!(
        table
            .check([Some(day), None], &layers, &uncapped())
            .is_err(),
        "a freed layer"
    );
    assert!(
        table.check([None, None], &layers, &uncapped()).is_err(),
        "a tile of no surface"
    );
    table.rewrite([Some(day), None], &layers, &uncapped());
    assert_eq!(table.check([Some(day), None], &layers, &uncapped()), Ok(()));
}

/// The rewrite asserts its own result in a debug build, so a table whose
/// layers disagree with it cannot be published from one.
#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "holds")]
fn a_debug_build_refuses_to_publish_a_table_that_names_a_missing_tile() {
    let ocean = HashSet::new();
    let day = PageSurface {
        pack: DAY,
        ocean: &ocean,
    };
    let mut layers = TileLayers::new(2);
    layers.claim(id(FINE, 0, 0, 0), None).unwrap();
    // A layer map whose two sides disagree, which no claim or release
    // leaves behind: the tile says layer 1, layer 1 says nothing.
    layers.resident.insert(id(FINE, 0, 0, 0), 1);
    let mut table = PageTable::new(FIXTURE);
    table.rewrite([Some(day), None], &layers, &uncapped());
}

#[test]
fn an_ocean_entry_with_no_flag_behind_it_is_caught() {
    let flagged: HashSet<TileKey> = [id(FINE, 0, 0, 0).key].into();
    let none = HashSet::new();
    let mut table = PageTable::new(FIXTURE);
    let layers = TileLayers::new(1);
    table.rewrite(
        [
            Some(PageSurface {
                pack: DAY,
                ocean: &flagged,
            }),
            None,
        ],
        &layers,
        &uncapped(),
    );
    let why = table
        .check(
            [
                Some(PageSurface {
                    pack: DAY,
                    ocean: &none,
                }),
                None,
            ],
            &layers,
            &uncapped(),
        )
        .expect_err("the flag is gone");
    assert!(why.contains("ocean"), "{why}");
}

/// A cell draws nothing finer than its cap: a resident tile past it gives
/// way to its resident parent, and a cap at the floor draws the floor even
/// over a tile the pack flags constant ocean.
#[test]
fn a_cell_draws_nothing_finer_than_its_cap() {
    let ocean: HashSet<TileKey> = [id(FINE, 1, 0, 0).key].into();
    let day = PageSurface {
        pack: DAY,
        ocean: &ocean,
    };
    let mut layers = TileLayers::new(4);
    layers.claim(id(FINE, 4, 1, 1), None).unwrap();
    layers.claim(id(COARSE, 4, 0, 0), None).unwrap();
    let floor = Geometry::level_of(FIXTURE.floor);
    let mut cap = CellLevels::uniform(&FIXTURE, floor);
    cap.raise(id(COARSE, 4, 0, 0).key);
    cap.raise(id(FINE, 4, 0, 0).key);
    let mut table = PageTable::new(FIXTURE);
    table.rewrite([Some(day), None], &layers, &cap);

    assert_eq!(
        resolved(&table, 4, 1, 1),
        PageEntry::Tile { layer: 1, steps: 1 },
        "the fine tile is past the cap, its parent is not"
    );
    assert_eq!(
        resolved(&table, 4, 0, 0),
        PageEntry::Tile { layer: 1, steps: 1 },
        "a cell capped at the finest level without its tile"
    );
    assert_eq!(
        resolved(&table, 1, 0, 0),
        PageEntry::Floor,
        "ocean at a level the cap does not reach"
    );
    assert_eq!(table.check([Some(day), None], &layers, &cap), Ok(()));

    cap.raise(id(FINE, 4, 1, 1).key);
    cap.raise(id(FINE, 1, 0, 0).key);
    table.rewrite([Some(day), None], &layers, &cap);
    assert_eq!(
        resolved(&table, 4, 1, 1),
        PageEntry::Tile { layer: 0, steps: 0 }
    );
    assert_eq!(resolved(&table, 1, 0, 0), PageEntry::Ocean);
}

#[test]
fn the_check_catches_a_tile_finer_than_its_cap() {
    let ocean = HashSet::new();
    let day = PageSurface {
        pack: DAY,
        ocean: &ocean,
    };
    let mut layers = TileLayers::new(1);
    layers.claim(id(FINE, 2, 1, 0), None).unwrap();
    let mut table = PageTable::new(FIXTURE);
    table.rewrite([Some(day), None], &layers, &uncapped());

    let coarse = CellLevels::uniform(&FIXTURE, COARSE);
    let why = table
        .check([Some(day), None], &layers, &coarse)
        .expect_err("the fine tile is past the cap");
    assert!(why.contains("finer than its cap"), "{why}");
    table.rewrite([Some(day), None], &layers, &coarse);
    assert_eq!(resolved(&table, 2, 1, 0), PageEntry::Floor);
}

/// A key raises the cells it covers at the finest level, and only raises.
#[test]
fn a_key_raises_the_cells_it_covers() {
    let floor = Geometry::level_of(FIXTURE.floor);
    let mut cap = CellLevels::uniform(&FIXTURE, floor);
    cap.raise(id(FINE, 3, 1, 0).key);
    cap.raise(id(COARSE, 3, 0, 0).key);
    cap.raise(id(COARSE, 5, 0, 0).key);
    for (row, col) in [(0, 0), (0, 1), (1, 1)] {
        assert_eq!(cap.at(3, row, col), COARSE);
    }
    assert_eq!(cap.at(3, 1, 0), FINE, "a coarser key lowers nothing");
    assert_eq!(cap.at(5, 1, 1), COARSE);
    assert_eq!(cap.at(0, 0, 0), floor);
    assert_eq!(CellLevels::finest(&FIXTURE).at(0, 1, 1), FINE);
}
