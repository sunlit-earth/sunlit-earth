//! Whose turn it is to drive an engine: a seat for every case that has an
//! engine working for it, and a lock for every engine that cases share.

use std::cell::RefCell;
use std::sync::{Condvar, LazyLock, Mutex, MutexGuard, PoisonError};

/// The shared engines, in the order a case that needs two of them takes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Group {
    Surface,
    Variant,
    Landmark,
    RealSky,
    Sky,
    Plain,
    Watching,
    Covering,
}

const GROUPS: usize = Group::Covering as usize + 1;

static GROUP_LOCKS: [Mutex<()>; GROUPS] = [const { Mutex::new(()) }; GROUPS];

/// The most cases that work at once, whatever the machine: an engine on a GPU
/// holds a few hundred MiB while it draws.
const MOST_SEATS: usize = 8;

/// The seats not taken.
static FREE_SEATS: LazyLock<Mutex<usize>> = LazyLock::new(|| Mutex::new(seats()));
static SEAT_FREED: Condvar = Condvar::new();

/// What `SUNLIT_EARTH_TEST_ENGINES` says, and without it half the machine's
/// threads on Windows, since a case keeps its engine's thread, its pack builds
/// and on a software adapter the rasterizer busy, and one anywhere else.
///
/// On lavapipe engines side by side have crashed the process, and on Metal
/// nobody has tried; `docs/testing.md` has the runs.
fn seats() -> usize {
    if let Some(asked) = sunlit_core::env_override("SUNLIT_EARTH_TEST_ENGINES") {
        return asked
            .parse()
            .ok()
            .filter(|&seats| seats > 0)
            .unwrap_or_else(|| panic!("SUNLIT_EARTH_TEST_ENGINES={asked} is not a count"));
    }
    if !cfg!(windows) {
        return 1;
    }
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    (threads / 2).clamp(1, MOST_SEATS)
}

/// One of the seats, free again when this is dropped.
struct Seat;

impl Seat {
    fn take() -> Self {
        let mut free = FREE_SEATS.lock().unwrap_or_else(PoisonError::into_inner);
        while *free == 0 {
            free = SEAT_FREED
                .wait(free)
                .unwrap_or_else(PoisonError::into_inner);
        }
        *free -= 1;
        Self
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        *FREE_SEATS.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        SEAT_FREED.notify_one();
    }
}

/// Proof that this thread may drive an engine, held for a case's whole body.
///
/// A shared engine is reachable only through a reference to one, which locks
/// the engine's group for as long as this lives.
pub(crate) struct Gpu {
    seat: RefCell<Option<Seat>>,
    groups: RefCell<Vec<(Group, MutexGuard<'static, ()>)>>,
}

/// A turn for a case that starts an engine of its own.
pub(crate) fn gpu() -> Gpu {
    Gpu {
        seat: RefCell::new(Some(Seat::take())),
        groups: RefCell::default(),
    }
}

/// A turn for a case that works on a shared engine and starts none: it takes
/// its seat only once the engine is its own, so a case waiting for one keeps
/// no other from working.
pub(crate) fn shared_gpu() -> Gpu {
    Gpu {
        seat: RefCell::default(),
        groups: RefCell::default(),
    }
}

impl Gpu {
    /// Make `group`'s engine this case's until the end of it, recovering the
    /// lock when an earlier case panicked holding it.
    ///
    /// No seat is held while waiting for the lock, and two groups are only
    /// ever taken in their order, so no two cases can wait for each other.
    pub(crate) fn join(&self, group: Group) {
        let mut groups = self.groups.borrow_mut();
        if groups.iter().any(|(joined, _)| *joined == group) {
            return;
        }
        if let Some((last, _)) = groups.last() {
            assert!(*last < group, "{group:?} is taken before {last:?}");
        }
        self.seat.take();
        let lock = GROUP_LOCKS[group as usize]
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        groups.push((group, lock));
        self.seat.replace(Some(Seat::take()));
    }
}
