//! The one owner of every place that belongs to the user rather than to the
//! process: the data folder and what lives in it, the config file, the caches,
//! the memory metrics, the pictures folder, and the state that is not a path
//! (the autostart entry, the browser and file manager, the desktop wallpaper).
//!
//! A process reaches any of it only after [`claim`], which the binary's `main`
//! calls first and nothing else calls. In a test process nothing has claimed,
//! so resolving a location or calling [`require`] panics, and the test that
//! reached for the user's files fails instead of writing to them. A test that
//! wants to see a write holds [`scratch_for_this_thread`], under which the
//! locations resolve into a folder of its own.
//!
//! The claim is checked before any environment override is read, so an
//! override exported in a developer's shell opens no path around it.

use std::cell::RefCell;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Moves the data folder, and with it everything that has no override of its
/// own: the log files, the wallpaper output, the instance lock on macOS.
const ENV_DATA_DIR: &str = "SUNLIT_EARTH_DATA_DIR";
/// Moves the config file.
const ENV_CONFIG: &str = "SUNLIT_EARTH_CONFIG";
/// Moves the cloud cache and the tile cache.
const ENV_CACHE_DIR: &str = "SUNLIT_EARTH_CACHE_DIR";
/// Moves the folder of the memory metrics CSV.
const ENV_METRICS_DIR: &str = "SUNLIT_EARTH_METRICS_DIR";

/// The data folder's name under the platform's local data directory.
pub const APP_FOLDER: &str = "SunlitEarth";
/// The config file's name in the data folder.
const CONFIG_FILE_NAME: &str = "config.toml";

static CLAIMED: OnceLock<()> = OnceLock::new();

thread_local! {
    static SCRATCH: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// Let this process reach the user's files and state.
///
/// Called once, as the first statement of the binary's `main`. The library
/// never calls it, and no test does: the source scan in this module's tests
/// fails any other caller.
pub fn claim() {
    let _ = CLAIMED.set(());
}

/// Fail unless this process has claimed user state.
///
/// For state that is not a path, which a scratch folder cannot stand in for,
/// so it fails under [`scratch_for_this_thread`] too.
///
/// :param what: the thing about to be reached, for the panic message
///
/// # Panics
///
/// When nothing has claimed user state, which is every test process.
#[track_caller]
pub fn require(what: &str) {
    if CLAIMED.get().is_none() {
        unclaimed(what);
    }
}

/// The folder this application keeps its own files in.
///
/// `SUNLIT_EARTH_DATA_DIR` where set, else `SunlitEarth` under
/// `dirs::data_local_dir`: `%LOCALAPPDATA%\SunlitEarth` on Windows,
/// `~/.local/share/SunlitEarth` on Linux and
/// `~/Library/Application Support/SunlitEarth` on macOS. `None` on a system
/// with no local data directory.
///
/// # Panics
///
/// When this process has not claimed user state and the thread holds no
/// scratch folder.
#[track_caller]
#[must_use]
pub fn data_dir() -> Option<PathBuf> {
    sources("the data folder").data_dir()
}

/// The config file: `SUNLIT_EARTH_CONFIG`, else `config.toml` in
/// [`data_dir`].
///
/// # Panics
///
/// As [`data_dir`].
#[track_caller]
#[must_use]
pub fn config_file() -> Option<PathBuf> {
    sources("the config file").config_file()
}

/// The folder of the cloud cache and the tile cache:
/// `SUNLIT_EARTH_CACHE_DIR`, else [`data_dir`].
///
/// # Panics
///
/// As [`data_dir`].
#[track_caller]
#[must_use]
pub fn cache_dir() -> Option<PathBuf> {
    sources("the cache folder").cache_dir()
}

/// The folder of the memory metrics CSV: `SUNLIT_EARTH_METRICS_DIR`, else
/// [`data_dir`].
///
/// # Panics
///
/// As [`data_dir`].
#[track_caller]
#[must_use]
pub fn metrics_dir() -> Option<PathBuf> {
    sources("the metrics folder").metrics_dir()
}

/// Where an export starts: the user's pictures folder where it exists, else
/// the home folder.
///
/// # Panics
///
/// As [`data_dir`].
#[track_caller]
#[must_use]
pub fn pictures_dir() -> Option<PathBuf> {
    sources("the pictures folder").pictures_dir()
}

/// Resolve every location of this module under `dir` on the calling thread,
/// for as long as the guard lives.
///
/// The environment overrides are ignored under it, and [`require`] still
/// fails. Other threads, those the code under test starts included, see no
/// scratch folder. Guards nest: dropping one puts back what was there before.
///
/// :param dir: the folder to resolve under, which the caller owns
#[doc(hidden)]
#[must_use = "the scratch folder applies only while the guard lives"]
pub fn scratch_for_this_thread(dir: &Path) -> ScratchGuard {
    let previous = SCRATCH.with(|slot| slot.replace(Some(dir.to_path_buf())));
    ScratchGuard {
        previous,
        _this_thread: PhantomData,
    }
}

/// Holds a thread's scratch folder; see [`scratch_for_this_thread`].
#[doc(hidden)]
pub struct ScratchGuard {
    previous: Option<PathBuf>,
    _this_thread: PhantomData<*const ()>,
}

impl Drop for ScratchGuard {
    fn drop(&mut self) {
        let previous = self.previous.take();
        let _ = SCRATCH.try_with(|slot| *slot.borrow_mut() = previous);
    }
}

/// The inputs every location is resolved from.
#[derive(Debug, Default)]
struct Sources {
    data_dir: Option<PathBuf>,
    config_file: Option<PathBuf>,
    cache_dir: Option<PathBuf>,
    metrics_dir: Option<PathBuf>,
    local_data: Option<PathBuf>,
    pictures: Option<PathBuf>,
    home: Option<PathBuf>,
}

impl Sources {
    /// The user's own: the environment overrides and what `dirs` answers.
    #[expect(
        clippy::disallowed_methods,
        reason = "the one place the user's folders are asked for"
    )]
    fn user() -> Self {
        let env = |name| crate::env_override(name).map(PathBuf::from);
        Self {
            data_dir: env(ENV_DATA_DIR),
            config_file: env(ENV_CONFIG),
            cache_dir: env(ENV_CACHE_DIR),
            metrics_dir: env(ENV_METRICS_DIR),
            local_data: dirs::data_local_dir(),
            pictures: dirs::picture_dir(),
            home: dirs::home_dir(),
        }
    }

    /// Everything under `root`, with no override.
    fn scratch(root: &Path) -> Self {
        Self {
            data_dir: Some(root.to_path_buf()),
            home: Some(root.to_path_buf()),
            ..Self::default()
        }
    }

    fn data_dir(&self) -> Option<PathBuf> {
        self.data_dir
            .clone()
            .or_else(|| Some(self.local_data.as_ref()?.join(APP_FOLDER)))
    }

    fn config_file(&self) -> Option<PathBuf> {
        self.config_file
            .clone()
            .or_else(|| Some(self.data_dir()?.join(CONFIG_FILE_NAME)))
    }

    fn cache_dir(&self) -> Option<PathBuf> {
        self.cache_dir.clone().or_else(|| self.data_dir())
    }

    fn metrics_dir(&self) -> Option<PathBuf> {
        self.metrics_dir.clone().or_else(|| self.data_dir())
    }

    fn pictures_dir(&self) -> Option<PathBuf> {
        self.pictures
            .clone()
            .filter(|folder| folder.is_dir())
            .or_else(|| self.home.clone())
    }
}

/// The sources for this thread: its scratch folder, else the user's own once
/// the process has claimed them.
#[track_caller]
fn sources(what: &str) -> Sources {
    if let Some(root) = SCRATCH.with(|slot| slot.borrow().clone()) {
        return Sources::scratch(&root);
    }
    require(what);
    Sources::user()
}

#[track_caller]
fn unclaimed(what: &str) -> ! {
    panic!(
        "{what} belongs to the user, and this process has not claimed user state. \
         Only the binary's main claims it; a test that needs a location holds \
         sunlit_platform::user_state::scratch_for_this_thread, and one that needs \
         the real state is an e2e case. See docs/testing.md, \"User state\"."
    );
}

#[cfg(test)]
mod tests;
