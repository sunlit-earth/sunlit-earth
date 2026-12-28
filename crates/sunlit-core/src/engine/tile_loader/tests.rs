use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use super::*;
use crate::assets::cube_layout::CubeTextures;
use crate::assets::tiles::{FIXTURE, GEOMETRY, ensure_pack, pack_path};
use crate::renderer::residency::{WantedTile, finest_level};
use crate::test_support::{ScratchDir, write_cube_fixture};

/// The tile array as the loader sees it, without a GPU: what is resident,
/// and every call it was made.
struct Stand {
    layers: TileLayers,
    uploaded: Vec<TileId>,
    evicted: Vec<TileId>,
    purges: usize,
}

impl Stand {
    fn new(capacity: u32) -> Self {
        Self {
            layers: TileLayers::new(capacity),
            uploaded: Vec::new(),
            evicted: Vec::new(),
            purges: 0,
        }
    }

    fn holds(&self, id: TileId) -> bool {
        self.layers.layer_of(id).is_some()
    }
}

impl TileTarget for Stand {
    fn layers(&self) -> Option<&TileLayers> {
        Some(&self.layers)
    }

    fn upload(&mut self, tiles: Vec<TileUpload>) -> Vec<(TileId, String)> {
        let mut failed = Vec::new();
        for tile in tiles {
            match self.layers.claim(tile.id, tile.layer) {
                Ok(_) => self.uploaded.push(tile.id),
                Err(why) => failed.push((tile.id, why)),
            }
        }
        failed
    }

    fn evict(&mut self, tiles: &[TileId]) {
        for &id in tiles {
            self.layers.release(id);
            self.evicted.push(id);
        }
    }

    fn set_cap(&mut self, _cap: CellLevels) {}

    fn purge(&mut self) {
        self.layers = TileLayers::new(self.layers.capacity());
        self.purges += 1;
    }
}

/// The fixture's January day pack, built into `dir`.
fn day_pack(dir: &ScratchDir) -> Arc<Pack> {
    write_cube_fixture(&dir.join("textures"));
    let textures = CubeTextures::resolve(&dir.join("textures"));
    let cache = dir.join("cache");
    ensure_pack(
        &cache,
        PackKind::Day(0),
        &textures,
        &FIXTURE,
        &AtomicBool::new(false),
    )
    .expect("the fixture's January pack");
    Arc::new(Pack::open(&pack_path(&cache, PackKind::Day(0))).expect("open the pack"))
}

/// Every tile the pack stores a blob for, coarse levels first.
fn stored(pack: &Pack) -> Vec<TileId> {
    pack.entries()
        .iter()
        .filter(|entry| !entry.ocean && !entry.whole_face)
        .map(|entry| TileId {
            pack: pack.kind(),
            key: entry.key,
        })
        .collect()
}

fn loader(workers: usize, pack: &Arc<Pack>) -> TileLoader {
    let mut loader = TileLoader::start(
        FIXTURE,
        &LoaderConfig {
            decode: false,
            anisotropy: 8,
            workers,
            gate: TileGate::default(),
        },
        Arc::new(|| {}),
    );
    loader.open(Arc::clone(pack));
    loader
}

fn wanted(tiles: &[TileId]) -> Wanted {
    Wanted {
        tiles: tiles
            .iter()
            .map(|&id| WantedTile {
                id,
                deficit: 1,
                margin: false,
            })
            .collect(),
        cap: CellLevels::finest(&FIXTURE),
    }
}

/// Poll `until` without sleeping on it for anything but its own answer.
fn wait_for(what: &str, mut until: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !until() {
        assert!(Instant::now() < deadline, "{what} did not happen");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn in_transit(loader: &TileLoader) -> usize {
    loader.results.as_ref().map_or(0, Receiver::len)
}

fn claimed(loader: &TileLoader) -> usize {
    loader.shared.lock().claimed.len()
}

/// One worker has filled the channel and holds the tile after them,
/// blocked on the send.
fn wait_until_blocked(loader: &TileLoader) {
    let bound = RESULTS_PER_WORKER;
    wait_for("a full channel", || {
        in_transit(loader) == bound && claimed(loader) == bound + 1
    });
}

/// One tick's drain.
fn tick(loader: &mut TileLoader, stand: &mut Stand) {
    loader.end_tick();
    loader.drain(stand);
}

fn drain_until(
    loader: &mut TileLoader,
    stand: &mut Stand,
    what: &str,
    done: impl Fn(&Stand) -> bool,
) {
    wait_for(what, || {
        tick(loader, stand);
        done(stand)
    });
}

#[test]
fn the_drains_of_one_tick_share_its_byte_budget() {
    let dir = ScratchDir::new("tile_loader_tick_budget");
    let pack = day_pack(&dir);
    let tiles = stored(&pack);
    let bytes = pack
        .read(pack.find(tiles[0].key).expect("an entry"))
        .expect("a blob")
        .len();
    assert!(tiles.len() > 6, "the fixture stores {} tiles", tiles.len());
    let mut loader = loader(1, &pack);
    loader.budget = bytes * 2 + bytes / 2;
    let mut stand = Stand::new(64);
    loader.apply(&wanted(&tiles), &mut stand);
    wait_until_blocked(&loader);

    assert!(loader.drain_within(&mut stand, Duration::from_secs(20)));
    assert_eq!(stand.uploaded.len(), 3, "the budget and one tile past it");
    assert!(
        !loader.drain(&mut stand),
        "a second drain of the tick took more"
    );
    assert_eq!(stand.uploaded.len(), 3);
    loader.end_tick();
    assert!(loader.drain_within(&mut stand, Duration::from_secs(20)));
    assert_eq!(
        stand.uploaded.len(),
        6,
        "the next tick has the whole budget"
    );
}

#[test]
fn the_drains_of_one_tick_share_its_wait() {
    let dir = ScratchDir::new("tile_loader_tick_wait");
    let pack = day_pack(&dir);
    let tiles = stored(&pack);
    let gate = TileGate::default();
    gate.shut();
    let mut loader = TileLoader::start(
        FIXTURE,
        &LoaderConfig {
            decode: false,
            anisotropy: 8,
            workers: 1,
            gate: gate.clone(),
        },
        Arc::new(|| {}),
    );
    loader.open(Arc::clone(&pack));
    let mut stand = Stand::new(64);
    loader.apply(&wanted(&tiles), &mut stand);
    wait_for("a tile claimed at the gate", || claimed(&loader) == 1);

    let wait = Duration::from_millis(300);
    let started = Instant::now();
    assert!(!loader.drain_within(&mut stand, wait));
    assert!(started.elapsed() >= wait, "the first drain did not wait");
    let again = Instant::now();
    assert!(!loader.drain_within(&mut stand, wait));
    assert!(
        again.elapsed() < wait / 2,
        "a second drain of the tick waited {:?} more",
        again.elapsed()
    );
    loader.end_tick();
    let next = Instant::now();
    assert!(!loader.drain_within(&mut stand, wait));
    assert!(next.elapsed() >= wait, "the next tick's drain did not wait");
    gate.open();
}

#[test]
fn a_worker_blocks_on_a_full_channel_and_goes_on_when_it_is_drained() {
    let dir = ScratchDir::new("tile_loader_full");
    let pack = day_pack(&dir);
    let tiles = stored(&pack);
    assert!(
        tiles.len() > 2 * RESULTS_PER_WORKER,
        "the fixture stores {} tiles",
        tiles.len()
    );
    let mut loader = loader(1, &pack);
    let mut stand = Stand::new(64);
    loader.apply(&wanted(&tiles), &mut stand);

    wait_until_blocked(&loader);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        (in_transit(&loader), claimed(&loader)),
        (RESULTS_PER_WORKER, RESULTS_PER_WORKER + 1),
        "a blocked worker claims nothing more"
    );

    drain_until(&mut loader, &mut stand, "every tile resident", |stand| {
        tiles.iter().all(|&id| stand.holds(id))
    });
    assert_eq!(stand.uploaded, tiles, "each tile once, in the order wanted");
    assert_eq!(loader.reads, tiles.len() as u64);
    assert_eq!(claimed(&loader), 0);
}

#[test]
fn a_drain_takes_what_the_workers_read_while_it_runs_and_not_only_what_was_queued() {
    let dir = ScratchDir::new("tile_loader_drain_waits");
    let pack = day_pack(&dir);
    let tiles = stored(&pack);
    assert!(tiles.len() > 2 * (RESULTS_PER_WORKER + 1));
    let mut loader = loader(1, &pack);
    let mut stand = Stand::new(64);
    loader.apply(&wanted(&tiles), &mut stand);
    wait_until_blocked(&loader);

    let started = Instant::now();
    assert!(loader.drain_within(&mut stand, Duration::from_secs(20)));
    assert_eq!(stand.uploaded, tiles, "the whole set in one drain");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the drain waited out its time with nothing left to read"
    );
    assert_eq!(claimed(&loader), 0);
}

#[test]
fn a_tile_read_after_it_left_the_set_is_dropped() {
    let dir = ScratchDir::new("tile_loader_left");
    let pack = day_pack(&dir);
    let tiles = stored(&pack);
    let (before, after) = tiles.split_at(tiles.len() / 2);
    assert!(before.len() > RESULTS_PER_WORKER && !after.is_empty());
    let mut loader = loader(1, &pack);
    let mut stand = Stand::new(64);
    loader.apply(&wanted(before), &mut stand);
    wait_until_blocked(&loader);

    loader.apply(&wanted(after), &mut stand);
    drain_until(&mut loader, &mut stand, "the new set resident", |stand| {
        after.iter().all(|&id| stand.holds(id))
    });
    assert!(
        stand.uploaded.iter().all(|id| after.contains(id)),
        "a tile the set no longer wants was uploaded: {:?}",
        stand.uploaded
    );
    assert_eq!(
        loader.reads,
        (RESULTS_PER_WORKER + 1 + after.len()) as u64,
        "the tiles in transit were read, and nothing else of the old set"
    );
}

#[test]
fn a_tile_read_before_a_purge_is_dropped_and_read_again() {
    let dir = ScratchDir::new("tile_loader_purge");
    let pack = day_pack(&dir);
    let tiles = stored(&pack);
    let mut loader = loader(1, &pack);
    let mut stand = Stand::new(64);
    loader.apply(&wanted(&tiles), &mut stand);
    wait_until_blocked(&loader);

    loader.purge(&mut stand);
    assert_eq!(stand.purges, 1);
    loader.apply(&wanted(&tiles), &mut stand);
    drain_until(&mut loader, &mut stand, "every tile resident", |stand| {
        tiles.iter().all(|&id| stand.holds(id))
    });
    let mut once = stand.uploaded.clone();
    once.sort_by_key(|id| id.key);
    once.dedup();
    assert_eq!(
        once.len(),
        stand.uploaded.len(),
        "a tile was uploaded twice"
    );
    assert_eq!(stand.uploaded.len(), tiles.len());
    assert_eq!(
        loader.reads,
        (tiles.len() + RESULTS_PER_WORKER + 1) as u64,
        "the reads in transit at the purge were made again"
    );
}

#[test]
fn a_tile_read_from_a_pack_since_opened_again_is_dropped_and_read_again() {
    let dir = ScratchDir::new("tile_loader_reopen");
    let pack = day_pack(&dir);
    let tiles = stored(&pack);
    let mut loader = loader(1, &pack);
    let mut stand = Stand::new(64);
    loader.apply(&wanted(&tiles), &mut stand);
    wait_until_blocked(&loader);

    loader.open(Arc::new(
        Pack::open(&pack_path(&dir.join("cache"), PackKind::Day(0))).expect("open again"),
    ));
    drain_until(&mut loader, &mut stand, "every tile resident", |stand| {
        tiles.iter().all(|&id| stand.holds(id))
    });
    assert_eq!(stand.uploaded.len(), tiles.len(), "each tile once");
    assert_eq!(loader.reads, (tiles.len() + RESULTS_PER_WORKER + 1) as u64);
}

#[test]
fn a_tile_that_fails_its_read_is_failed_until_its_pack_is_opened_again() {
    let dir = ScratchDir::new("tile_loader_failed");
    let pack = day_pack(&dir);
    let tiles = stored(&pack);
    let broken = tiles[0];
    let entry = pack.find(broken.key).expect("an entry").clone();
    let path = pack_path(&dir.join("cache"), PackKind::Day(0));
    let mut bytes = std::fs::read(&path).expect("read the pack");
    let at = usize::try_from(entry.offset).expect("an offset");
    bytes[at] ^= 0xFF;
    std::fs::write(&path, &bytes).expect("damage one blob");
    let pack = Arc::new(Pack::open(&path).expect("the index is intact"));

    let mut loader = loader(1, &pack);
    let mut stand = Stand::new(64);
    loader.apply(&wanted(&tiles), &mut stand);
    drain_until(&mut loader, &mut stand, "the rest resident", |stand| {
        tiles[1..].iter().all(|&id| stand.holds(id))
    });
    wait_for("the failure recorded", || {
        tick(&mut loader, &mut stand);
        loader.failed.contains(&broken)
    });
    assert!(!stand.holds(broken));
    let report = loader.report(&stand);
    assert_eq!(report.failed, [broken]);
    assert!(
        report.wanted.contains(&broken),
        "a failed tile stays in the set"
    );

    let reads = loader.reads;
    loader.apply(&wanted(&tiles), &mut stand);
    assert!(
        loader.shared.lock().jobs.is_empty(),
        "nothing is read again"
    );
    tick(&mut loader, &mut stand);
    assert_eq!(loader.reads, reads);

    loader.open(Arc::clone(&pack));
    assert!(
        loader.failed.is_empty(),
        "the pack's next opening tries it again"
    );
    loader.apply(&wanted(&tiles), &mut stand);
    wait_for("the second failure", || {
        tick(&mut loader, &mut stand);
        loader.failed.contains(&broken)
    });
    assert_eq!(loader.reads, reads + 1);
}

#[test]
fn eviction_waits_for_a_layer_to_be_needed_and_takes_the_tile_wanted_longest_ago() {
    let dir = ScratchDir::new("tile_loader_evict");
    let pack = day_pack(&dir);
    let tiles = stored(&pack);
    assert!(tiles.len() >= 7, "the fixture stores {} tiles", tiles.len());
    let (a, b) = (&tiles[..4], &tiles[4..7]);
    let mut loader = loader(1, &pack);
    let mut stand = Stand::new(4);
    let resident = |stand: &Stand, set: &[TileId]| set.iter().all(|&id| stand.holds(id));

    loader.apply(&wanted(a), &mut stand);
    drain_until(&mut loader, &mut stand, "the first four", |s| {
        resident(s, a)
    });
    loader.apply(&wanted(&a[2..]), &mut stand);
    tick(&mut loader, &mut stand);
    assert!(
        stand.evicted.is_empty(),
        "nothing is evicted while no layer is needed"
    );

    for (step, &tile) in b.iter().enumerate() {
        loader.apply(&wanted(&[tile]), &mut stand);
        drain_until(&mut loader, &mut stand, "the next tile", |s| s.holds(tile));
        assert_eq!(stand.evicted.len(), step + 1, "one layer for one tile");
    }
    assert_eq!(
        stand.evicted,
        [a[0], a[1], a[2]],
        "the two tiles wanted once go first, then the older of the two wanted twice"
    );
}

#[test]
fn a_purge_leaves_no_count_of_the_set_it_dropped() {
    let dir = ScratchDir::new("tile_loader_purge_counts");
    let pack = day_pack(&dir);
    let tiles = stored(&pack);
    let mut loader = loader(1, &pack);
    let mut stand = Stand::new(3);
    loader.apply(&wanted(&tiles[..5]), &mut stand);
    let before = loader.report(&stand);
    assert!(before.in_view > 0 && before.beyond > 0);

    loader.purge(&mut stand);

    assert_eq!(loader.missing_by_surface(&stand), (0, 0));
    let after = loader.report(&stand);
    assert_eq!((after.in_view, after.beyond), (0, 0));
    assert_eq!(after.wanted, [] as [TileId; 0]);
}

#[test]
fn a_set_larger_than_the_array_takes_its_most_wanted_tiles() {
    let dir = ScratchDir::new("tile_loader_capacity");
    let pack = day_pack(&dir);
    let tiles = stored(&pack);
    let mut loader = loader(1, &pack);
    let mut stand = Stand::new(3);
    loader.failed.insert(tiles[1]);
    let mut set = wanted(&tiles[..6]);
    set.tiles[5].margin = true;
    loader.apply(&set, &mut stand);

    let report = loader.report(&stand);
    assert_eq!(
        report.wanted,
        tiles[..4],
        "three layers, and a failed tile needs none"
    );
    assert_eq!(report.in_view, 4);
    assert_eq!(report.beyond, 2);
    drain_until(&mut loader, &mut stand, "the three resident", |stand| {
        [tiles[0], tiles[2], tiles[3]]
            .iter()
            .all(|&id| stand.holds(id))
    });
    assert_eq!(stand.layers.free(), 0);
    assert_eq!(stand.evicted, [] as [TileId; 0]);
}

#[test]
fn tiles_on_their_way_are_counted_by_the_surface_they_belong_to() {
    let dir = ScratchDir::new("tile_loader_by_surface");
    let pack = day_pack(&dir);
    let tiles = stored(&pack);
    let mut loader = loader(1, &pack);
    let mut stand = Stand::new(8);
    let night: Vec<TileId> = tiles[3..5]
        .iter()
        .map(|id| TileId {
            pack: PackKind::Night,
            key: id.key,
        })
        .collect();
    let set: Vec<TileId> = tiles[..3].iter().chain(&night).copied().collect();
    loader.apply(&wanted(&set), &mut stand);

    assert_eq!(loader.missing_by_surface(&stand), (3, 2));
    assert_eq!(loader.missing(&stand), 5);
}

/// An export waits for the tiles the set took, and not for those it left
/// for want of layers, which never land.
#[test]
fn an_outputs_missing_tiles_leave_out_those_the_set_left_for_want_of_layers() {
    let dir = ScratchDir::new("tile_loader_missing_for");
    let pack = day_pack(&dir);
    let output = Output {
        camera: CameraParams::default(),
        width: 1920,
        height: 1080,
        export: true,
    };
    let view = View {
        outputs: std::slice::from_ref(&output),
        month: 0,
        ahead: None,
        surfaces: Some(Surfaces::Day),
        texture_resolution: 8192,
        drag: None,
    };

    let mut roomy = loader(1, &pack);
    let mut stand = Stand::new(1024);
    roomy.want(&view, &mut stand);
    let wanted = roomy
        .missing_for(&output, &stand)
        .expect("a set was computed");

    let capacity = 2;
    assert!(
        wanted > capacity,
        "the premise: {wanted} tiles wanted in view"
    );
    let mut loader = loader(1, &pack);
    let mut stand = Stand::new(2);
    loader.want(&view, &mut stand);
    assert_eq!(loader.missing_for(&output, &stand), Some(capacity));
}

/// The month ahead's tiles left for want of layers are not the frame's:
/// only the month in force's count as left.
#[test]
fn the_month_aheads_tiles_left_for_want_of_layers_are_not_counted() {
    let dir = ScratchDir::new("tile_loader_ahead");
    let pack = day_pack(&dir);
    let tiles = stored(&pack);
    let mut loader = loader(1, &pack);
    let mut stand = Stand::new(2);
    loader.inputs = Some(Inputs {
        outputs: Vec::new(),
        month: 0,
        ahead: Some(1),
        surfaces: Some(Surfaces::Day),
        finest: Geometry::level_of(FIXTURE.face),
        drag: None,
    });
    let mut set = wanted(&tiles[..3]);
    set.tiles.extend(tiles[..2].iter().map(|id| WantedTile {
        id: TileId {
            pack: PackKind::Day(1),
            key: id.key,
        },
        deficit: 1,
        margin: true,
    }));
    loader.apply(&set, &mut stand);

    let report = loader.report(&stand);
    assert_eq!(report.wanted, tiles[..2]);
    assert_eq!(report.beyond, 1, "one of the month in force's, none ahead");
}

/// The month ahead's tiles change nothing drawn until their month is in
/// force, so landing them asks for no frame; the month in force's do.
#[test]
fn only_the_tiles_the_frame_draws_from_ask_for_a_frame_when_they_land() {
    let dir = ScratchDir::new("tile_loader_ahead_draws_nothing");
    let pack = day_pack(&dir);
    let tiles = stored(&pack);
    let mut loader = loader(1, &pack);
    let mut stand = Stand::new(8);
    let inputs = |month| Inputs {
        outputs: Vec::new(),
        month,
        ahead: Some(0),
        surfaces: Some(Surfaces::Day),
        finest: Geometry::level_of(FIXTURE.face),
        drag: None,
    };
    let drained = |loader: &mut TileLoader, stand: &mut Stand, ids: &[TileId]| {
        let mut asked = false;
        wait_for("the tiles to land", || {
            loader.end_tick();
            asked |= loader.drain(stand);
            ids.iter().all(|&id| stand.holds(id))
        });
        asked
    };

    loader.inputs = Some(inputs(11));
    loader.apply(&wanted(&tiles[..2]), &mut stand);
    assert!(
        !drained(&mut loader, &mut stand, &tiles[..2]),
        "the month ahead's tiles asked for a frame"
    );

    loader.inputs = Some(inputs(0));
    loader.apply(&wanted(&tiles[..4]), &mut stand);
    assert!(
        drained(&mut loader, &mut stand, &tiles[2..4]),
        "the month in force's tiles asked for no frame"
    );
}

#[test]
fn dropping_the_loader_releases_a_worker_blocked_on_a_full_channel() {
    let dir = ScratchDir::new("tile_loader_drop");
    let pack = day_pack(&dir);
    let mut loader = loader(1, &pack);
    let mut stand = Stand::new(64);
    loader.apply(&wanted(&stored(&pack)), &mut stand);
    wait_until_blocked(&loader);

    let (done, dropped) = crossbeam_channel::bounded(1);
    std::thread::spawn(move || {
        drop(loader);
        let _ = done.send(());
    });
    assert!(
        dropped.recv_timeout(Duration::from_secs(20)).is_ok(),
        "the drop did not join its worker"
    );
}

#[test]
fn the_resolution_caps_the_level_as_the_residency_rule_does() {
    for resolution in TEXTURE_RESOLUTIONS {
        assert_eq!(
            finest_allowed(&GEOMETRY, resolution),
            finest_level(resolution),
            "at {resolution}"
        );
    }
    let floor = Geometry::level_of(FIXTURE.floor);
    let face = Geometry::level_of(FIXTURE.face);
    assert_eq!(finest_allowed(&FIXTURE, 8192), face);
    assert_eq!(finest_allowed(&FIXTURE, 4096), face - 1);
    assert_eq!(finest_allowed(&FIXTURE, 2048), floor);
}

#[test]
fn a_decoding_loader_hands_back_texels() {
    let dir = ScratchDir::new("tile_loader_decode");
    let pack = day_pack(&dir);
    let tile = stored(&pack)[0];
    let entry = pack.find(tile.key).expect("an entry");
    let blob = pack.read(entry).expect("read the blob");
    let claim = Claim {
        id: tile,
        pack: Arc::clone(&pack),
        generation: 1,
        epoch: 0,
        decode: true,
    };
    assert_eq!(
        claim.read().texels,
        Ok(TileTexels::Decoded(
            decode_tile(&blob, pack.layer()).expect("decode")
        ))
    );
}

fn at(longitude: f32, latitude: f32) -> CameraParams {
    CameraParams {
        longitude,
        latitude,
        ..CameraParams::default()
    }
}

const MS: Duration = Duration::from_millis(1);

/// Observe `camera` at `now` and end the draw there.
fn draw(watch: &mut DragWatch, camera: &CameraParams, now: Duration) -> Option<Drag> {
    let drag = watch.observe(camera, glam::Vec3::Z, now);
    watch.drawn(now);
    drag
}

#[test]
fn a_camera_set_once_after_a_rest_is_not_a_drag() {
    let mut watch = DragWatch::default();
    assert_eq!(draw(&mut watch, &at(0.0, 0.0), Duration::ZERO), None);
    let rest = DRAG_PAUSE + MS;
    assert_eq!(draw(&mut watch, &at(40.0, 10.0), rest), None);
    assert_eq!(draw(&mut watch, &at(40.0, 10.0), rest + DRAG_PAUSE), None);
}

#[test]
fn moves_within_the_pause_are_a_drag_at_the_rate_of_the_last() {
    let mut watch = DragWatch::default();
    draw(&mut watch, &at(0.0, 0.0), Duration::ZERO);
    let rest = DRAG_PAUSE * 10;
    draw(&mut watch, &at(1.0, 0.0), rest);
    let drag =
        draw(&mut watch, &at(6.0, -1.0), rest + 50 * MS).expect("a second move within the pause");
    approx::assert_relative_eq!(drag.longitude_rate, 100.0, max_relative = 1e-4);
    approx::assert_relative_eq!(drag.latitude_rate, -20.0, max_relative = 1e-4);
}

#[test]
fn the_pause_runs_from_the_end_of_the_draw_that_saw_the_last_move() {
    let mut watch = DragWatch::default();
    draw(&mut watch, &at(0.0, 0.0), Duration::ZERO);
    let (rest, slow) = (DRAG_PAUSE * 10, DRAG_PAUSE * 3);
    assert_eq!(watch.observe(&at(5.0, 0.0), glam::Vec3::Z, rest), None);
    watch.drawn(rest + slow);
    let drag = watch
        .observe(&at(20.0, 0.0), glam::Vec3::Z, rest + slow)
        .expect("the move queued behind a slow draw");
    approx::assert_relative_eq!(
        drag.longitude_rate,
        15.0 / slow.as_secs_f32(),
        max_relative = 1e-4
    );
}

#[test]
fn a_drag_across_the_antimeridian_turns_the_short_way() {
    let mut watch = DragWatch::default();
    draw(&mut watch, &at(178.0, 0.0), Duration::ZERO);
    let drag = draw(&mut watch, &at(-178.0, 0.0), 40 * MS).expect("a move within the pause");
    approx::assert_relative_eq!(drag.longitude_rate, 100.0, max_relative = 1e-4);
}

#[test]
fn moves_at_one_instant_are_measured_together_at_the_next() {
    let mut watch = DragWatch::default();
    draw(&mut watch, &at(0.0, 0.0), Duration::ZERO);
    assert_eq!(draw(&mut watch, &at(2.0, 0.0), Duration::ZERO), None);
    let drag = draw(&mut watch, &at(5.0, 0.0), 50 * MS).expect("a move within the pause");
    approx::assert_relative_eq!(drag.longitude_rate, 100.0, max_relative = 1e-4);
}

/// In the Sun-fixed mode the watch sees the camera as the settings hold
/// it: a later time of day is a move east at 15 degrees an hour, in the
/// sign and the unit the read-ahead adds to a longitude, and across
/// midnight it turns the short way.
#[test]
fn a_later_time_of_day_is_a_drag_to_the_east() {
    let held = |solar_time: f32| {
        crate::params::SceneParams {
            sun_fixed: true,
            solar_time,
            ..crate::params::SceneParams::default()
        }
        .held_camera()
    };
    let mut watch = DragWatch::default();
    draw(&mut watch, &held(11.0), Duration::ZERO);
    draw(&mut watch, &held(11.5), DRAG_PAUSE * 10);
    let drag = draw(&mut watch, &held(12.0), DRAG_PAUSE * 10 + 50 * MS)
        .expect("a second move within the pause");
    approx::assert_relative_eq!(drag.longitude_rate, 7.5 / 0.05, max_relative = 1e-4);

    let mut watch = DragWatch::default();
    draw(&mut watch, &held(23.9), Duration::ZERO);
    let drag = draw(&mut watch, &held(0.1), 40 * MS).expect("a move within the pause");
    approx::assert_relative_eq!(drag.longitude_rate, 3.0 / 0.04, max_relative = 1e-3);
}

/// The Sun moving with the camera still is motion at no rate: the
/// coarse set is wanted, and nothing is read ahead.
#[test]
fn the_sun_moving_is_motion_with_the_camera_still() {
    let mut watch = DragWatch::default();
    let camera = at(10.0, 0.0);
    let sun = |degrees: f32| {
        let radians = degrees.to_radians();
        glam::Vec3::new(radians.sin(), 0.0, radians.cos())
    };
    assert_eq!(watch.observe(&camera, sun(0.0), Duration::ZERO), None);
    watch.drawn(Duration::ZERO);
    let drag = watch.observe(&camera, sun(1.0), 33 * MS);
    watch.drawn(40 * MS);
    let drag = drag.expect("the Sun moved within the pause");
    assert_eq!((drag.longitude_rate, drag.latitude_rate), (0.0, 0.0));
    assert!(watch.observe(&camera, sun(2.0), 66 * MS).is_some());
    watch.drawn(70 * MS);
    assert!(
        watch.settle(&camera, 70 * MS + DRAG_PAUSE),
        "it settles once the Sun stops"
    );
}

/// A run that pauses hands the watch from the camera it resolved and the
/// Sun, moving at every draw, to the held camera half the globe away, and
/// that is no move; the next move is measured from the held camera.
#[test]
fn a_change_of_what_is_watched_is_not_a_move() {
    let mut watch = DragWatch::default();
    watch.watch(Watched::Run);
    let sun = |degrees: f32| {
        let radians = degrees.to_radians();
        glam::Vec3::new(radians.sin(), 0.0, radians.cos())
    };
    assert_eq!(
        watch.observe(&at(80.0, 0.0), sun(0.0), Duration::ZERO),
        None
    );
    watch.drawn(Duration::ZERO);
    let running = watch
        .observe(&at(80.0, 0.0), sun(1.0), 33 * MS)
        .expect("the Sun moved within the pause");
    watch.drawn(33 * MS);

    watch.watch(Watched::Held);
    assert_eq!(
        watch.observe(&at(-60.0, 0.0), glam::Vec3::ZERO, 66 * MS),
        Some(running),
        "the hand-over was taken for a move"
    );
    let drag = watch
        .observe(&at(-59.0, 0.0), glam::Vec3::ZERO, 106 * MS)
        .expect("a move within the pause");
    approx::assert_relative_eq!(drag.longitude_rate, 25.0, max_relative = 1e-3);
}

#[test]
fn a_drag_ends_when_the_camera_has_rested_the_pause() {
    let mut watch = DragWatch::default();
    let camera = at(5.0, 0.0);
    draw(&mut watch, &at(0.0, 0.0), Duration::ZERO);
    assert!(draw(&mut watch, &camera, 50 * MS).is_some());
    let last = 50 * MS;
    let almost = (last + DRAG_PAUSE).saturating_sub(MS);
    assert!(!watch.settle(&camera, almost), "rested less than the pause");
    assert!(
        !watch.settle(&at(9.0, 0.0), last + DRAG_PAUSE),
        "a move is waiting to be drawn"
    );
    assert!(draw(&mut watch, &camera, almost).is_some());
    assert!(watch.settle(&camera, last + DRAG_PAUSE));
    assert!(!watch.settle(&camera, last + DRAG_PAUSE * 2), "ended once");
    assert_eq!(draw(&mut watch, &camera, last + DRAG_PAUSE * 2), None);
}
