//! What the image store currently holds.
//!
//! One model, two consumers: `vm doctor` turns it into pass/warn/fail lines and
//! `vm status` turns it into an inventory with disk footprints. Scanning is a
//! thin effectful function; everything that decides what the contents mean is
//! pure and tested against fabricated inventories.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::provider::target::Image;
use crate::store::Store;
use crate::store::manifest::{Currency, EvalState, Manifest};
use crate::store::state::RunState;

/// One file found in the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileInfo {
    pub path: PathBuf,
    pub bytes: u64,
    pub mtime_unix: u64,
}

impl FileInfo {
    pub fn new(path: impl Into<PathBuf>, bytes: u64, mtime_unix: u64) -> Self {
        Self {
            path: path.into(),
            bytes,
            mtime_unix,
        }
    }

    pub fn name(&self) -> String {
        self.path
            .file_name()
            .map_or_default(|n| n.to_string_lossy().into_owned())
    }
}

/// What a layer's parent looks like right now, filled in by the scan.
///
/// A layer is unreadable without the exact disk it was made a differencing
/// child of, so this is the other half of the comparison the layer's own
/// manifest records (plan decision 3). Both halves come from manifests rather
/// than from the disks: the question is whether the parent is still the image
/// the layer was built over, and re-reading fifteen gigabytes would not answer
/// it any better.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParentFacts {
    pub image: Image,
    /// Whether the parent has any disk in the store at all.
    pub present: bool,
    /// What the parent's manifest records for the file the layer backs onto,
    /// or `None` when the parent has no readable manifest or does not list it.
    pub checksum: Option<String>,
}

/// Everything the store holds for one image.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImageInventory {
    pub image: Option<Image>,
    /// The image's disks: `golden.qcow2`, plus `golden.vhdx` for Windows, or
    /// `layer.*` for a layer.
    pub images: Vec<FileInfo>,
    pub manifest: Option<Manifest>,
    /// Why the manifest could not be read, when there is a file but it is
    /// unusable. A manifest that is simply absent leaves both fields empty.
    pub manifest_error: Option<String>,
    /// Hash of `vm/<target>/` as the repo has it now, or `None` if the
    /// templates could not be read.
    pub template_hash: Option<String>,
    /// Size of the manifest file itself, when one is present. Small, but it is
    /// one of the things `--purge` removes and the report adds up.
    pub manifest_bytes: Option<u64>,
    /// Whatever the image builder left in its working directory.
    pub build_files: Vec<FileInfo>,
    /// Overlays, state files, and logs from runs.
    pub run_files: Vec<FileInfo>,
    /// What is left of the build cache older versions of `dist` kept. Not run
    /// state: `vm down` leaves it alone and a purge of the image takes it.
    pub cache_files: Vec<FileInfo>,
    pub state: Option<RunState>,
    pub state_error: Option<String>,
    /// Filled in by the provider layer: whether the recorded VM is alive.
    /// `None` means the question was not asked.
    pub running: Option<bool>,
    /// For a layer, what its parent looks like now. `None` for a base, and for
    /// a layer whose own manifest does not say what it was built over.
    pub parent: Option<ParentFacts>,
}

impl ImageInventory {
    pub fn image(&self) -> Image {
        self.image.unwrap_or(Image::Linux)
    }

    /// Bytes in the golden images themselves, which only `--purge` reclaims.
    pub fn image_bytes(&self) -> u64 {
        self.images.iter().map(|f| f.bytes).sum::<u64>() + self.manifest_bytes.unwrap_or(0)
    }

    /// Bytes left in the image builder's working directory, also `--purge`.
    pub fn build_bytes(&self) -> u64 {
        self.build_files.iter().map(|f| f.bytes).sum()
    }

    /// Bytes that `vm down` would reclaim for this target.
    pub fn run_bytes(&self) -> u64 {
        self.run_files.iter().map(|f| f.bytes).sum()
    }

    /// Bytes in that leftover cache, which `vm purge <image>` reclaims.
    pub fn cache_bytes(&self) -> u64 {
        self.cache_files.iter().map(|f| f.bytes).sum()
    }

    pub fn total_bytes(&self) -> u64 {
        self.image_bytes() + self.build_bytes() + self.run_bytes() + self.cache_bytes()
    }

    /// The single most important thing to say about this target's image.
    ///
    /// The order is deliberate: a missing image makes every other question
    /// moot, corruption outranks age, and an expired evaluation outranks a
    /// stale template because a rebuild fixes both while a stale image still
    /// runs.
    pub fn condition(&self, now_unix: u64) -> ImageCondition {
        if self.images.is_empty() {
            return ImageCondition::Missing;
        }
        let Some(manifest) = &self.manifest else {
            return ImageCondition::Unmanifested {
                detail: self
                    .manifest_error
                    .clone()
                    .unwrap_or_else(|| "no manifest next to the image".to_owned()),
                // Without a manifest there is no build timestamp, and without
                // that the evaluation clock cannot be read at all. For the
                // Windows image that is exactly the situation decision 5
                // exists to prevent, so it blocks a boot; the Linux image has
                // no clock, so the only thing lost is knowing it is current.
                expiry_unknown: self.image().has_eval_expiry(),
            };
        };
        if let Some(named) = manifest.image()
            && named != self.image()
        {
            return ImageCondition::Corrupt {
                detail: format!(
                    "the manifest here is the {named} image's, so the files beside it \
                     are not the ones it describes"
                ),
            };
        }
        if let Some(detail) = self.size_mismatch(manifest) {
            return ImageCondition::Corrupt { detail };
        }
        // Before the clock, because a layer whose parent moved cannot be read
        // at all and because the clock it reads is the parent's.
        if let Some(detail) = self.detachment(manifest) {
            return ImageCondition::Detached { detail };
        }
        if let Some(state) = manifest.eval_state(self.image(), now_unix)
            && state.is_expired()
        {
            return ImageCondition::Expired { state };
        }
        if let Currency::Stale {
            built_from,
            repo_has,
        } = manifest.currency(self.template_hash.as_deref())
        {
            return ImageCondition::Stale {
                built_from,
                repo_has,
            };
        }
        match manifest.eval_state(self.image(), now_unix) {
            Some(state @ EvalState::Expiring { .. }) => ImageCondition::Expiring { state },
            _ => ImageCondition::Ok,
        }
    }

    /// Whether a layer has come away from the disk it was built over.
    ///
    /// Three ways it can, and all three are the same verdict: the layer says
    /// nothing about a parent, the parent is not in the store, or the parent's
    /// manifest no longer records the checksum the layer was built against,
    /// which is what a rebuild of the base produces. `Hyper-V` would refuse the
    /// attach with a message about a broken chain and qcow2 would read garbage
    /// without refusing at all, so this has to fire first.
    fn detachment(&self, manifest: &Manifest) -> Option<String> {
        let image = self.image();
        let parent_image = image.parent()?;
        let Some(record) = &manifest.parent else {
            return Some(format!(
                "its manifest does not say which {parent_image} image it was built over"
            ));
        };
        let Some(facts) = &self.parent else {
            return Some(format!("nothing is known about the {parent_image} image"));
        };
        if !facts.present {
            return Some(format!(
                "the {parent_image} image it is a differencing child of is not in the store"
            ));
        }
        match &facts.checksum {
            None => Some(format!(
                "the {parent_image} image has no manifest entry for {}, so there is no \
                 telling whether it is the disk this layer was built over",
                record.file
            )),
            Some(current) if *current != record.checksum => Some(format!(
                "the {parent_image} image was rebuilt: {} is {current} now and this layer \
                 was built over {}",
                record.file, record.checksum
            )),
            Some(_) => None,
        }
    }

    /// Compare the manifest's record of each image against the file on disk.
    ///
    /// Size is checked on every run because it is free; the recorded checksum
    /// is only verified on demand, since re-reading tens of gigabytes to answer
    /// a question a size comparison already answers would make the doctor
    /// unusable. Truncation, the failure that actually happens when a build or
    /// a copy is interrupted, changes the size.
    fn size_mismatch(&self, manifest: &Manifest) -> Option<String> {
        for record in &manifest.images {
            let found = self.images.iter().find(|f| f.name() == record.file);
            match found {
                None => {
                    return Some(format!(
                        "{} is in the manifest but not in the image directory",
                        record.file
                    ));
                }
                Some(file) if file.bytes != record.bytes => {
                    return Some(format!(
                        "{} is {} bytes, the manifest records {}",
                        record.file, file.bytes, record.bytes
                    ));
                }
                Some(_) => {}
            }
        }
        None
    }
}

/// The one-line verdict on a target's golden image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageCondition {
    /// Nothing built yet.
    Missing,
    /// Images without a usable manifest: age and currency cannot be judged.
    Unmanifested {
        detail: String,
        /// Whether this target has an evaluation clock that can no longer be
        /// read, which is what makes an unmanifested image unusable rather
        /// than merely unlabelled.
        expiry_unknown: bool,
    },
    /// The files on disk disagree with what the build recorded.
    Corrupt {
        detail: String,
    },
    /// Past the evaluation window.
    Expired {
        state: EvalState,
    },
    /// A layer whose parent is gone or is no longer the disk it was built over.
    Detached {
        detail: String,
    },
    /// Built from templates the repo has since changed.
    Stale {
        built_from: String,
        repo_has: String,
    },
    /// Inside the evaluation window, but not by much.
    Expiring {
        state: EvalState,
    },
    Ok,
}

impl ImageCondition {
    /// A short label for report lines.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Unmanifested { .. } => "no manifest",
            Self::Corrupt { .. } => "corrupt",
            Self::Detached { .. } => "detached",
            Self::Expired { .. } => "expired",
            Self::Stale { .. } => "stale",
            Self::Expiring { .. } => "expiring",
            Self::Ok => "ok",
        }
    }

    /// The detail line that goes with the label.
    pub fn detail(&self) -> String {
        match self {
            Self::Missing => "no golden image built yet".to_owned(),
            Self::Corrupt { detail } | Self::Detached { detail } => detail.clone(),
            Self::Unmanifested {
                detail,
                expiry_unknown,
            } => {
                if *expiry_unknown {
                    format!("{detail}, so the evaluation age cannot be read")
                } else {
                    format!("{detail}, so it cannot be told whether it is current")
                }
            }
            Self::Expired { state } | Self::Expiring { state } => state.summary(),
            Self::Stale {
                built_from,
                repo_has,
            } => format!("built from template {built_from}, the repo now has {repo_has}"),
            Self::Ok => "current".to_owned(),
        }
    }

    /// Whether a VM may be started from an image in this condition without an
    /// explicit override.
    pub fn blocks_boot(&self) -> bool {
        matches!(
            self,
            Self::Missing
                | Self::Corrupt { .. }
                | Self::Detached { .. }
                | Self::Expired { .. }
                | Self::Unmanifested {
                    expiry_unknown: true,
                    ..
                }
        )
    }
}

/// The whole store.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inventory {
    pub root: PathBuf,
    pub root_exists: bool,
    pub images: Vec<ImageInventory>,
    /// Cached installation media.
    pub iso: Vec<FileInfo>,
    /// The generated key pair, if `vm setup` has run.
    pub ssh_key: Option<FileInfo>,
}

impl Inventory {
    pub fn for_image(&self, image: Image) -> Option<&ImageInventory> {
        self.images.iter().find(|entry| entry.image == Some(image))
    }

    pub fn iso_bytes(&self) -> u64 {
        self.iso.iter().map(|f| f.bytes).sum()
    }

    pub fn total_bytes(&self) -> u64 {
        self.images
            .iter()
            .map(ImageInventory::total_bytes)
            .sum::<u64>()
            + self.iso_bytes()
    }

    /// Every VM that has a state file, whether or not it is still alive.
    #[cfg(test)]
    pub fn recorded_vms(&self) -> Vec<&RunState> {
        self.images
            .iter()
            .filter_map(|entry| entry.state.as_ref())
            .collect()
    }
}

/// Read the store. Missing directories are not errors: an empty store is the
/// normal state before the first build.
pub fn scan(store: &Store) -> Inventory {
    let mut inventory = Inventory {
        root: store.root().to_path_buf(),
        root_exists: store.root().is_dir(),
        ..Inventory::default()
    };

    for image in Image::ALL {
        let mut entry = ImageInventory {
            image: Some(image),
            images: list_files(&store.image_dir(image))
                .into_iter()
                .filter(|f| f.name().starts_with(image.disk_stem()))
                .collect(),
            run_files: list_tree(&store.run_dir(image)),
            build_files: list_tree(&store.build_dir(image)),
            cache_files: list_files(&store.cache_dir(image)),
            manifest_bytes: file_info(&store.manifest(image)).map(|f| f.bytes),
            ..ImageInventory::default()
        };

        match read_optional(&store.manifest(image)) {
            Ok(Some(text)) => match Manifest::from_json(&text) {
                Ok(manifest) => entry.manifest = Some(manifest),
                Err(e) => entry.manifest_error = Some(e),
            },
            Ok(None) => {}
            Err(e) => entry.manifest_error = Some(format!("cannot read the manifest: {e}")),
        }

        match read_optional(&store.state_file(image)) {
            Ok(Some(text)) => match RunState::from_json(&text) {
                Ok(state) if state.is_ours() => entry.state = Some(state),
                Ok(state) => {
                    entry.state_error = Some(format!(
                        "the state file names '{}', which is not one of ours; ignoring it",
                        state.vm_name
                    ));
                }
                Err(e) => entry.state_error = Some(e),
            },
            Ok(None) => {}
            Err(e) => entry.state_error = Some(format!("cannot read the state file: {e}")),
        }

        entry.template_hash = crate::store::hash::read_tree(&crate::store::template_dir(image))
            .ok()
            .map(|files| crate::store::hash::template_hash(&files));

        entry.parent = parent_facts(store, image, entry.manifest.as_ref());

        inventory.images.push(entry);
    }

    inventory.iso = list_files(&store.iso_dir());
    inventory.ssh_key = file_info(&store.ssh_key());
    inventory
}

/// Read the parent side of a layer's identity check.
///
/// The file to look up comes from the layer's own manifest, because which of the
/// parent's two disk formats a layer backs onto is a property of the host that
/// built it. A layer with no manifest has nothing to compare, and the condition
/// calls that unmanifested before it asks about a parent.
fn parent_facts(store: &Store, image: Image, manifest: Option<&Manifest>) -> Option<ParentFacts> {
    let parent = image.parent()?;
    let file = manifest.and_then(|m| m.parent.as_ref()).map(|p| &p.file);
    let present = list_files(&store.image_dir(parent))
        .iter()
        .any(|f| f.name().starts_with(parent.disk_stem()));
    let checksum = file.and_then(|file| {
        let text = read_optional(&store.manifest(parent)).ok().flatten()?;
        let parent_manifest = Manifest::from_json(&text).ok()?;
        parent_manifest
            .record_for(file)
            .map(|record| record.checksum.clone())
    });
    Some(ParentFacts {
        image: parent,
        present,
        checksum,
    })
}

/// Every file directly inside `dir`, ignoring the directory not existing.
fn list_files(dir: &Path) -> Vec<FileInfo> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<FileInfo> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| file_info(&e.path()))
        .collect();
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// Every file under `dir`, recursively. Both the image builder's working
/// directory and a run directory are nested: the first arbitrarily deep, the
/// second by one level, for the job scratch and for a source archive the copy
/// into the guest did not get to. What is not counted here is what `vm status`
/// does not report and `vm down` does not delete.
fn list_tree(dir: &Path) -> Vec<FileInfo> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => out.extend(list_tree(&entry.path())),
            Ok(kind) if kind.is_file() => out.extend(file_info(&entry.path())),
            _ => {}
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

fn file_info(path: &Path) -> Option<FileInfo> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    Some(FileInfo::new(path, meta.len(), mtime))
}

/// Read a file, distinguishing "not there" from "there but unreadable".
fn read_optional(path: &Path) -> std::io::Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
pub mod fixtures;

#[cfg(test)]
mod tests;
