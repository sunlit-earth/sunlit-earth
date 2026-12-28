//! The image manifest: what an image was built from, and when.
//!
//! Plan decision 4. A repo-pinned image checksum is impossible, because every
//! developer builds their own image and a Windows install is not reproducible.
//! What the repo can pin is the template, so the manifest records the hash of
//! the template tree the image came from alongside the image's own checksum and
//! the build-completion time. From those three the doctor distinguishes
//! missing, corrupt, stale, and, for the Windows evaluation image, expired.

use serde::{Deserialize, Serialize};

use crate::provider::target::Image;
use crate::util;

/// Bumped when a field changes meaning rather than merely appearing.
pub const MANIFEST_VERSION: u32 = 1;

/// The Windows 11 Enterprise evaluation runs 90 days from installation.
pub const EVAL_TOTAL_DAYS: u64 = 90;

/// Warn from day 75, which leaves a fortnight to schedule a rebuild that takes
/// the better part of an hour.
pub const EVAL_WARN_DAYS: u64 = 75;

/// One file recorded in a manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageRecord {
    /// File name relative to the image directory.
    pub file: String,
    pub bytes: u64,
    /// Checksum in `crc32:xxxxxxxx` form; see `hash.rs` for why it is a CRC.
    pub checksum: String,
}

/// The image a layer was provisioned over, as it stood at the time.
///
/// A layer is a differencing child, so its parent is part of its identity and
/// must not change under it: `Hyper-V` refuses to attach a child whose parent's
/// identifier changed, and qcow2 reads garbage silently rather than refusing.
/// Recording the parent's own checksum for the exact file the layer backs onto
/// is what lets the inventory answer "is this layer still attached to the disk
/// it was built over" without reading either disk (plan decision 3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParentRecord {
    /// The parent image's slug.
    pub image: String,
    /// The backing file inside the parent's image directory, which is the disk
    /// format of whichever host built the layer.
    pub file: String,
    /// What the parent's own manifest recorded for that file. Compared against
    /// the parent's manifest rather than against the disk, so the check costs
    /// nothing and stays honest about where the number came from.
    pub checksum: String,
    /// The parent's build time, which is the instant the evaluation clock
    /// started running. A layer's own timestamp says when it was provisioned and
    /// nothing about the licence it inherited.
    #[serde(default)]
    pub built_unix: u64,
}

/// What `vm build-image` writes next to the images it produced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    #[serde(default)]
    pub format_version: u32,
    /// The image's slug. Defaulted, because manifests written when there was
    /// one image per target carry only `target`, and those two images are the
    /// ones whose slugs are the same either way.
    #[serde(default)]
    pub image: String,
    /// The operating system inside it.
    #[serde(default)]
    pub target: String,
    /// The image this one is a differencing child of, for a layer.
    #[serde(default)]
    pub parent: Option<ParentRecord>,
    /// Hash of `vm/<slug>/` at build time, from `hash::template_hash`.
    #[serde(default)]
    pub template_hash: String,
    /// Build completion, in seconds since the Unix epoch. For a base this is
    /// the number the evaluation clock is measured from: the Windows licence
    /// starts running during the build and never resets, because every run
    /// boots a throwaway overlay of a read-only image. For a layer it is when
    /// the layer was provisioned, which the template-currency check uses and
    /// the expiry check must not: the clock belongs to the installation, and
    /// that is the parent's.
    #[serde(default)]
    pub built_unix: u64,
    /// The same instant in RFC 3339, so the file is readable without tooling.
    #[serde(default)]
    pub built_utc: String,
    /// The installation media or base image the build consumed.
    #[serde(default)]
    pub source: String,
    /// What built it, for example `packer 1.11.2`.
    #[serde(default)]
    pub builder: String,
    #[serde(default)]
    pub images: Vec<ImageRecord>,
}

impl Manifest {
    /// A manifest for a build that just finished.
    pub fn new(
        image: Image,
        template_hash: String,
        built_unix: u64,
        source: String,
        builder: String,
        images: Vec<ImageRecord>,
    ) -> Self {
        Self {
            format_version: MANIFEST_VERSION,
            image: image.slug().to_owned(),
            target: image.target().slug().to_owned(),
            parent: None,
            template_hash,
            built_unix,
            built_utc: util::format_unix_utc(built_unix),
            source,
            builder,
            images,
        }
    }

    /// The same, for a layer, carrying what its parent looked like.
    pub fn with_parent(mut self, parent: ParentRecord) -> Self {
        self.parent = Some(parent);
        self
    }

    /// The image this manifest is about, if it names one this xtask knows.
    ///
    /// A manifest with no image field is one written when there was one image
    /// per target, so it can only be about that target's desktop image.
    pub fn image(&self) -> Option<Image> {
        if self.image.trim().is_empty() {
            return crate::provider::target::Target::parse(&self.target).map(Image::desktop);
        }
        Image::parse(&self.image)
    }

    /// The record for one of the parent's files, by name.
    pub fn record_for(&self, file: &str) -> Option<&ImageRecord> {
        self.images.iter().find(|r| r.file == file)
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        serde_json::from_str(text).map_err(|e| format!("malformed manifest: {e}"))
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// Whether the image was built from the template tree currently in the
    /// repo. An unreadable template tree (`None`) is not evidence of staleness.
    pub fn currency(&self, current_template_hash: Option<&str>) -> Currency {
        match current_template_hash {
            None => Currency::Unknown,
            Some(current) if current == self.template_hash => Currency::Current,
            Some(current) => Currency::Stale {
                built_from: self.template_hash.clone(),
                repo_has: current.to_owned(),
            },
        }
    }

    /// The instant this image's evaluation licence started running.
    ///
    /// A layer inherits its parent's installation and therefore its parent's
    /// clock, so it reads the timestamp it recorded for the parent rather than
    /// its own. A layer with no parent record is one whose manifest predates the
    /// field or was hand-edited, and the inventory calls that detached before
    /// anything asks this.
    pub fn eval_epoch(&self) -> u64 {
        match &self.parent {
            Some(parent) => parent.built_unix,
            None => self.built_unix,
        }
    }

    /// Where this image sits on its evaluation clock, for images that have one.
    pub fn eval_state(&self, image: Image, now_unix: u64) -> Option<EvalState> {
        image
            .has_eval_expiry()
            .then(|| eval_state(self.eval_epoch(), now_unix))
    }
}

/// Whether an image still matches the repo templates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Currency {
    Current,
    Stale {
        built_from: String,
        repo_has: String,
    },
    /// The repo templates could not be read, so the question was not asked.
    Unknown,
}

/// Where an evaluation image sits in its 90 days.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvalState {
    /// Comfortably inside the window.
    Fresh { days_used: u64, days_left: u64 },
    /// Inside the window but close enough to plan a rebuild.
    Expiring { days_used: u64, days_left: u64 },
    /// Past 90 days. Windows does not refuse to boot; it starts shutting itself
    /// down about once an hour, which shows up as flaky runs rather than as a
    /// clear failure. That is the whole reason this is checked up front.
    Expired { days_used: u64, days_over: u64 },
}

impl EvalState {
    pub fn is_expired(self) -> bool {
        matches!(self, Self::Expired { .. })
    }

    /// A one-line summary for reports.
    pub fn summary(self) -> String {
        match self {
            Self::Fresh {
                days_used,
                days_left,
            } => format!("evaluation day {days_used} of {EVAL_TOTAL_DAYS}, {days_left} left"),
            Self::Expiring {
                days_used,
                days_left,
            } => format!(
                "evaluation day {days_used} of {EVAL_TOTAL_DAYS}, only {days_left} left; \
                 rebuild with `cargo xtask vm build-image windows`"
            ),
            Self::Expired {
                days_used,
                days_over,
            } => format!(
                "evaluation expired {days_over} days ago (day {days_used} of \
                 {EVAL_TOTAL_DAYS}); the guest now shuts itself down hourly"
            ),
        }
    }
}

/// Classify an evaluation image's age.
///
/// A build timestamp in the future, which clock skew or a restored backup can
/// produce, reads as day zero rather than as a wildly expired image.
pub fn eval_state(built_unix: u64, now_unix: u64) -> EvalState {
    let days_used = util::days_between(built_unix, now_unix);
    if days_used >= EVAL_TOTAL_DAYS {
        EvalState::Expired {
            days_used,
            days_over: days_used - EVAL_TOTAL_DAYS,
        }
    } else if days_used >= EVAL_WARN_DAYS {
        EvalState::Expiring {
            days_used,
            days_left: EVAL_TOTAL_DAYS - days_used,
        }
    } else {
        EvalState::Fresh {
            days_used,
            days_left: EVAL_TOTAL_DAYS - days_used,
        }
    }
}

#[cfg(test)]
mod tests;
