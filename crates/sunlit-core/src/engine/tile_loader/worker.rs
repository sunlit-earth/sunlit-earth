//! The loader's worker threads, and the slot they claim their tiles from.

use std::collections::{HashMap, HashSet};
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use crossbeam_channel::Sender;

use crate::assets::tiles::{Pack, PackKind};
use crate::renderer::tiles::{TileId, TileTexels, decode_tile};
use crate::thread_priority;
use sunlit_platform::notify::NotifyFn;

/// The slot the engine publishes to and the workers claim from.
pub(super) struct Slot {
    /// The tiles to read, most wanted first, and how many have been claimed.
    /// Replaced whole by a publish, which starts the claims over; a claim
    /// takes its tile under the lock, so no worker holds a place in a list
    /// that has been replaced.
    pub(super) jobs: Vec<TileId>,
    pub(super) next: usize,
    /// Claimed and not yet taken back by the engine. A publish leaves them
    /// out, so a tile is never read twice at once.
    pub(super) claimed: HashSet<TileId>,
    pub(super) packs: HashMap<PackKind, (Arc<Pack>, u64)>,
    pub(super) epoch: u64,
    /// Whether a blob is decoded to RGBA8 before it is handed back.
    pub(super) decode: bool,
    pub(super) stopping: bool,
}

pub(super) struct Claim {
    pub(super) id: TileId,
    pub(super) pack: Arc<Pack>,
    pub(super) generation: u64,
    pub(super) epoch: u64,
    pub(super) decode: bool,
}

impl Slot {
    /// Whether a worker holds a tile it has not handed back, or has one left
    /// to claim.
    pub(super) fn reading(&self) -> bool {
        !self.claimed.is_empty()
            || self.jobs[self.next.min(self.jobs.len())..]
                .iter()
                .any(|id| self.packs.contains_key(&id.pack))
    }

    fn claim(&mut self) -> Option<Claim> {
        while let Some(&id) = self.jobs.get(self.next) {
            self.next += 1;
            let Some((pack, generation)) = self.packs.get(&id.pack) else {
                continue;
            };
            self.claimed.insert(id);
            return Some(Claim {
                id,
                pack: Arc::clone(pack),
                generation: *generation,
                epoch: self.epoch,
                decode: self.decode,
            });
        }
        None
    }
}

pub(super) struct Shared {
    pub(super) slot: Mutex<Slot>,
    /// Signalled by every publish and by the stop.
    pub(super) published: Condvar,
}

impl Shared {
    pub(super) fn lock(&self) -> MutexGuard<'_, Slot> {
        self.slot
            .lock()
            .expect("the tile loader's lock is poisoned")
    }

    /// The next tile to read, waiting while there is none; `None` once the
    /// loader stops.
    fn next(&self) -> Option<Claim> {
        let mut slot = self.lock();
        loop {
            if slot.stopping {
                return None;
            }
            if let Some(claim) = slot.claim() {
                return Some(claim);
            }
            slot = self
                .published
                .wait(slot)
                .expect("the tile loader's lock is poisoned");
        }
    }
}

/// One tile read back.
pub(super) struct Loaded {
    pub(super) id: TileId,
    pub(super) generation: u64,
    pub(super) epoch: u64,
    pub(super) texels: Result<TileTexels, String>,
}

impl Claim {
    /// Read the tile's blob, and decode it where the array wants texels, a
    /// panic in either failing this tile alone.
    pub(super) fn read(self) -> Loaded {
        let Self {
            id,
            pack,
            generation,
            epoch,
            decode,
        } = self;
        let read = || {
            let entry = pack
                .find(id.key)
                .filter(|entry| !entry.ocean && !entry.whole_face)
                .ok_or_else(|| format!("{:?} has no blob in its pack", id.key))?;
            let blob = pack.read(entry).map_err(|e| e.to_string())?;
            if decode {
                decode_tile(&blob, pack.layer()).map(TileTexels::Decoded)
            } else {
                Ok(TileTexels::Blocks(blob))
            }
        };
        let texels = panic::catch_unwind(AssertUnwindSafe(read))
            .unwrap_or_else(|_| Err("the read panicked".to_owned()));
        Loaded {
            id,
            generation,
            epoch,
            texels,
        }
    }
}

/// Holds the tile loader's reads while shut.
///
/// Open unless someone shuts it, and the app never does: an engine test shuts
/// it to keep the tiles a frame wants on their way for as long as the case
/// needs, which no amount of waiting on the workers could make reliable. A
/// worker holds its claimed tile while it waits, so the tile counts as on its
/// way.
#[derive(Clone, Default)]
pub struct TileGate(Arc<(Mutex<bool>, Condvar)>);

impl TileGate {
    /// Hold every read that has not started.
    pub fn shut(&self) {
        *self.lock() = true;
    }

    /// Let the reads go on.
    pub fn open(&self) {
        *self.lock() = false;
        self.0.1.notify_all();
    }

    fn lock(&self) -> MutexGuard<'_, bool> {
        self.0
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Wait while the gate is shut. Returns `false` when `stopping` says the
    /// loader is going first.
    fn pass(&self, stopping: impl Fn() -> bool) -> bool {
        let mut shut = self.lock();
        while *shut {
            if stopping() {
                return false;
            }
            shut = self
                .0
                .1
                .wait_timeout(shut, Duration::from_millis(10))
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
        true
    }
}

/// How the loader reads.
pub(in crate::engine) struct LoaderConfig {
    /// Whether the tile array is RGBA8, so the workers decode the blocks.
    pub decode: bool,
    /// The surface sampler's anisotropy, which the wanted set counts texels
    /// with.
    pub anisotropy: u16,
    /// Worker threads; `tiles::default_threads()` in the engine.
    pub workers: usize,
    pub gate: TileGate,
}

/// A worker: claim, read, hand back, until the loader stops.
pub(super) fn work(
    shared: &Shared,
    results: &Sender<Loaded>,
    wake: &NotifyFn,
    poked: &AtomicBool,
    gate: &TileGate,
) {
    thread_priority::lower_current_thread("tile loader");
    while let Some(claim) = shared.next() {
        if !gate.pass(|| shared.lock().stopping) {
            return;
        }
        if results.send(claim.read()).is_err() {
            return;
        }
        if !poked.swap(true, Ordering::AcqRel) {
            wake();
        }
    }
}
