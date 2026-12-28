//! Wallpaper export: where the file goes, how it is encoded, and on Windows the
//! monitor query and `SystemParametersInfoW` that make it the desktop.
//!
//! The first two halves are the same everywhere, which is why this module is no
//! longer Windows-only: every platform with a setter writes the same PNG into
//! the same directory under its own data directory, and only the act of handing
//! it to the desktop differs. The Linux side of that act is a table of per-desktop
//! commands in [`crate::desktop`], because there is no system call to make
//! there; the Win32 half is here, behind a `cfg`, because it is one.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tracing::{debug, warn};

#[cfg(any(target_os = "linux", test))]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub(crate) use linux::{check_supported, set_wallpaper_job};
#[cfg(target_os = "macos")]
pub(crate) use macos::{check_supported, set_wallpaper_job};
#[cfg(windows)]
pub(crate) use windows::{ensure_dpi_awareness, enumerate_monitors, set_wallpaper_job};

/// How many of the newest generations stay whatever the screens show, the one
/// just published included.
///
/// Two everywhere but macOS: the one just published and the one before it,
/// which a desktop may still be fading out of.
///
/// Twelve on macOS, an hour at the default refresh, because a publish paints
/// only the active Space of each screen and nothing records what path an
/// inactive one still holds. An hour of them is the cheapest way to make a
/// stale Space show an old Earth rather than a missing file. Provisional until
/// somebody with a Mac says what a Space does when its file has gone.
#[cfg(not(target_os = "macos"))]
pub(crate) const GENERATIONS_KEPT: usize = 2;
#[cfg(target_os = "macos")]
pub(crate) const GENERATIONS_KEPT: usize = 12;

/// How many generations stay for screens that are not connected, which show
/// the path they were last given when they come back.
const ABSENT_KEPT: usize = 4;

/// How many generations no setter confirmed stay for one connected screen, from
/// either end: this many of the newest, and this many of the oldest. As many
/// again stay for the screens that are not connected, taken together.
///
/// A setter can fail after it has painted something, and nothing says which
/// screens it got to. So the count for a screen is of the failures that may have
/// painted it since it was last painted for certain, the publish in flight left
/// out. Up to twice this many are all kept. Beyond that, a screen loses its file
/// where the last failure that did paint it is neither among its oldest nor its
/// newest.
const UNCONFIRMED_KEPT: usize = 2;

/// The file in a generation's directory that says which screens show it.
const RECORD_NAME: &str = "screens.toml";

/// Return the wallpaper output directory, creating it if it does not exist.
///
/// [`crate::user_state::data_dir`], which is where the config file and the cloud
/// cache already are.
pub fn wallpaper_dir() -> Result<PathBuf, String> {
    let dir = crate::user_state::data_dir()
        .ok_or_else(|| "no local data directory on this system".to_owned())?;
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Failed to create wallpaper directory: {e}"))?;
    Ok(dir)
}

/// The files the last publish in this process wrote.
///
/// Remembered rather than asked of the filesystem every time, because two
/// publishes can land inside one tick of the clock that stamps their
/// modification times, and the read-back has to name the newer of them. Empty
/// until this process has published, where the modification times are all there
/// is to go on.
///
/// A poisoned lock is taken as it stands: the value behind it has no invariant a
/// panic could leave half-built, so refusing it would turn one panic into a
/// publish path that panics for the rest of the session.
static PUBLISHED: Mutex<Option<Vec<PathBuf>>> = Mutex::new(None);

/// The screens one run of a setter paints, by monitor id.
///
/// Ids rather than file names, because screens that show the same picture share
/// one file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Painted {
    /// The screens that show these images for certain.
    pub(crate) screens: Vec<String>,
    /// What else the setter may have painted, absent for one that addresses
    /// each screen by itself.
    pub(crate) elsewhere: Option<Elsewhere>,
}

/// A setter's reach past the screens a publish names: to screens that are not
/// connected, which show the image when they come back.
///
/// Only "may", because how a desktop treats a screen that is away is not known
/// for every setter. What is known is that one setter treats it alike every
/// time, so its latest run replaces what its earlier ones left there, and
/// replaces nothing another setter did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Elsewhere {
    pub(crate) setter: String,
    /// The screens the setter was told to leave as they are.
    pub(crate) left_alone: Vec<String>,
}

impl Painted {
    /// These screens and no other.
    #[cfg(any(windows, target_os = "macos", test))]
    pub(crate) fn only(screens: Vec<String>) -> Self {
        Self {
            screens,
            elsewhere: None,
        }
    }

    /// Every connected screen, by a setter that takes no screen's name.
    #[cfg(any(windows, target_os = "macos", test))]
    pub(crate) fn every(connected: Vec<String>, setter: &str) -> Self {
        Self {
            screens: connected,
            elsewhere: Some(Elsewhere {
                setter: setter.to_owned(),
                left_alone: Vec::new(),
            }),
        }
    }
}

/// What a generation's directory says about the publish that wrote it.
///
/// A generation without a readable record was left by an older version, or by a
/// process that ended while it wrote the images. It may be on any screen, and is
/// older than every generation with one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    /// One more than the highest on disk when this was written. The order of
    /// publishes, which file times are not: a clock can be set back.
    sequence: u64,
    /// Whether the desktop's setter took the images. False from before the
    /// setter runs until it has succeeded, and so for good where it failed.
    confirmed: bool,
    /// What the setter was asked to paint, and once confirmed what it painted.
    painted: Painted,
}

impl Record {
    fn read(generation: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(generation.join(RECORD_NAME)).ok()?;
        toml::from_str(&text).ok()
    }

    fn write(&self, generation: &Path) -> Result<(), String> {
        let path = generation.join(RECORD_NAME);
        let unfinished = crate::files::unfinished(&path, ".tmp");
        toml::to_string_pretty(self)
            .map_err(|e| e.to_string())
            .and_then(|text| {
                std::fs::write(&unfinished, text)
                    .and_then(|()| std::fs::rename(&unfinished, &path))
                    .map_err(|e| e.to_string())
            })
            .map_err(|e| format!("Failed to record the wallpaper's screens: {e}"))
    }

    /// The sequence number of the next publish under `root`.
    fn next_sequence(root: &Path) -> u64 {
        generation_dirs(root)
            .iter()
            .filter_map(|dir| Self::read(dir))
            .map(|record| record.sequence)
            .max()
            .map_or(0, |highest| highest.saturating_add(1))
    }
}

/// The number of publishes so far in this process, which makes a generation id
/// unique even for two publishes inside one clock tick.
static GENERATION_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A directory name unique to this publish.
///
/// The wall-clock millisecond orders generations across a restart the way the
/// slot scheme's modification times did; the process id and a counter make it
/// unique when two publishes share a millisecond or two processes publish at
/// once, so no path is ever reused.
fn generation_name() -> String {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let counter = GENERATION_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("gen-{millis}-{}-{counter}", std::process::id())
}

/// Whether a directory entry is a generation directory.
fn is_generation_dir(path: &Path) -> bool {
    path.is_dir()
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("gen-"))
}

/// The publish counter a generation directory carries, for ordering two that a
/// coarse-grained filesystem clock stamped with the same modification time.
///
/// The trailing field of `gen-<millis>-<pid>-<counter>`. Zero where it cannot be
/// read, which only matters as a tie-break under an equal modification time and
/// never decides the answer between two publishes a clock tick apart.
fn generation_ordinal(dir: &Path) -> u64 {
    dir.file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.rsplit('-').next())
        .and_then(|digits| digits.parse().ok())
        .unwrap_or(0)
}

/// A generation's recency: its place in the record, then its newest file's
/// modification time and its publish counter. One without a record ranks below
/// every one with. `None` where it holds no image.
fn generation_recency(dir: &Path) -> Option<(Option<u64>, std::time::SystemTime, u64)> {
    let sequence = Record::read(dir).map(|record| record.sequence);
    generation_modified(dir).map(|time| (sequence, time, generation_ordinal(dir)))
}

/// Every generation directory under the wallpaper directory.
fn generation_dirs(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| is_generation_dir(path))
        .collect()
}

/// The PNG files of one generation, in name order.
fn generation_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("png"))
        })
        .collect();
    files.sort();
    files
}

/// When the most recently written file of a generation was written, where there
/// is one to ask.
fn generation_modified(dir: &Path) -> Option<std::time::SystemTime> {
    generation_files(dir)
        .iter()
        .filter_map(|path| modified(path))
        .max()
}

/// The most recently written generation directory, where there is one.
///
/// By [`generation_recency`], which carries the order across a restart: a
/// process that did not do the publishing reads the newest generation and its
/// next publish is a newer one still.
fn newest_generation(dir: &Path) -> Option<PathBuf> {
    generation_dirs(dir)
        .into_iter()
        .filter_map(|dir| generation_recency(&dir).map(|key| (key, dir)))
        .max_by(|(a, _), (b, _)| a.cmp(b))
        .map(|(_, dir)| dir)
}

/// The files the most recent publish wrote, empty where nothing has published.
///
/// What this process wrote, where it has written anything, and otherwise the
/// newest generation on disk, which is how a process that did not do the
/// publishing gets the same answer. Where the setter ran and took them, that is
/// also what the desktop's own store holds, which is what lets a test read the
/// setting back and recognize it; a publish whose setter failed is named here
/// too, because the generation is committed before the setter runs.
pub fn published_wallpaper_files() -> Result<Vec<PathBuf>, String> {
    if let Some(files) = PUBLISHED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
    {
        return Ok(files);
    }
    let dir = wallpaper_dir()?;
    Ok(newest_generation(&dir).map_or_default(|dir| generation_files(&dir)))
}

/// When a file was last written, or `None` where there is no file to ask.
fn modified(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
}

/// One publish in progress: its own directory, and what it has written so far.
///
/// Every publish gets a directory of its own, `gen-<id>` under the wallpaper
/// directory, and writes its images into it: `gen-<id>/<index>.png` per screen,
/// plus `gen-<id>/canvas.png` where the mode spans them. No two publishes ever
/// share a directory, so no path a desktop was handed is ever written or deleted
/// again while that desktop still holds it. That is what keeps a shell that
/// watches its wallpaper file, which Plasma does, from decoding a half-written
/// image or asserting on a file that changed under a watch it had moved on from.
///
/// The unique directory also satisfies, by construction and for every publish
/// rather than every other one, the requirement a desktop keys on: a new image
/// arrives on a path the desktop is not already showing, so the setter has a file
/// to load. plasmashell ignores a second `plasma-apply-wallpaperimage` of a file
/// it already shows, and a `gsettings` or `xfconf-query` write of the value
/// already stored notifies nothing; a fresh path per publish sidesteps both.
///
/// Windows needs none of this in principle, since `SystemParametersInfoW` reads
/// whatever path it is handed, but it writes through the same directories so
/// there is one lifecycle rather than two.
///
/// Beside the images lies a [`Record`] of the screens they went to. It is on
/// disk because a screen can show one generation across any number of restarts.
///
/// Nothing existing is touched while a publish is in flight. The directory is new
/// and empty, each image is written into it atomically, and what earlier
/// publishes left waits for [`Handover::confirm`], so a failed encode leaves the
/// desktop exactly as it was. Dropped before [`commit`], it takes its directory
/// with it.
///
/// [`commit`]: Publication::commit
pub(crate) struct Publication {
    dir: PathBuf,
    files: Vec<PathBuf>,
    committed: bool,
}

impl Drop for Publication {
    fn drop(&mut self) {
        if !self.committed {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

/// A committed publish on its way through the desktop's setter.
///
/// Confirmed once the setter has taken the images. A setter that fails just
/// drops it, which leaves the generation recorded as one that may be on a
/// screen and every generation a setter did confirm where it is.
#[must_use = "a publish nobody confirms counts as one whose setter failed"]
pub(crate) struct Handover {
    dir: PathBuf,
    sequence: u64,
    connected: Vec<String>,
    painted: Painted,
}

/// Where each of a job's images went, index for index with `job.monitors`.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(crate) struct WrittenImages {
    /// The file that screen's picture went to, or `None` for a screen this mode
    /// does not paint and which keeps the wallpaper it has.
    pub(crate) paths: Vec<Option<PathBuf>>,
    /// The anchor screen's own file, absent where the anchor has no picture.
    pub(crate) anchor: Option<PathBuf>,
}

/// Start a fresh generation to publish into.
///
/// The directory is created empty and no earlier generation is touched.
pub(crate) fn begin_publication() -> Result<Publication, String> {
    let root = wallpaper_dir()?;
    let dir = root.join(generation_name());
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Failed to create the wallpaper generation directory: {e}"))?;
    Ok(Publication {
        dir,
        files: Vec::new(),
        committed: false,
    })
}

impl Publication {
    /// Encode one RGBA8 image into this generation and answer with its path.
    ///
    /// Written atomically by [`crate::image_file::write_image`], so a reader
    /// watching the destination sees the whole file or no file, never a
    /// truncated one. The destination is a name no publish has used before, so
    /// the rename creates it rather than replacing a file some shell may hold
    /// open.
    ///
    /// The fastest compression, because the user waits for the "Set as
    /// Wallpaper" operation to complete and a larger file is the cheaper half
    /// of that trade. Windows preserves PNG wallpapers losslessly (no JPEG
    /// transcode).
    pub(crate) fn write(
        &mut self,
        suffix: &str,
        pixels: &[u8],
        width: u32,
        height: u32,
    ) -> Result<PathBuf, String> {
        let path = self.dir.join(format!("{suffix}.png"));
        debug!(path = %path.display(), width, height, "saving wallpaper PNG");

        crate::image_file::write_png(&path, pixels, width, height)?;

        self.files.push(path.clone());
        Ok(path)
    }

    /// Write every image one job carries and answer with where each went.
    ///
    /// Two screens showing the same picture cost one render, and this is what
    /// carries that as far as the file: one encode and one path, named after
    /// whichever screen came first. A screen the mode does not paint is `None`
    /// rather than a gap, so the answer stays index-for-index with
    /// `job.monitors` and a caller can tell which screen each path belongs to.
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(crate) fn write_job(
        &mut self,
        job: &crate::engine::wallpaper_sink::WallpaperJob,
    ) -> Result<WrittenImages, String> {
        use std::sync::Arc;

        use crate::engine::wallpaper_sink::Frame;

        let mut written: Vec<(Arc<Frame>, PathBuf)> = Vec::new();
        let mut paths: Vec<Option<PathBuf>> = Vec::with_capacity(job.monitors.len());
        let mut anchor = None;
        for index in 0..job.monitors.len() {
            let Some(frame) = job.image_for(index)? else {
                paths.push(None);
                continue;
            };
            let seen = written
                .iter()
                .find(|(seen, _)| Arc::ptr_eq(seen, &frame))
                .map(|(_, path)| path.clone());
            let path = if let Some(path) = seen {
                path
            } else {
                let path =
                    self.write(&index.to_string(), &frame.pixels, frame.width, frame.height)?;
                written.push((Arc::clone(&frame), path.clone()));
                path
            };
            if index == job.anchor {
                anchor = Some(path.clone());
            }
            paths.push(Some(path));
        }
        Ok(WrittenImages { paths, anchor })
    }

    /// Record this publication as the one the desktop is being handed.
    ///
    /// Called once the images are written and before the setter runs, so that a
    /// process that ends in between leaves a record of what may be on screen.
    /// Nothing a setter confirmed is removed here, only part of a long run of
    /// publishes whose setters failed; see [`UNCONFIRMED_KEPT`].
    ///
    /// :param connected: the ids of every screen of the session
    /// :param painted: the screens the setter is about to paint
    /// :returns: an error where the record cannot be written, which removes the
    ///     publish like any other failed write
    pub(crate) fn commit(
        mut self,
        connected: Vec<String>,
        painted: Painted,
    ) -> Result<Handover, String> {
        let handover = Handover {
            sequence: self.dir.parent().map_or(0, Record::next_sequence),
            dir: self.dir.clone(),
            connected,
            painted,
        };
        handover.record(false)?;
        self.committed = true;
        *PUBLISHED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Some(std::mem::take(&mut self.files));
        handover.sweep();
        Ok(handover)
    }
}

impl Handover {
    /// Record that the setter painted what [`Publication::commit`] was told it
    /// would, and sweep the generations no screen shows any more.
    ///
    /// Where that cannot be recorded the publish stays unconfirmed, and nothing
    /// is swept on the strength of it.
    pub(crate) fn confirm(self) {
        match self.record(true) {
            Ok(()) => self.sweep(),
            Err(e) => warn!("{e}"),
        }
    }

    /// [`Self::confirm`] for a setter that painted other screens than it was
    /// about to.
    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn confirm_as(mut self, painted: Painted) {
        self.painted = painted;
        self.confirm();
    }

    fn record(&self, confirmed: bool) -> Result<(), String> {
        Record {
            sequence: self.sequence,
            confirmed,
            painted: self.painted.clone(),
        }
        .write(&self.dir)
    }

    fn sweep(&self) {
        if let Some(root) = self.dir.parent() {
            sweep_generations(root, &self.dir, &self.connected, GENERATIONS_KEPT);
        }
    }
}

/// Which screens may still show an older generation, on a walk from the newest
/// one back.
#[derive(Default)]
struct Repainted {
    /// The screens some newer publish painted for certain.
    screens: HashSet<String>,
    /// For each setter with a reach past the screens it was given, those that
    /// every newer run of it left alone. A setter not in here has not run since.
    left_alone: HashMap<String, HashSet<String>>,
}

impl Repainted {
    /// Whether `screen` may show what `painted` describes.
    fn may_show(&self, screen: &String, painted: &Painted) -> bool {
        if self.screens.contains(screen) {
            return false;
        }
        painted.screens.contains(screen)
            || painted.elsewhere.as_ref().is_some_and(|elsewhere| {
                !elsewhere.left_alone.contains(screen)
                    && self
                        .left_alone
                        .get(&elsewhere.setter)
                        .is_none_or(|left_alone| left_alone.contains(screen))
            })
    }

    /// Whether any screen may, one whose id appears nowhere included.
    fn any_may_show(&self, painted: &Painted) -> bool {
        let elsewhere = painted.elsewhere.as_ref();
        painted
            .screens
            .iter()
            .any(|screen| self.may_show(screen, painted))
            || elsewhere.is_some_and(|elsewhere| {
                self.left_alone
                    .get(&elsewhere.setter)
                    .is_none_or(|left| left.iter().any(|screen| self.may_show(screen, painted)))
            })
    }

    fn add(&mut self, painted: Painted) {
        self.screens.extend(painted.screens);
        if let Some(elsewhere) = painted.elsewhere {
            let left_alone: HashSet<String> = elsewhere.left_alone.into_iter().collect();
            self.left_alone
                .entry(elsewhere.setter)
                .and_modify(|still| still.retain(|screen| left_alone.contains(screen)))
                .or_insert(left_alone);
        }
    }
}

/// Remove the generations no screen shows, going by their records.
///
/// A screen shows the newest generation confirmed for it, or a newer one: the
/// latest of each setter whose reach may include it, or one that was never
/// confirmed. What stays is each confirmed generation some connected screen may
/// show by that rule, at most [`ABSENT_KEPT`] for screens that are gone, those
/// that no setter confirmed within [`UNCONFIRMED_KEPT`], and the newest `kept`
/// whoever shows them. A desktop has at most a few setters, so the number of
/// connected screens and those three bound what is on disk.
///
/// While `current` waits for its setter only generations that no setter
/// confirmed go, so a setter that then fails has cost the desktop nothing.
///
/// `kept` is a parameter rather than [`GENERATIONS_KEPT`] read directly, so
/// one test covers every platform's depth.
fn sweep_generations(root: &Path, current: &Path, connected: &[String], kept: usize) {
    let mut generations: Vec<PathBuf> = generation_dirs(root)
        .into_iter()
        .filter(|dir| dir != current)
        .collect();
    generations.sort_by_cached_key(|dir| std::cmp::Reverse(generation_recency(dir)));
    generations.insert(0, current.to_path_buf());

    let current_confirmed = Record::read(current).is_some_and(|record| record.confirmed);
    let mut repainted = Repainted::default();
    let mut keep: HashSet<&Path> = HashSet::from([current]);
    // Each with the connected screens that may show it.
    let mut unconfirmed: Vec<(&Path, Vec<&String>)> = Vec::new();
    let mut removable: Vec<&Path> = Vec::new();
    let (mut newest, mut absent) = (0, 0);
    for dir in &generations {
        // Nothing can show a generation that holds no image.
        if generation_modified(dir).is_none() {
            removable.push(dir);
            continue;
        }
        let record = Record::read(dir);
        let failed = record.as_ref().is_some_and(|record| !record.confirmed);
        if failed || current_confirmed {
            removable.push(dir);
        }
        if !failed {
            newest += 1;
            if newest <= kept {
                keep.insert(dir);
            }
        }

        let Some(Record { painted, .. }) = record else {
            // Every record has been seen by now, since they all rank higher.
            let showing: Vec<&String> = connected
                .iter()
                .filter(|screen| !repainted.screens.contains(*screen))
                .collect();
            if !showing.is_empty() {
                unconfirmed.push((dir, showing));
            }
            continue;
        };
        let shown = repainted.any_may_show(&painted);
        let showing: Vec<&String> = connected
            .iter()
            .filter(|screen| repainted.may_show(screen, &painted))
            .collect();
        if failed {
            if shown && dir != current {
                unconfirmed.push((dir, showing));
            }
            continue;
        }
        if !showing.is_empty() {
            keep.insert(dir);
        } else if shown {
            absent += 1;
            if absent <= ABSENT_KEPT {
                keep.insert(dir);
            }
        }
        repainted.add(painted);
    }

    let mut keep_ends = |of: &dyn Fn(&[&String]) -> bool| {
        let dirs: Vec<&Path> = unconfirmed
            .iter()
            .filter(|(_, showing)| of(showing))
            .map(|(dir, _)| *dir)
            .collect();
        let oldest = dirs.len().saturating_sub(UNCONFIRMED_KEPT);
        keep.extend(dirs.iter().take(UNCONFIRMED_KEPT));
        keep.extend(dirs.iter().skip(oldest));
    };
    for screen in connected {
        keep_ends(&|showing| showing.contains(&screen));
    }
    keep_ends(&|showing| showing.is_empty());

    for generation in removable {
        if keep.contains(generation) {
            continue;
        }
        match std::fs::remove_dir_all(generation) {
            Ok(()) => debug!(path = %generation.display(), "swept an old wallpaper generation"),
            Err(e) => {
                debug!(path = %generation.display(), error = %e, "could not sweep an old wallpaper generation");
            }
        }
    }

    // The files of versions before generations existed count as one more
    // generation, older than all others and on any screen.
    let every_screen_repainted = connected
        .iter()
        .all(|screen| repainted.screens.contains(screen));
    if current_confirmed && every_screen_repainted && newest > 1 {
        sweep_legacy_files(root);
    }
}

/// Remove the flat wallpaper files earlier versions wrote straight into the
/// wallpaper directory.
///
/// The two-slot scheme's `wallpaper-<slot>-*.png` and the single-image era's
/// `wallpaper-1.png` and `wallpaper-2.png`, each a full-resolution PNG nothing
/// will ever name again now that a publish writes into a generation directory.
///
/// Called only once every connected screen shows a generation, since one of
/// these may be the wallpaper a screen is still showing until then; see
/// [`sweep_generations`].
fn sweep_legacy_files(root: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for path in entries.flatten().map(|entry| entry.path()) {
        let named_like_a_slot = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("wallpaper-"));
        let is_png = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("png"));
        if path.is_file() && named_like_a_slot && is_png {
            let _ = std::fs::remove_file(&path);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::{Mutex, MutexGuard};

    use super::*;

    /// Serializes every test that publishes, because the publish record in
    /// [`PUBLISHED`] is process-global and two publishes at once would each see
    /// the other's generation.
    static SERIAL: Mutex<()> = Mutex::new(());

    /// A disposable wallpaper directory that lasts one test.
    ///
    /// Holding it redirects [`wallpaper_dir`] at a fresh temporary directory and
    /// clears the process-global publish record, so a test publishes in isolation
    /// and never touches the developer's real wallpaper. Dropping it clears the
    /// redirect and the record and removes the directory. The lock it holds is
    /// what serializes the publishing tests.
    pub(crate) struct Scratch {
        _serial: MutexGuard<'static, ()>,
        _guard: crate::user_state::ScratchGuard,
        dir: crate::test_support::ScratchDir,
    }

    impl Scratch {
        pub(crate) fn new(name: &str) -> Self {
            let serial = SERIAL
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let dir = crate::test_support::ScratchDir::new(&format!("wallpaper_{name}"));
            let guard = crate::user_state::scratch_for_this_thread(dir.path());
            reset_published();
            Self {
                _serial: serial,
                _guard: guard,
                dir,
            }
        }

        pub(crate) fn dir(&self) -> &Path {
            self.dir.path()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            reset_published();
        }
    }

    /// Forget any in-process publish, so a test starts where a fresh process would.
    pub(crate) fn reset_published() {
        *PUBLISHED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    /// The isolation itself: while a test holds a [`Scratch`], a publish resolves
    /// to that scratch directory and never to the live data directory. This is
    /// the guard that keeps a forgetful future test off the developer's desktop.
    #[test]
    fn a_publish_under_test_stays_out_of_the_real_data_directory() {
        let scratch = Scratch::new("isolation_guard");
        let resolved = wallpaper_dir().expect("the scratch directory resolves");
        assert!(
            resolved.starts_with(scratch.dir()),
            "a publish under test resolved to {resolved:?}, outside the scratch {:?}",
            scratch.dir()
        );
        let mut publication = begin_publication().expect("a generation to publish into");
        let path = publication
            .write("0", &[255u8, 0, 0, 255], 1, 1)
            .expect("write a pixel");
        assert!(
            path.starts_with(scratch.dir()),
            "a written wallpaper {path:?} escaped the scratch {:?}",
            scratch.dir()
        );
    }

    #[test]
    #[should_panic(expected = "has not claimed user state")]
    fn resolving_the_wallpaper_directory_without_a_scratch_refuses() {
        let _ = wallpaper_dir();
    }

    /// A tiny RGBA image whose one pixel carries `channels`, so a decode reads
    /// back something recognizable.
    pub(crate) fn pixels(width: u32, height: u32, channels: [u8; 4]) -> Vec<u8> {
        (0..width * height).flat_map(|_| channels).collect()
    }

    #[test]
    fn each_publish_gets_its_own_generation_directory() {
        let scratch = Scratch::new("generation_names");
        let first = begin_publication().expect("a generation");
        let second = begin_publication().expect("another generation");
        assert_ne!(first.dir, second.dir, "two publishes shared a directory");
        for dir in [&first.dir, &second.dir] {
            assert!(
                dir.starts_with(scratch.dir()),
                "{dir:?} escaped the scratch"
            );
            assert!(
                is_generation_dir(dir),
                "{dir:?} is not a generation directory"
            );
        }
    }

    /// The Arc dedupe is the whole reason two screens of one size cost one
    /// render, and it now lives in one place for both platforms, so this is
    /// where it is pinned: a shared frame is one file, a screen with no picture
    /// keeps its position, and the anchor is named.
    #[test]
    #[cfg(any(windows, target_os = "linux"))]
    fn screens_showing_the_same_picture_are_written_once_and_keep_their_places() {
        use std::sync::Arc;

        use crate::display::Monitor;
        use crate::display::layout::DisplayMode;
        use crate::engine::wallpaper_sink::{Frame, JobImages, WallpaperJob};

        let _scratch = Scratch::new("write_job");
        let screen = |id: &str, x: i32| Monitor {
            id: id.to_owned(),
            label: id.to_owned(),
            x,
            y: 0,
            width: 2,
            height: 2,
            primary: x == 0,
        };
        let shared = Arc::new(Frame::new(pixels(2, 2, [1, 2, 3, 255]), 2, 2));
        let job = WallpaperJob {
            mode: DisplayMode::EveryScreen,
            monitors: vec![screen("A", 0), screen("B", 2), screen("C", 4)],
            anchor: 1,
            images: JobImages::PerMonitor(vec![
                Some(Arc::clone(&shared)),
                Some(Arc::clone(&shared)),
                None,
            ]),
        };

        let mut publication = begin_publication().expect("a generation");
        let written = publication.write_job(&job).expect("write the images");

        assert_eq!(written.paths.len(), 3, "one answer per screen");
        assert_eq!(
            written.paths[0], written.paths[1],
            "one encode for the frame both screens share"
        );
        assert_eq!(
            written.paths[2], None,
            "the unpainted screen keeps its place"
        );
        assert_eq!(
            written.anchor, written.paths[1],
            "the anchor's own file, not the first written"
        );
        assert_eq!(
            publication.files.len(),
            1,
            "one file on disk, not one per screen"
        );
    }

    #[test]
    fn a_written_wallpaper_is_whole_and_leaves_no_temporary() {
        let _scratch = Scratch::new("atomic_write");
        let mut publication = begin_publication().expect("a generation");
        let path = publication
            .write("0", &pixels(4, 4, [255, 0, 0, 255]), 4, 4)
            .expect("write the image");

        let decoded = image::open(&path).expect("the destination decodes as a whole PNG");
        assert_eq!((decoded.width(), decoded.height()), (4, 4));

        let leftovers: Vec<_> = generation_temporaries(&publication.dir);
        assert!(
            leftovers.is_empty(),
            "a finished write left a temporary behind: {leftovers:?}"
        );
    }

    #[test]
    fn a_write_that_cannot_be_placed_leaves_no_temporary_or_partial_file() {
        let _scratch = Scratch::new("failed_write");
        let mut publication = begin_publication().expect("a generation");
        // A directory where the finished PNG would go: the encode into the
        // temporary succeeds, and the rename onto this fails.
        let destination = publication.dir.join("0.png");
        std::fs::create_dir(&destination).expect("stand a directory in the way");

        let error = publication
            .write("0", &pixels(4, 4, [255, 0, 0, 255]), 4, 4)
            .expect_err("the rename onto a directory fails");
        assert_ne!(error, "");

        assert!(
            destination.is_dir(),
            "the destination was clobbered instead of left as it was"
        );
        let leftovers = generation_temporaries(&publication.dir);
        assert!(
            leftovers.is_empty(),
            "a failed write left a temporary behind: {leftovers:?}"
        );
    }

    #[test]
    fn no_path_is_ever_reused_across_publishes() {
        let _scratch = Scratch::new("no_reuse");
        let publish = |suffixes: &[&str]| -> Vec<PathBuf> {
            let mut publication = begin_publication().expect("a generation");
            for suffix in suffixes {
                publication
                    .write(suffix, &pixels(2, 2, [0, 0, 255, 255]), 2, 2)
                    .expect("write an image");
            }
            let files = publication.files.clone();
            publication
                .commit(Vec::new(), Painted::default())
                .expect("the record")
                .confirm();
            files
        };

        let first = publish(&["0", "1", "canvas"]);
        let second = publish(&["0"]);
        let third = publish(&["0", "1"]);

        for (earlier, later) in [(&first, &second), (&second, &third), (&first, &third)] {
            for path in later {
                assert!(
                    !earlier.contains(path),
                    "{} was handed out by an earlier publish too",
                    path.display()
                );
            }
        }
    }

    /// The depth holds whatever the screens show, counts the publish in flight,
    /// and never costs that one its place.
    #[test]
    fn the_sweep_keeps_exactly_the_depth_it_is_given() {
        let scratch = Scratch::new("sweep_depth");
        let connected = ["only".to_owned()];
        // Recorded by hand, so the sweep under test is the only one that runs.
        let make = |count: usize| -> Vec<PathBuf> {
            (0..count)
                .map(|_| {
                    let mut publication = begin_publication().expect("a generation");
                    publication
                        .write("0", &pixels(1, 1, [0, 0, 255, 255]), 1, 1)
                        .expect("write an image");
                    publication.committed = true;
                    Record {
                        sequence: Record::next_sequence(scratch.dir()),
                        confirmed: true,
                        painted: Painted::only(connected.to_vec()),
                    }
                    .write(&publication.dir)
                    .expect("the record");
                    publication.dir.clone()
                })
                .collect()
        };
        let standing =
            |dirs: &[PathBuf]| -> Vec<bool> { dirs.iter().map(|dir| dir.exists()).collect() };

        let deep = make(6);
        sweep_generations(scratch.dir(), &deep[5], &connected, 4);
        assert_eq!(standing(&deep), [false, false, true, true, true, true]);

        let shallow = make(3);
        sweep_generations(scratch.dir(), &shallow[2], &connected, 2);
        assert_eq!(standing(&shallow), [false, true, true]);
        assert_eq!(standing(&deep), [false; 6]);

        // A clock set back dates the publish in flight before the others.
        let dated = make(3);
        sweep_generations(scratch.dir(), &dated[0], &connected, 2);
        assert_eq!(standing(&dated), [true, false, true]);
    }

    #[test]
    fn a_publish_that_cannot_be_recorded_fails_and_leaves_nothing_behind() {
        let scratch = Scratch::new("unrecorded");
        let shown = publish(&["only"], &["only"], Setter::Took);
        let mut publication = begin_publication().expect("a generation");
        publication
            .write("0", &pixels(1, 1, [0, 0, 255, 255]), 1, 1)
            .expect("write an image");
        std::fs::create_dir(publication.dir.join(RECORD_NAME)).expect("stand in the way");
        let refused = publication.commit(vec!["only".to_owned()], Painted::default());
        assert!(refused.is_err());
        assert_eq!(generation_dirs(scratch.dir()), [shown.as_path()]);
        assert_eq!(published_wallpaper_files().unwrap(), [shown.join("0.png")]);
    }

    #[test]
    fn a_publish_that_is_never_committed_leaves_nothing_behind() {
        let scratch = Scratch::new("uncommitted");
        let mut publication = begin_publication().expect("a generation");
        publication
            .write("0", &pixels(1, 1, [0, 0, 255, 255]), 1, 1)
            .expect("write an image");
        drop(publication);
        assert_eq!(count(&scratch), 0);
    }

    #[test]
    fn the_sweep_keeps_this_platforms_generations_and_clears_the_legacy_files() {
        let scratch = Scratch::new("sweep");
        let root = scratch.dir().to_path_buf();

        // A slot-era layout and a single-image name, which nothing names any more.
        for legacy in [
            "wallpaper-1-0.png",
            "wallpaper-2-canvas.png",
            "wallpaper-1.png",
        ] {
            std::fs::write(root.join(legacy), b"not really a png").unwrap();
        }

        // One more than the platform keeps, so exactly one is swept whatever
        // the depth is.
        let generations: Vec<PathBuf> = (0..=GENERATIONS_KEPT)
            .map(|_| publish(&["only"], &["only"], Setter::Took))
            .collect();

        assert!(
            !generations[0].exists(),
            "the oldest generation was not swept"
        );
        for kept in &generations[1..] {
            assert!(
                kept.exists(),
                "{} is inside the {GENERATIONS_KEPT} this platform keeps",
                kept.display()
            );
        }

        for legacy in [
            "wallpaper-1-0.png",
            "wallpaper-2-canvas.png",
            "wallpaper-1.png",
        ] {
            assert!(
                !root.join(legacy).exists(),
                "{legacy} survived a publish, and each is as large as a screen"
            );
        }
    }

    #[test]
    fn the_first_publish_keeps_the_legacy_files_the_desktop_may_still_show() {
        let scratch = Scratch::new("legacy_first_publish");
        let root = scratch.dir().to_path_buf();
        let legacy = ["wallpaper-1-0.png", "wallpaper-2-0.png"];
        for name in legacy {
            std::fs::write(root.join(name), b"not really a png").unwrap();
        }

        publish(&["only"], &["only"], Setter::Took);
        for name in legacy {
            assert!(
                root.join(name).exists(),
                "{name} was swept while the desktop may still be showing it"
            );
        }

        publish(&["only"], &["only"], Setter::Took);
        for name in legacy {
            assert!(
                !root.join(name).exists(),
                "{name} survived the publish after a generation was set"
            );
        }
    }

    /// Whether the setter of a publish took its files.
    #[derive(Clone, Copy, PartialEq)]
    enum Setter {
        Took,
        Failed,
    }

    /// One publish on a session of `connected` screens that gives one picture
    /// to all of `painted`, and the generation it wrote.
    fn publish(connected: &[&str], painted: &[&str], setter: Setter) -> PathBuf {
        let ids = |screens: &[&str]| screens.iter().map(|&id| id.to_owned()).collect();
        let mut publication = begin_publication().expect("a generation");
        publication
            .write("0", &pixels(2, 2, [0, 0, 255, 255]), 2, 2)
            .expect("write an image");
        let handover = publication
            .commit(ids(connected), Painted::only(ids(painted)))
            .expect("the record");
        let dir = handover.dir.clone();
        if setter == Setter::Took {
            handover.confirm();
        }
        dir
    }

    /// How many generations are on disk.
    pub(crate) fn count(scratch: &Scratch) -> usize {
        generation_dirs(scratch.dir()).len()
    }

    #[test]
    fn a_screen_left_alone_keeps_the_generation_it_still_references() {
        for restarting in [false, true] {
            let scratch = Scratch::new("one_screen_kept");
            let both = ["left", "right"];
            let every = publish(&both, &both, Setter::Took);
            for round in 1..=GENERATIONS_KEPT + 3 {
                if restarting {
                    reset_published();
                }
                publish(&both, &["left"], Setter::Took);
                assert!(
                    every.exists(),
                    "one-screen publish {round} swept the file the other screen \
                     still shows (restarting: {restarting})"
                );
                assert!(count(&scratch) <= GENERATIONS_KEPT + 1);
            }

            for _ in 0..GENERATIONS_KEPT {
                publish(&both, &both, Setter::Took);
            }
            assert!(!every.exists(), "no screen shows the old layout any more");
            assert_eq!(count(&scratch), GENERATIONS_KEPT);
        }
    }

    #[test]
    fn failed_setters_leave_the_generation_the_desktop_shows() {
        let scratch = Scratch::new("setter_failed");
        let both = ["left", "right"];
        let shown = publish(&both, &both, Setter::Took);
        for round in 1..=10 {
            let failed = publish(&both, &both, Setter::Failed);
            assert!(shown.exists(), "failure {round} swept what is on screen");
            assert!(failed.exists(), "the setter may have got part of the way");
            assert!(
                count(&scratch) <= 2 + 2 * UNCONFIRMED_KEPT,
                "failure {round}"
            );
        }

        publish(&both, &both, Setter::Took);
        assert!(count(&scratch) <= GENERATIONS_KEPT);
        assert!(shown.exists(), "the generation shown until just now");
    }

    /// A setter that failed may have painted a screen first, so what it wrote
    /// outlives the publishes that leave that screen alone.
    #[test]
    fn a_failed_publish_is_kept_until_its_screens_are_painted_again() {
        let _scratch = Scratch::new("setter_failed_part_way");
        let both = ["left", "right"];
        publish(&both, &both, Setter::Took);
        let partial = publish(&both, &both, Setter::Failed);
        for _ in 0..=GENERATIONS_KEPT {
            publish(&both, &["left"], Setter::Took);
            assert!(partial.exists());
        }
        publish(&both, &["right"], Setter::Took);
        assert!(!partial.exists());
    }

    /// Failures that only another screen can still show do not cost a screen the
    /// file a failed setter gave it, and neither does the publish in flight.
    #[test]
    fn older_failures_do_not_push_out_the_one_a_screen_shows() {
        let _scratch = Scratch::new("failures_apart");
        let ids = |screens: &[&str]| screens.iter().map(|&id| id.to_owned()).collect();
        let run = |connected: &[&str], painted: Painted, setter: Setter| -> PathBuf {
            let mut publication = begin_publication().expect("a generation");
            let path = publication
                .write("0", &pixels(1, 1, [0, 0, 255, 255]), 1, 1)
                .expect("write an image");
            let handover = publication
                .commit(ids(connected), painted)
                .expect("the record");
            if setter == Setter::Took {
                handover.confirm();
            }
            path
        };
        let docked = ["laptop", "desk"];
        let all = |connected: &[&str]| Painted::every(ids(connected), "one image");
        run(&docked, all(&docked), Setter::Took);
        run(&docked, all(&docked), Setter::Failed);
        run(&docked, all(&docked), Setter::Failed);
        run(&["laptop"], all(&["laptop"]), Setter::Took);
        let shown = run(&["laptop"], all(&["laptop"]), Setter::Failed);
        for _ in 1..2 * UNCONFIRMED_KEPT {
            run(&["laptop"], all(&["laptop"]), Setter::Failed);
        }

        let desk_alone = Painted {
            screens: ids(&["desk"]),
            elsewhere: Some(Elsewhere {
                setter: "one image".to_owned(),
                left_alone: ids(&["laptop"]),
            }),
        };
        run(&docked, desk_alone, Setter::Took);
        assert!(shown.exists(), "the laptop still shows it");
    }

    /// Generations an older version left carry no record of their screens.
    #[test]
    fn a_generation_without_a_record_is_kept_until_every_screen_is_repainted() {
        let _scratch = Scratch::new("no_record");
        let both = ["left", "right"];
        let unrecorded = [
            publish(&both, &both, Setter::Took),
            publish(&both, &["left"], Setter::Took),
        ];
        for dir in &unrecorded {
            std::fs::remove_file(dir.join(RECORD_NAME)).expect("the record");
        }
        reset_published();

        for _ in 0..=GENERATIONS_KEPT {
            publish(&both, &["left"], Setter::Took);
            assert!(unrecorded.iter().all(|dir| dir.exists()));
        }
        for _ in 0..GENERATIONS_KEPT {
            publish(&both, &["right"], Setter::Took);
        }
        assert!(!unrecorded.iter().any(|dir| dir.exists()));
    }

    /// A screen that is not connected comes back to the path it was given, and
    /// screens that never come back do not add up.
    #[test]
    fn a_disconnected_screen_keeps_its_file_within_a_bound() {
        let scratch = Scratch::new("disconnected");
        let docked = publish(&["laptop", "desk"], &["laptop", "desk"], Setter::Took);
        for _ in 0..=GENERATIONS_KEPT {
            publish(&["laptop"], &["laptop"], Setter::Took);
        }
        assert!(docked.exists());

        for visit in 0..ABSENT_KEPT + GENERATIONS_KEPT + 2 {
            let projector = format!("projector-{visit}");
            publish(&["laptop", &projector], &[&projector], Setter::Took);
        }
        publish(&["laptop"], &["laptop"], Setter::Took);
        assert!(count(&scratch) <= GENERATIONS_KEPT + ABSENT_KEPT);
        assert!(!docked.exists());
    }

    #[test]
    fn a_legacy_file_stays_while_a_screen_was_never_given_a_generation() {
        let scratch = Scratch::new("legacy_one_screen");
        let legacy = scratch.dir().join("wallpaper-1-1.png");
        std::fs::write(&legacy, b"not really a png").unwrap();
        let both = ["left", "right"];
        publish(&both, &both, Setter::Failed);
        for _ in 0..3 {
            publish(&both, &["left"], Setter::Took);
            assert!(legacy.exists(), "the right screen may still show it");
        }
        publish(&both, &["right"], Setter::Took);
        assert!(!legacy.exists());
    }

    #[test]
    fn the_read_back_names_the_newest_generation_across_a_restart() {
        let _scratch = Scratch::new("read_back");

        let mut first = begin_publication().expect("a generation");
        first
            .write("0", &pixels(2, 2, [255, 0, 0, 255]), 2, 2)
            .unwrap();
        first
            .commit(Vec::new(), Painted::default())
            .expect("the record")
            .confirm();

        let mut second = begin_publication().expect("a generation");
        let newest = second
            .write("0", &pixels(2, 2, [0, 0, 255, 255]), 2, 2)
            .expect("the newest file");
        let newest_dir = second.dir.clone();
        second
            .commit(Vec::new(), Painted::default())
            .expect("the record")
            .confirm();

        // The in-process record still names what was just written.
        assert_eq!(published_wallpaper_files().unwrap(), vec![newest.clone()]);

        // As a fresh process would, with the record gone.
        reset_published();
        let read_back = published_wallpaper_files().unwrap();
        assert_eq!(
            read_back,
            vec![newest],
            "the read-back is not the newest generation"
        );
        assert!(read_back.iter().all(|path| path.starts_with(&newest_dir)));

        // And the next publish is a directory the read-back did not name.
        let next = begin_publication().expect("a generation");
        assert_ne!(
            next.dir, newest_dir,
            "a fresh publish reused the newest path"
        );
    }

    /// What each screen shows after any sequence of setters, layouts, failures
    /// and restarts is on disk, and what is on disk is bounded.
    ///
    /// Three setters share the desktop, as on Windows: one that addresses each
    /// screen, and two that take one image, of which one reaches screens that
    /// are unplugged and the other does not.
    #[test]
    fn no_sequence_of_publishes_costs_a_screen_its_file() {
        const SCREENS: [&str; 3] = ["a", "b", "c"];
        for seed in 0..3u64 {
            let scratch = Scratch::new("model");
            let mut shows: HashMap<&str, PathBuf> = HashMap::new();
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) + 1;
            let mut draw = |below: u64| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state % below
            };
            let mut connected = SCREENS.to_vec();
            let mut log = Vec::new();
            // Failures in a row, and those since each screen was last painted
            // for certain. Past the cap the sweep promises a screen nothing, and
            // screens that are gone share one cap.
            let mut streak = 0;
            let mut failures: HashMap<&str, usize> = HashMap::new();
            for _ in 0..40 {
                if draw(3) == 0 {
                    connected = SCREENS.into_iter().filter(|_| draw(2) == 0).collect();
                    if connected.is_empty() {
                        connected.push(SCREENS[0]);
                    }
                }
                if draw(4) == 0 {
                    reset_published();
                }
                let ids = |screens: &[&str]| screens.iter().map(|&id| id.to_owned()).collect();
                let setter = draw(4);
                let given = if setter == 0 {
                    vec![connected[0]]
                } else {
                    connected.clone()
                };
                let painted = match setter {
                    0 | 1 => Painted::only(ids(&given)),
                    2 => Painted::every(ids(&given), "reaches everything"),
                    _ => Painted::every(ids(&given), "reaches the connected"),
                };
                let mut publication = begin_publication().expect("a generation");
                let path = publication
                    .write("0", &pixels(1, 1, [0, 0, 255, 255]), 1, 1)
                    .expect("write an image");
                let handover = publication
                    .commit(ids(&connected), painted)
                    .expect("the record");
                let reached = if setter == 2 {
                    SCREENS.to_vec()
                } else {
                    given.clone()
                };
                let failed = streak < 2 && draw(3) == 0;
                let hit: Vec<&str> = reached
                    .into_iter()
                    .filter(|_| !failed || draw(2) == 0)
                    .collect();
                log.push((connected.clone(), setter, failed, hit.clone()));
                shows.extend(hit.into_iter().map(|screen| (screen, path.clone())));
                if failed {
                    streak += 1;
                    for screen in SCREENS {
                        *failures.entry(screen).or_default() += 1;
                    }
                } else {
                    streak = 0;
                    for screen in given {
                        failures.remove(screen);
                    }
                    handover.confirm();
                }
                let past = |screen: &str| {
                    failures
                        .get(screen)
                        .is_some_and(|&n| n > 2 * UNCONFIRMED_KEPT)
                };
                let gone_past = SCREENS
                    .iter()
                    .any(|screen| !connected.contains(screen) && past(screen));
                shows.retain(|screen, _| {
                    !past(screen) && (connected.contains(screen) || !gone_past)
                });
                for (screen, image) in &shows {
                    assert!(
                        image.exists(),
                        "seed {seed}: {screen} lost its file: {log:?}"
                    );
                }
                // A connected screen shows its own latest, or one of either
                // setter whose reach is not known.
                let bound = GENERATIONS_KEPT + 3 * SCREENS.len() + ABSENT_KEPT;
                let unconfirmed = 2 * UNCONFIRMED_KEPT * (SCREENS.len() + 1) + 1;
                assert!(count(&scratch) <= bound + unconfirmed);
            }
        }
    }

    /// A clock that was ahead when an earlier generation was written, and set
    /// right since, changes neither what is swept nor what is read back.
    #[test]
    fn a_generation_dated_in_the_future_does_not_outrank_later_ones() {
        let scratch = Scratch::new("clock_ahead");
        let both = ["left", "right"];
        let ahead = publish(&both, &both, Setter::Took);
        std::fs::File::options()
            .write(true)
            .open(ahead.join("0.png"))
            .and_then(|file| {
                file.set_modified(
                    std::time::SystemTime::now() + std::time::Duration::from_hours(48),
                )
            })
            .expect("date the image");
        reset_published();

        for _ in 0..GENERATIONS_KEPT {
            publish(&both, &both, Setter::Took);
        }
        let shown = publish(&both, &both, Setter::Took);
        reset_published();
        assert_eq!(published_wallpaper_files().unwrap(), [shown.join("0.png")]);
        assert!(!ahead.exists(), "no screen shows it any more");
        for round in 0..=GENERATIONS_KEPT {
            publish(&both, &["left"], Setter::Took);
            assert!(shown.exists(), "round {round}: the right screen shows it");
        }
        assert!(count(&scratch) <= GENERATIONS_KEPT + 1);
    }

    /// The temporary files left in a generation directory, `<name>.tmp`-suffixed.
    fn generation_temporaries(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("tmp"))
            })
            .collect()
    }
}
