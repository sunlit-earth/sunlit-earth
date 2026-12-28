//! The state file that sits next to a VM's overlay.
//!
//! Plan decision 13: everything the xtask creates has to be findable again
//! after the orchestrator that created it is gone. A crashed run, a `--keep`
//! run, and a `vm up` all leave the same small file, so `vm status` and
//! `vm down` work from a record on disk rather than by scanning the host for
//! things that might be ours.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::provider::target::{Image, ProviderKind, Target, VM_NAME_PREFIX};

pub const STATE_VERSION: u32 = 1;

/// Why a VM exists, which is what `vm status` reports and what tells a reader
/// whether something was left behind deliberately.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StartReason {
    /// A test run currently in progress.
    Run,
    /// A test run that finished and was kept with `--keep`.
    Keep,
    /// An interactive guest from `vm up`.
    Up,
    /// The guest a `vm build-image` is installing Windows into, or provisioning
    /// a layer in.
    ///
    /// It carries the same name and record as any other, so `vm status`,
    /// `vm view`, `vm ssh`, `vm down`, and the one-VM-at-a-time rule all apply
    /// to a build without new plumbing, and a build left behind by a crash is
    /// something the inventory can name rather than an orphan (amendment
    /// decision 17).
    Build,
    /// The guest a `cargo xtask dist` is building a release binary in, or
    /// verifying one in.
    Dist,
    /// The builder guest the e2e suite's own binaries are being compiled in,
    /// which is how a Linux host gets Windows binaries to stage.
    Suite,
}

impl StartReason {
    /// What to call this in a report, with its article: the labels are read
    /// inside sentences such as "left behind by ...", and a sentence that
    /// supplies the article cannot fit all four.
    pub fn label(self) -> &'static str {
        match self {
            Self::Run => "a test run",
            Self::Keep => "a run kept with --keep",
            Self::Up => "an interactive guest (vm up)",
            Self::Build => "an image build (vm build-image)",
            Self::Dist => "a release build (xtask dist)",
            Self::Suite => "a build of the e2e suite",
        }
    }

    /// What ending this guest costs beyond its own overlay, as a clause, or
    /// `None` when ending it costs nothing worth saying.
    ///
    /// Every guest the xtask boots holds nothing worth keeping, which is plan
    /// decision 14's whole lifecycle, so there is one answer here for one
    /// reason: a build holds an install of tens of minutes, and being told to
    /// end one, or ending one on the way to something else, without being told
    /// that is how an hour goes missing.
    ///
    /// It lives on the reason rather than at either call site because both the
    /// one-VM-at-a-time refusal and the teardown that is about to stop the guest
    /// have to say the same thing, and a sentence written twice is a sentence
    /// that drifts.
    ///
    /// A release build costs less than an image build and more than nothing: the
    /// compile starts again from an empty `target/`, which is tens of minutes,
    /// and no image is lost.
    pub fn cost_of_ending(self) -> Option<&'static str> {
        match self {
            Self::Build => Some(
                "ends the image build running in it and starts that install over \
                 from the media",
            ),
            Self::Dist => Some(
                "ends the release build running in it and starts that compile over \
                 from an empty target directory",
            ),
            Self::Suite => Some(
                "ends the suite build running in it and starts that compile over \
                 from an empty target directory",
            ),
            Self::Run | Self::Keep | Self::Up => None,
        }
    }
}

/// What one running or left-behind VM is, and how to reach it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunState {
    #[serde(default)]
    pub format_version: u32,
    /// The image this guest is a throwaway child of, as
    /// [`Image::slug`](crate::provider::target::Image::slug).
    ///
    /// Defaulted rather than required, because records written before there was
    /// more than one image per target carry no such field, and one of those is
    /// what `vm status` reads after an upgrade. An empty value reads as the
    /// desktop image of the recorded target, which is what those records are
    /// about: there was nothing else to boot.
    #[serde(default)]
    pub image: String,
    pub target: String,
    pub provider: String,
    pub vm_name: String,
    pub overlay: PathBuf,
    #[serde(default)]
    pub ssh_host: String,
    #[serde(default)]
    pub ssh_port: u16,
    #[serde(default)]
    pub ssh_user: String,
    /// The always-on localhost VNC address of a QEMU guest, if any.
    ///
    /// The first screen's, for a guest that has more than one: every reader that
    /// wants one console wants that one, and they all keep the field they always
    /// read. [`RunState::consoles`] is what a reader of all of them uses.
    #[serde(default)]
    pub vnc: Option<String>,
    /// Every screen's VNC address, first screen first.
    ///
    /// Empty for a single-screen guest, for a `Hyper-V` guest, and for a record
    /// written before a guest could have two, in all of which `vnc` alone is the
    /// whole answer. Filled by the provider as the machine is started, because
    /// the extra ports are picked then; the record is written again immediately
    /// afterwards, so a crashed orchestrator's guest is still reachable on all of
    /// them.
    #[serde(default)]
    pub vnc_heads: Vec<String>,
    /// How many screens this guest was asked for.
    ///
    /// `None` reads as one, which is every `Hyper-V` guest, every guest booted by
    /// something that does not know about this, and every record written before
    /// it existed. Recorded rather than passed, for the same reason `desktop` is:
    /// the choice is made by the command that boots the guest and read later by
    /// the provider, which builds the command line out of the record.
    #[serde(default)]
    pub screens: Option<u16>,
    #[serde(default)]
    pub qmp_port: Option<u16>,
    /// The QEMU process id. `Hyper-V` guests have none: the VM is owned by the
    /// hypervisor, not by a process of ours.
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub started_unix: u64,
    pub reason: StartReason,
    /// Whether this guest has been handed to a person, confirmed by the guest
    /// itself: on Windows an account with no password and Remote Desktop
    /// Services running, so `vmconnect` can open an enhanced session.
    ///
    /// Separate from the reason, because the two answer different questions and
    /// only one of them can be known in advance. The reason says why the guest
    /// exists; this says what was done to it, which is what `vm view` has to
    /// consult before telling somebody what the console will ask them for. A
    /// hand-over that failed leaves this false and the guest offering the basic
    /// session it always had.
    #[serde(default)]
    pub handed_over: bool,
    /// Which desktop this guest was booted into, as
    /// [`Desktop::flag`](crate::provider::desktop::Desktop::flag).
    ///
    /// Recorded rather than derived, and stored rather than passed, because the
    /// choice is made by the command that boots the guest and read twice
    /// afterwards by things that run later: the provider, which builds the
    /// `fw_cfg` argument from it on every start, and `vm status`, which is a
    /// separate process and has nowhere else to learn it from. `None` is a guest
    /// left on the image's own default, which is every Windows guest and every
    /// Linux one booted before this existed.
    #[serde(default)]
    pub desktop: Option<String>,
    /// Which display server that desktop runs on, as
    /// [`SessionType::flag`](crate::provider::desktop::SessionType::flag), for
    /// the same two readers. `None` is X11, which is every record written before
    /// a guest could have anything else.
    #[serde(default)]
    pub session_type: Option<String>,
    /// Whether this guest was stopped on purpose and is waiting to be resumed.
    ///
    /// A stopped guest and a crashed one both answer no to
    /// [`Provider::is_running`](crate::provider::Provider::is_running), and they
    /// want opposite treatment: this one is resumed, because its build directory
    /// is the reason it exists, and the other is cleared away. Defaulted, so a
    /// record written before builders could be stopped reads as a guest nobody
    /// stopped, which is what it is.
    #[serde(default)]
    pub stopped: bool,
}

impl RunState {
    pub fn new(
        image: Image,
        provider: ProviderKind,
        overlay: PathBuf,
        reason: StartReason,
        started_unix: u64,
    ) -> Self {
        Self {
            format_version: STATE_VERSION,
            image: image.slug().to_owned(),
            target: image.target().slug().to_owned(),
            provider: provider.name().to_owned(),
            vm_name: image.vm_name(),
            overlay,
            ssh_host: String::new(),
            ssh_port: 0,
            ssh_user: String::new(),
            vnc: None,
            vnc_heads: Vec::new(),
            screens: None,
            qmp_port: None,
            pid: None,
            started_unix,
            reason,
            handed_over: false,
            desktop: None,
            session_type: None,
            stopped: false,
        }
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        serde_json::from_str(text).map_err(|e| format!("malformed VM state file: {e}"))
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn provider_kind(&self) -> Option<ProviderKind> {
        ProviderKind::parse(&self.provider)
    }

    /// Every console this guest has, first screen first.
    ///
    /// One list from two fields, so nothing has to decide for itself which of
    /// them to believe: the full list where a guest has one, and otherwise
    /// whatever single address the record carries. Empty for a guest with no VNC
    /// console at all, which is every `Hyper-V` guest.
    pub fn consoles(&self) -> Vec<&str> {
        if !self.vnc_heads.is_empty() {
            return self.vnc_heads.iter().map(String::as_str).collect();
        }
        self.vnc.as_deref().into_iter().collect()
    }

    /// How many screens this guest was asked for, which is one unless something
    /// asked for more.
    pub fn screen_count(&self) -> u16 {
        self.screens.unwrap_or(1).max(1)
    }

    /// The session this guest was asked to log into, if the host named one.
    pub fn login(&self) -> Option<crate::provider::desktop::Login> {
        crate::provider::desktop::Login::from_record(
            self.desktop.as_deref(),
            self.session_type.as_deref(),
        )
    }

    /// The operating system this record is about, if it names one this xtask
    /// knows.
    ///
    /// `None` for a hand-edited or corrupted file. Callers that only need it to
    /// choose a sentence supply their own fallback rather than panicking on a
    /// file they were reading in order to explain something.
    pub fn target(&self) -> Option<Target> {
        Target::parse(&self.target)
    }

    /// The image this guest is a child of.
    ///
    /// A record with no image field is one written when there was one image per
    /// target, so it can only be about that target's desktop image. A record
    /// naming an image whose target disagrees with its own `target` field is
    /// rejected rather than reconciled: the two would send a teardown to two
    /// different places.
    pub fn image(&self) -> Option<Image> {
        if self.image.trim().is_empty() {
            return self.target().map(Image::desktop);
        }
        Image::parse(&self.image).filter(|image| match self.target() {
            Some(target) => image.target() == target,
            None => false,
        })
    }

    /// Whether this record describes something the xtask created.
    ///
    /// A teardown refuses to act on anything that fails this, so a
    /// hand-edited or corrupted state file cannot aim the teardown at another
    /// VM on the host.
    pub fn is_ours(&self) -> bool {
        self.vm_name.starts_with(VM_NAME_PREFIX) && self.image().is_some()
    }

    /// What ending this guest costs beyond its own overlay, as a clause, or
    /// `None` when ending it costs nothing worth saying.
    ///
    /// [`StartReason::cost_of_ending`] answers this for a guest with work in it.
    /// A stopped guest has none running, whatever it was booted for, and what it
    /// holds instead is the build directory it was kept for, so it gets that
    /// clause rather than one about a build that stopped when it did.
    pub fn cost_of_ending(&self) -> Option<&'static str> {
        if self.stopped {
            return Some(
                "throws away the build directory and crate registry it is \
                 holding, so the next build in it starts from nothing",
            );
        }
        self.reason.cost_of_ending()
    }
}

#[cfg(test)]
mod tests;
