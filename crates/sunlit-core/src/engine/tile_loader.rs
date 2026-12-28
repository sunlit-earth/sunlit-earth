//! The tile loader: the tiles the frame wants, read from their packs on a few
//! worker threads and made resident in the tile array on the engine thread.
//!
//! The engine computes the wanted set with `renderer::residency` on every draw
//! where something it depends on changed, holds the page table to the set's
//! cap, and publishes the tiles that are neither resident, failed nor already
//! on their way into a latest-value slot. The workers claim from the slot in
//! order under its mutex and park on its condition variable when nothing is
//! left; a claim is one positional read of the tile's blob from its open pack,
//! decoded to RGBA8 on the worker where the tile array is RGBA8, and the result
//! goes back through a bounded channel. The engine drains the channel on every
//! tick under a byte budget, waiting briefly for the workers while they still
//! read, evicts what it must and uploads the rest before the tick's render, so
//! the tiles and the page table that names them reach the GPU in one submit.
//!
//! Cancellation is implicit: a tile that leaves the set is never claimed, and
//! one claimed before it left is dropped when its result arrives. So is a
//! result read before the tile array was last purged, which is what the epoch
//! counts, and one read from a pack that has since been opened again. A tile
//! whose read fails is recorded as failed for its pack, is drawn from its
//! ancestor or the floor, and is not read again until the pack is.
//!
//! The array holds as many tiles as it has layers. The set is taken in its
//! order until they are spoken for, and the rest is drawn from what is
//! resident above it, or the floor; eviction takes only tiles outside what was
//! taken, the one wanted longest ago first, and only when a layer is needed.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, bounded};
use tracing::{debug, error, info, warn};

use crate::assets::tiles::{Geometry, Pack, PackKind};
use crate::config::TEXTURE_RESOLUTIONS;
use crate::renderer::Renderer;
use crate::renderer::residency::{Drag, Output, Request, Residency, Surfaces, Wanted};
use crate::renderer::tiles::{CellLevels, TileId, TileLayers, TileUpload};
use sunlit_platform::notify::NotifyFn;

mod worker;

pub(super) use worker::LoaderConfig;
pub use worker::TileGate;
use worker::{Loaded, Shared, Slot, work};

/// Bytes of tiles the engine hands the queue per tick, and at least one tile:
/// about 160 BC7 tiles, 1.7 ms through this machine's GPU, or 40 RGBA8 ones,
/// about 96 ms through WARP (research section 24). Every drain of a tick
/// shares it: the tick's own, and those of the exports and the publishes
/// made in it.
const UPLOAD_BUDGET: usize = 4 << 20;

/// How long the drains of a tick may wait for the workers, between them, to
/// hand back more while the budget is not spent and a tile is still being
/// read. The channel holds a few tiles, so a drain that took only what was
/// queued would stop far short of the budget; the workers refill it within
/// microseconds a tile.
const DRAIN_WAIT: Duration = Duration::from_millis(4);

/// Results in flight per worker: one being handed over while the next is read.
const RESULTS_PER_WORKER: usize = 2;

/// Where the engine draws the tiles: the renderer in the app, a stand-in in
/// the tests of this module.
pub(super) trait TileTarget {
    /// The array's layers and the tile each holds.
    fn layers(&self) -> Option<&TileLayers>;
    fn upload(&mut self, tiles: Vec<TileUpload>) -> Vec<(TileId, String)>;
    fn evict(&mut self, tiles: &[TileId]);
    fn set_cap(&mut self, cap: CellLevels);
    fn purge(&mut self);
    /// The tiles the page table names.
    fn named(&self) -> Vec<TileId> {
        Vec::new()
    }
    /// How many day floors were made resident.
    fn floors_installed(&self) -> u64 {
        0
    }
}

impl TileTarget for Renderer {
    fn layers(&self) -> Option<&TileLayers> {
        self.tile_layers()
    }

    fn named(&self) -> Vec<TileId> {
        self.named_tiles()
    }

    fn floors_installed(&self) -> u64 {
        Renderer::floors_installed(self)
    }

    fn upload(&mut self, tiles: Vec<TileUpload>) -> Vec<(TileId, String)> {
        self.upload_tiles(tiles)
    }

    fn evict(&mut self, tiles: &[TileId]) {
        self.evict_tiles(tiles);
    }

    fn set_cap(&mut self, cap: CellLevels) {
        self.set_tile_cap(cap);
    }

    fn purge(&mut self) {
        self.purge_tiles();
    }
}

/// What a frame is drawn as, for the wanted set.
pub(super) struct View<'a> {
    /// Each output with its framing applied, as the render takes it: the
    /// preview first, whose cap the page table is held to between exports,
    /// then every export that waits for its tiles.
    pub outputs: &'a [Output],
    /// The month in force, January 0.
    pub month: usize,
    /// The month across a hand-over that is near, whose day tiles in view
    /// are read after everything else (`scene::month::month_ahead`).
    pub ahead: Option<usize>,
    /// `None` for the grid, which draws no tile.
    pub surfaces: Option<Surfaces>,
    /// The resolution setting, which caps the finest level.
    pub texture_resolution: u32,
    pub drag: Option<Drag>,
}

/// What the tile loader holds, for a client that asks.
#[derive(Debug, Clone, PartialEq)]
pub struct TileReport {
    /// Layers the tile array has.
    pub capacity: u32,
    /// The tiles taken from the wanted set, most wanted first: every tile of
    /// the set until the layers are spoken for, a failed one taking none.
    pub wanted: Vec<TileId>,
    /// How many of `wanted`, from its start, are in view rather than margin.
    pub in_view: usize,
    /// Tiles of the wanted set left for want of layers, drawn from what is
    /// resident above them or the floor.
    pub beyond: usize,
    pub resident: Vec<TileId>,
    pub failed: Vec<TileId>,
    /// The tiles the page table names, in either half, which are what the
    /// preview is drawn from.
    pub named: Vec<TileId>,
    /// Results the engine has taken from the workers.
    pub reads: u64,
    /// How many times the tile array was purged.
    pub epoch: u64,
    /// The drag in progress the set was computed for, at the drag's
    /// threshold rather than 1 px.
    pub drag: Option<Drag>,
    /// How many day floors were made resident, one let go of and made
    /// resident again counting twice.
    pub floors_installed: u64,
}

/// A pack tiles are read from, and when it was opened.
struct OpenPack {
    pack: Arc<Pack>,
    /// Counted across every pack, so a result names the opening it was read
    /// from.
    generation: u64,
}

impl OpenPack {
    fn stores(&self, id: TileId) -> bool {
        self.pack
            .find(id.key)
            .is_some_and(|entry| !entry.ocean && !entry.whole_face)
    }
}

/// What the engine does with a result.
#[derive(Debug, PartialEq, Eq)]
enum Admit {
    Upload,
    Fail(String),
    Drop(&'static str),
}

/// The engine's side of the loader, and the handle to its workers. Dropping it
/// stops and joins them.
pub(super) struct TileLoader {
    shared: Arc<Shared>,
    /// Bounded at `RESULTS_PER_WORKER` a worker, so a worker blocks when the
    /// engine falls behind rather than reading ahead of it. The engine thread
    /// is its consumer and drains it on every tick, which the loop runs at
    /// least every 50 ms whatever else happens; it holds at most a few tiles,
    /// 104 KB each decoded to RGBA8, in transit. `None` only while dropping.
    results: Option<Receiver<Loaded>>,
    workers: Vec<JoinHandle<()>>,
    /// Wakes the engine, at most once until the engine next drains.
    wake: NotifyFn,
    poked: Arc<AtomicBool>,
    residency: Residency,
    anisotropy: u16,
    packs: HashMap<PackKind, OpenPack>,
    generations: u64,
    epoch: u64,
    /// What the wanted set in force was computed from.
    inputs: Option<Inputs>,
    /// The tiles taken from the wanted set, as `TileReport::wanted`.
    taken: Vec<TileId>,
    taken_set: HashSet<TileId>,
    in_view: usize,
    beyond: usize,
    /// How many wanted sets have been computed, and the last of them that
    /// took each resident tile, which is what eviction orders by.
    computations: u64,
    last_wanted: HashMap<TileId, u64>,
    failed: HashSet<TileId>,
    /// A result was dropped whose tile is still wanted, so it has to be
    /// published again.
    republish: bool,
    reads: u64,
    /// [`UPLOAD_BUDGET`], which the tests of this module lower.
    budget: usize,
    /// What the drains of the tick in progress have spent between them.
    tick: TickSpend,
}

/// What the drains of one tick have spent of its budget and its wait.
#[derive(Debug, Default)]
struct TickSpend {
    /// Bytes handed to the queue.
    bytes: usize,
    /// Until when a drain may wait for the workers, set by the tick's first.
    deadline: Option<Instant>,
}

/// The inputs of one computation, compared whole to decide whether the next
/// draw needs another.
#[derive(Debug, Clone, PartialEq)]
struct Inputs {
    outputs: Vec<Output>,
    month: usize,
    ahead: Option<usize>,
    surfaces: Option<Surfaces>,
    finest: u8,
    drag: Option<Drag>,
}

impl TileLoader {
    /// Start the workers over `geometry`'s tiles, with no pack open yet.
    ///
    /// `wake` is called on a worker thread when a result is waiting, at most
    /// once until the engine next drains, and by a drain that leaves results
    /// behind, so it must return at once; the engine's sends on its own
    /// unbounded command channel.
    ///
    /// # Panics
    ///
    /// When a worker thread cannot be spawned.
    pub(super) fn start(geometry: Geometry, config: &LoaderConfig, wake: NotifyFn) -> Self {
        let workers = config.workers.max(1);
        let shared = Arc::new(Shared {
            slot: Mutex::new(Slot {
                jobs: Vec::new(),
                next: 0,
                claimed: HashSet::new(),
                packs: HashMap::new(),
                epoch: 0,
                decode: config.decode,
                stopping: false,
            }),
            published: Condvar::new(),
        });
        let (tx, results) = bounded(RESULTS_PER_WORKER * workers);
        let poked = Arc::new(AtomicBool::new(false));
        let threads = (0..workers)
            .map(|index| {
                let (shared, tx, wake, poked, gate) = (
                    Arc::clone(&shared),
                    tx.clone(),
                    Arc::clone(&wake),
                    Arc::clone(&poked),
                    config.gate.clone(),
                );
                std::thread::Builder::new()
                    .name(format!("sunlit-tiles-{index}"))
                    .spawn(move || work(&shared, &tx, &wake, &poked, &gate))
                    .expect("failed to spawn a tile loader thread")
            })
            .collect();
        Self {
            shared,
            results: Some(results),
            workers: threads,
            wake,
            poked,
            residency: Residency::new(geometry),
            anisotropy: config.anisotropy,
            packs: HashMap::new(),
            generations: 0,
            epoch: 0,
            inputs: None,
            taken: Vec::new(),
            taken_set: HashSet::new(),
            in_view: 0,
            beyond: 0,
            computations: 0,
            last_wanted: HashMap::new(),
            failed: HashSet::new(),
            republish: false,
            reads: 0,
            budget: UPLOAD_BUDGET,
            tick: TickSpend::default(),
        }
    }

    /// Read `kind`'s tiles from `pack` from now on: a pack that landed. Every
    /// pack stays open, so the month ahead's tiles can be read before its
    /// hand-over and any month's the moment the date names it. Tiles that
    /// failed in the pack's previous opening are tried again.
    pub(super) fn open(&mut self, pack: Arc<Pack>) {
        let kind = pack.kind();
        self.generations += 1;
        let generation = self.generations;
        self.failed.retain(|id| id.pack != kind);
        self.packs.insert(kind, OpenPack { pack, generation });
        self.shared.lock().packs = self
            .packs
            .iter()
            .map(|(&kind, open)| (kind, (Arc::clone(&open.pack), open.generation)))
            .collect();
        self.inputs = None;
        debug!(?kind, generation, "the tile loader opened a pack");
    }

    /// How many times a pack has been opened for its tiles.
    pub(super) fn packs_opened(&self) -> u64 {
        self.generations
    }

    /// Compute the wanted set for `view` if anything it depends on changed
    /// since the last one, hold the page table to its cap, and publish what is
    /// missing.
    pub(super) fn want(&mut self, view: &View<'_>, target: &mut impl TileTarget) {
        let geometry = self.residency.geometry();
        let inputs = Inputs {
            outputs: view.outputs.to_vec(),
            month: view.month,
            ahead: view.ahead,
            surfaces: view.surfaces,
            finest: finest_allowed(&geometry, view.texture_resolution),
            drag: view.drag,
        };
        if self.inputs.as_ref() == Some(&inputs) {
            return;
        }
        let wanted = match inputs.surfaces {
            None => Wanted {
                tiles: Vec::new(),
                cap: CellLevels::uniform(&geometry, Geometry::level_of(geometry.floor)),
            },
            Some(surfaces) => {
                let stored =
                    |id: TileId| self.packs.get(&id.pack).is_some_and(|open| open.stores(id));
                self.residency.wanted(&Request {
                    outputs: &inputs.outputs,
                    month: inputs.month,
                    ahead: inputs.ahead,
                    surfaces,
                    finest: inputs.finest,
                    drag: inputs.drag,
                    anisotropy: self.anisotropy,
                    stored: &stored,
                })
            }
        };
        let drawn = inputs
            .outputs
            .first()
            .map(|output| self.cap_of(&inputs, output));
        self.inputs = Some(inputs);
        self.apply(&wanted, target);
        if let Some(cap) = drawn {
            target.set_cap(cap);
        }
    }

    /// The cap the page table takes to draw `output` under the set in force:
    /// its own, and every cell at the floor for the grid, or before a set was
    /// computed.
    pub(super) fn cap_for(&self, output: &Output) -> CellLevels {
        if let Some(inputs) = &self.inputs {
            self.cap_of(inputs, output)
        } else {
            let geometry = self.residency.geometry();
            CellLevels::uniform(&geometry, Geometry::level_of(geometry.floor))
        }
    }

    fn cap_of(&self, inputs: &Inputs, output: &Output) -> CellLevels {
        let geometry = self.residency.geometry();
        let finest = match inputs.surfaces {
            Some(_) => inputs.finest,
            None => Geometry::level_of(geometry.floor),
        };
        self.residency.cap(output, finest, self.anisotropy)
    }

    /// How many tiles of the set in force the frame needs in view that are
    /// neither resident nor failed: tiles on their way, or about to be.
    fn missing(&self, target: &impl TileTarget) -> usize {
        let (day, night) = self.missing_by_surface(target);
        day + night
    }

    /// The tiles the set in force took in view that are neither resident nor
    /// failed, the day surface's and the night's.
    pub(super) fn missing_by_surface(&self, target: &impl TileTarget) -> (usize, usize) {
        let layers = target.layers();
        self.taken[..self.in_view]
            .iter()
            .filter(|id| {
                !self.failed.contains(id)
                    && layers.is_none_or(|layers| layers.layer_of(**id).is_none())
            })
            .fold((0, 0), |(day, night), id| match id.pack {
                PackKind::Night => (day, night + 1),
                _ => (day + 1, night),
            })
    }

    /// How many tiles `output` alone needs in view that the set in force took
    /// and that are neither resident nor failed: those an export of it waits
    /// for. A tile the set left for want of layers never lands and does not
    /// count (plan departure 22). `None` when the set in force was not
    /// computed for `output`, which only a draw can answer.
    pub(super) fn missing_for(&self, output: &Output, target: &impl TileTarget) -> Option<usize> {
        let inputs = self
            .inputs
            .as_ref()
            .filter(|inputs| inputs.outputs.contains(output))?;
        let Some(surfaces) = inputs.surfaces else {
            return Some(0);
        };
        let stored = |id: TileId| self.packs.get(&id.pack).is_some_and(|open| open.stores(id));
        let own = self.residency.wanted(&Request {
            outputs: std::slice::from_ref(output),
            month: inputs.month,
            ahead: None,
            surfaces,
            finest: inputs.finest,
            drag: None,
            anisotropy: self.anisotropy,
            stored: &stored,
        });
        let layers = target.layers();
        let missing = own
            .in_view()
            .filter(|id| {
                self.taken_set.contains(id)
                    && !self.failed.contains(id)
                    && layers.is_none_or(|layers| layers.layer_of(*id).is_none())
            })
            .count();
        Some(missing)
    }

    /// Whether the set in force is the one at the 1 px threshold and every
    /// tile it needs in view is resident or failed. Tiles left for want of
    /// layers do not count (plan departure 22).
    pub(super) fn complete(&self, target: &impl TileTarget) -> bool {
        self.inputs
            .as_ref()
            .is_some_and(|inputs| inputs.drag.is_none())
            && self.missing(target) == 0
    }

    /// Make `wanted` the set in force: take it in order until the layers are
    /// spoken for, hold the page table to its cap, and publish what is
    /// missing.
    fn apply(&mut self, wanted: &Wanted, target: &mut impl TileTarget) {
        self.computations += 1;
        let capacity = target.layers().map_or(0, TileLayers::capacity) as usize;
        let month = self.inputs.as_ref().map(|inputs| inputs.month);
        let (mut taken, mut layers, mut in_view, mut beyond) = (Vec::new(), 0, 0, 0);
        for tile in &wanted.tiles {
            let failed = self.failed.contains(&tile.id);
            if !failed && layers == capacity {
                // The month ahead's tiles come last, and nothing is drawn from
                // them before their month comes into force.
                let ahead = matches!(tile.id.pack, PackKind::Day(m) if month.is_some_and(|month| m != month));
                beyond += usize::from(!ahead);
                continue;
            }
            layers += usize::from(!failed);
            in_view += usize::from(!tile.margin);
            taken.push(tile.id);
        }
        if (beyond > 0) != (self.beyond > 0) {
            if beyond > 0 {
                warn!(
                    wanted = wanted.tiles.len(),
                    layers = capacity,
                    beyond,
                    "the frame wants more tiles than the tile array holds; the rest are drawn from what is resident above them"
                );
            } else {
                info!("the tile array holds every tile the frame wants again");
            }
        }
        self.taken_set = taken.iter().copied().collect();
        self.taken = taken;
        self.in_view = in_view;
        self.beyond = beyond;
        if let Some(layers) = target.layers() {
            for (id, _) in layers.resident() {
                if self.taken_set.contains(&id) {
                    self.last_wanted.insert(id, self.computations);
                }
            }
        }
        self.publish(target);
    }

    /// Replace the slot's tiles with what is taken and not resident, failed or
    /// on its way.
    fn publish(&mut self, target: &impl TileTarget) {
        let layers = target.layers();
        let mut slot = self.shared.lock();
        let jobs: Vec<TileId> = self
            .taken
            .iter()
            .copied()
            .filter(|id| {
                !self.failed.contains(id)
                    && !slot.claimed.contains(id)
                    && layers.is_none_or(|layers| layers.layer_of(*id).is_none())
            })
            .collect();
        slot.jobs = jobs;
        slot.next = 0;
        drop(slot);
        self.shared.published.notify_all();
        self.republish = false;
    }

    /// Take results under what is left of the tick's byte budget and upload
    /// them, evicting where a layer is needed. Returns whether a tile the
    /// frame can draw was uploaded or failed, either of which can complete
    /// the set; the month ahead's tiles are drawn only once their month is in
    /// force, so they change nothing drawn now and ask for no frame.
    ///
    /// What is queued is taken at once, and while a worker is still reading,
    /// the drain waits for it until the budget is spent, at the most until
    /// [`DRAIN_WAIT`] after the tick's first drain began. Every result is
    /// uploaded before the drain returns, so no tile's texels outlive it.
    pub(super) fn drain(&mut self, target: &mut impl TileTarget) -> bool {
        self.drain_within(target, DRAIN_WAIT)
    }

    /// The tick in progress is over: the next one's drains have the whole
    /// budget and the whole wait again.
    pub(super) fn end_tick(&mut self) {
        self.tick = TickSpend::default();
    }

    fn drain_within(&mut self, target: &mut impl TileTarget, wait: Duration) -> bool {
        let Some(results) = self.results.clone() else {
            return false;
        };
        self.poked.store(false, Ordering::Release);
        let deadline = *self
            .tick
            .deadline
            .get_or_insert_with(|| Instant::now() + wait);
        let (mut received, mut uploads, mut failed_drawn) = (0_u64, Vec::new(), false);
        while self.tick.bytes < self.budget {
            let loaded = match results.try_recv() {
                Ok(loaded) => loaded,
                Err(_) if self.shared.lock().reading() => match results.recv_deadline(deadline) {
                    Ok(loaded) => loaded,
                    Err(_) => break,
                },
                Err(_) => break,
            };
            received += 1;
            self.shared.lock().claimed.remove(&loaded.id);
            match self.admit(&loaded, target.layers()) {
                Admit::Upload => {
                    let texels = loaded.texels.expect("admitted only when read");
                    self.tick.bytes += texels.len();
                    uploads.push(TileUpload {
                        id: loaded.id,
                        texels,
                        layer: None,
                    });
                }
                Admit::Fail(reason) => {
                    warn!(tile = ?loaded.id, %reason, "a tile could not be read; it is drawn from its ancestor");
                    failed_drawn |= self.drawn_now(loaded.id);
                    self.failed.insert(loaded.id);
                }
                Admit::Drop(why) => {
                    debug!(tile = ?loaded.id, why, "a tile read was dropped");
                    self.republish |= self.taken_set.contains(&loaded.id);
                }
            }
        }
        let more = !results.is_empty();
        self.reads += received;
        let uploaded = self.upload(uploads, target);
        if self.republish {
            self.publish(target);
        }
        if more {
            (self.wake)();
        }
        uploaded || failed_drawn
    }

    /// Whether `id` is a tile the frame draws from while the set in force
    /// holds: any but the month ahead's.
    fn drawn_now(&self, id: TileId) -> bool {
        match (id.pack, &self.inputs) {
            (PackKind::Day(month), Some(inputs)) => month == inputs.month,
            _ => true,
        }
    }

    /// Whether a result goes to the GPU, fails its tile, or is dropped.
    fn admit(&self, loaded: &Loaded, layers: Option<&TileLayers>) -> Admit {
        if self.packs.get(&loaded.id.pack).map(|open| open.generation) != Some(loaded.generation) {
            return Admit::Drop("read from a pack that has since been opened again or closed");
        }
        if let Err(reason) = &loaded.texels {
            return Admit::Fail(reason.clone());
        }
        if loaded.epoch != self.epoch {
            return Admit::Drop("read before the tile array was purged");
        }
        if !self.taken_set.contains(&loaded.id) {
            return Admit::Drop("no longer wanted");
        }
        if layers.is_some_and(|layers| layers.layer_of(loaded.id).is_some()) {
            return Admit::Drop("already resident");
        }
        Admit::Upload
    }

    /// Evict as many tiles outside the set as `uploads` needs layers beyond
    /// the free ones, the one wanted longest ago first, and upload. Returns
    /// whether a tile the frame draws from was uploaded or failed.
    fn upload(&mut self, mut uploads: Vec<TileUpload>, target: &mut impl TileTarget) -> bool {
        if uploads.is_empty() {
            return false;
        }
        let Some(layers) = target.layers() else {
            return false;
        };
        let free = layers.free() as usize;
        let mut victims: Vec<(u64, u32, TileId)> = Vec::new();
        if uploads.len() > free {
            victims = layers
                .resident()
                .filter(|(id, _)| !self.taken_set.contains(id))
                .map(|(id, layer)| (self.last_wanted.get(&id).copied().unwrap_or(0), layer, id))
                .collect();
            victims.sort_unstable_by_key(|&(wanted, layer, _)| (wanted, layer));
            victims.truncate(uploads.len() - free);
            if uploads.len() > free + victims.len() {
                uploads.truncate(free + victims.len());
                self.republish = true;
            }
        }
        let victims: Vec<TileId> = victims.into_iter().map(|(_, _, id)| id).collect();
        if !victims.is_empty() {
            for id in &victims {
                self.last_wanted.remove(id);
            }
            target.evict(&victims);
        }
        let ids: Vec<TileId> = uploads.iter().map(|upload| upload.id).collect();
        let failed = target.upload(uploads);
        for (id, reason) in &failed {
            warn!(tile = ?id, %reason, "a tile could not be uploaded; it is drawn from its ancestor");
            self.failed.insert(*id);
        }
        for id in ids.iter().filter(|id| !self.failed.contains(id)) {
            self.last_wanted.insert(*id, self.computations);
        }
        debug!(
            uploaded = ids.len() - failed.len(),
            evicted = victims.len(),
            "tiles made resident"
        );
        ids.iter().any(|&id| self.drawn_now(id))
    }

    /// Let go of every tile in the array, and of every read on its way: the
    /// resolution setting changed, or the device the array was on is gone.
    /// The next draw computes the wanted set afresh.
    pub(super) fn purge(&mut self, target: &mut impl TileTarget) {
        self.epoch += 1;
        target.purge();
        self.last_wanted.clear();
        self.taken.clear();
        self.taken_set.clear();
        self.in_view = 0;
        self.beyond = 0;
        self.inputs = None;
        let mut slot = self.shared.lock();
        slot.epoch = self.epoch;
        slot.jobs.clear();
        slot.next = 0;
        drop(slot);
        info!(epoch = self.epoch, "the tile array was purged");
    }

    pub(super) fn report(&self, target: &impl TileTarget) -> TileReport {
        let layers = target.layers();
        let mut resident: Vec<TileId> =
            layers.map_or_default(|layers| layers.resident().map(|(id, _)| id).collect());
        resident.sort_by_key(|id| (pack_order(id.pack), id.key));
        let mut failed: Vec<TileId> = self.failed.iter().copied().collect();
        failed.sort_by_key(|id| (pack_order(id.pack), id.key));
        let mut named = target.named();
        named.sort_by_key(|id| (pack_order(id.pack), id.key));
        TileReport {
            capacity: layers.map_or(0, TileLayers::capacity),
            wanted: self.taken.clone(),
            in_view: self.in_view,
            beyond: self.beyond,
            resident,
            failed,
            named,
            reads: self.reads,
            epoch: self.epoch,
            drag: self.inputs.as_ref().and_then(|inputs| inputs.drag),
            floors_installed: target.floors_installed(),
        }
    }
}

impl Drop for TileLoader {
    fn drop(&mut self) {
        self.shared.lock().stopping = true;
        self.shared.published.notify_all();
        // A worker blocked on a full channel is released by its receiver
        // going away.
        drop(self.results.take());
        for worker in self.workers.drain(..) {
            if worker.join().is_err() {
                error!("a tile loader thread panicked");
            }
        }
    }
}

/// The finest level the resolution setting allows for `geometry`: its face at
/// the widest setting, one level coarser for each halving of it. On the
/// shipped geometry that is `residency::finest_level`: 8192 the 2048 level,
/// 4096 the 1024 level, 2048 the floor's.
fn finest_allowed(geometry: &Geometry, texture_resolution: u32) -> u8 {
    let widest = TEXTURE_RESOLUTIONS
        .iter()
        .copied()
        .max()
        .unwrap_or(texture_resolution);
    let halvings =
        Geometry::level_of(widest).saturating_sub(Geometry::level_of(texture_resolution.max(1)));
    Geometry::level_of(geometry.face).saturating_sub(halvings)
}

/// An order of the packs, for the report's sorted lists.
fn pack_order(pack: PackKind) -> usize {
    match pack {
        PackKind::Day(month) => month,
        PackKind::Night => 12,
        PackKind::Mask => 13,
    }
}

#[cfg(test)]
mod tests;
