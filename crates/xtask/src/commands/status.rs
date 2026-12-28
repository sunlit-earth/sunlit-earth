//! `cargo xtask vm status`: what exists, what is running, and what it costs.
//!
//! Unelevated and read-only like the doctor. Plan decision 13 asks for one
//! place that answers "what is on my disk, what is running, and how do I get
//! rid of it", with the command to do so printed next to every number.

use std::fmt::Write as _;

use crate::provider::target::Image;
use crate::store::inventory::{ImageInventory, Inventory};
use crate::store::state::{RunState, StartReason};
use crate::util::{format_bytes, format_unix_utc};

/// Render the whole inventory.
pub fn render(inventory: &Inventory, now_unix: u64) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "image store: {}", inventory.root.display());
    if !inventory.root_exists {
        let _ = writeln!(
            out,
            "  (does not exist yet; `cargo xtask vm build-image <image>` creates it)"
        );
    }
    let _ = writeln!(out);

    for image in Image::ALL {
        let entry = inventory.for_image(image);
        let _ = writeln!(
            out,
            "{}",
            image_section(image, entry, now_unix, &inventory.root)
        );
    }

    if inventory.iso.is_empty() {
        let _ = writeln!(out, "installation media: none cached");
    } else {
        let _ = writeln!(
            out,
            "installation media: {} ({})",
            crate::util::count(inventory.iso.len(), "file"),
            format_bytes(inventory.iso_bytes())
        );
        for file in &inventory.iso {
            let name = file.name();
            let _ = write!(out, "  {name}  {}", format_bytes(file.bytes));
            // The directory holds one file that is not media, and `--iso`
            // deletes it with the rest. Listing it unlabeled read as a third
            // ISO; leaving it out would show two files and delete three.
            if let Some(note) = crate::store::windows_media::media_note(&name) {
                let _ = write!(out, "  ({note})");
            }
            let _ = writeln!(out);
        }
    }

    let _ = writeln!(out);
    let _ = writeln!(out, "total: {}", format_bytes(inventory.total_bytes()));
    let images: u64 = inventory
        .images
        .iter()
        .map(|t| t.image_bytes() + t.build_bytes())
        .sum();
    let runs: u64 = inventory.images.iter().map(ImageInventory::run_bytes).sum();
    let caches: u64 = inventory
        .images
        .iter()
        .map(ImageInventory::cache_bytes)
        .sum();
    let _ = writeln!(
        out,
        "  {} in golden images and media, {} in run state, {} in old build caches",
        format_bytes(images + inventory.iso_bytes()),
        format_bytes(runs),
        format_bytes(caches)
    );
    if runs > 0 {
        let _ = writeln!(
            out,
            "  `cargo xtask vm down all` frees the run state and leaves the images alone"
        );
    }
    if caches > 0 {
        let _ = writeln!(
            out,
            "  nothing reads the old build caches any more, so {} can be deleted",
            crate::store::Store::new(&inventory.root)
                .cache_root()
                .display()
        );
    }
    if images + inventory.iso_bytes() > 0 {
        let _ = writeln!(
            out,
            "  `cargo xtask vm purge all` frees everything, including the images; \
             rebuilding costs one `vm build-image` per image"
        );
    }
    out
}

fn image_section(
    image: Image,
    entry: Option<&ImageInventory>,
    now_unix: u64,
    root: &std::path::Path,
) -> String {
    let mut out = String::new();
    let Some(entry) = entry else {
        let _ = writeln!(out, "{image}: not inspected");
        return out;
    };

    let condition = entry.condition(now_unix);
    let _ = writeln!(
        out,
        "{image}: {} ({})",
        condition.label(),
        condition.detail()
    );
    let _ = writeln!(out, "  {}", entry.image().label());
    // A layer is listed under the disk it is a differencing child of, because
    // the two stand or fall together: the parent cannot be rebuilt without
    // rebuilding this, and it cannot be purged without taking this with it.
    if let Some(parent) = entry.image().parent() {
        let _ = writeln!(out, "  a layer over the {parent} image");
    }

    for file in &entry.images {
        let _ = writeln!(
            out,
            "  {}  {}  {}",
            file.name(),
            format_bytes(file.bytes),
            file.path.display()
        );
    }
    if let Some(manifest) = &entry.manifest {
        let _ = writeln!(
            out,
            "  built {} from {} with {}",
            if manifest.built_utc.is_empty() {
                format_unix_utc(manifest.built_unix)
            } else {
                manifest.built_utc.clone()
            },
            if manifest.source.is_empty() {
                "an unrecorded source"
            } else {
                &manifest.source
            },
            if manifest.builder.is_empty() {
                "an unrecorded builder"
            } else {
                &manifest.builder
            },
        );
    }
    if let Some(error) = &entry.manifest_error {
        let _ = writeln!(out, "  manifest problem: {error}");
    }

    let _ = write!(out, "{}", run_state_section(image, entry, root));

    let _ = write!(
        out,
        "  footprint: {} image, {} run state",
        format_bytes(entry.image_bytes()),
        format_bytes(entry.run_bytes())
    );
    if entry.cache_bytes() > 0 {
        let _ = write!(
            out,
            ", {} old build cache",
            format_bytes(entry.cache_bytes())
        );
    }
    let _ = writeln!(out);
    out
}

/// The half of an image's section that describes overlays and VMs.
fn run_state_section(image: Image, entry: &ImageInventory, root: &std::path::Path) -> String {
    let mut out = String::new();
    if entry.build_bytes() > 0 {
        let _ = writeln!(
            out,
            "  build leftovers: {} ({})",
            crate::util::count(entry.build_files.len(), "file"),
            format_bytes(entry.build_bytes())
        );
    }

    if entry.run_files.is_empty() {
        let _ = writeln!(out, "  no overlays or run state");
    } else {
        let _ = writeln!(
            out,
            "  run state: {} ({})",
            crate::util::count(entry.run_files.len(), "file"),
            format_bytes(entry.run_bytes())
        );
        // Named the way it sits under the run directory, not by its file name
        // alone: what is listed there is what `vm down` deletes, and a run
        // directory has subdirectories in it.
        let run_dir = crate::store::Store::new(root).run_dir(image);
        for file in &entry.run_files {
            let name = file
                .path
                .strip_prefix(&run_dir)
                .map_or_else(|_| file.name(), |rest| rest.display().to_string());
            let _ = writeln!(out, "    {name}  {}", format_bytes(file.bytes));
        }
    }

    // Listed apart from run state, because `vm down` does not take it.
    if !entry.cache_files.is_empty() {
        let _ = writeln!(
            out,
            "  build cache of an older version: {} ({}); nothing reads it any more, \
             and `cargo xtask vm purge {image}` takes it along with the image",
            crate::util::count(entry.cache_files.len(), "file"),
            format_bytes(entry.cache_bytes())
        );
        for file in &entry.cache_files {
            let _ = writeln!(out, "    {}  {}", file.name(), format_bytes(file.bytes));
        }
    }

    match (&entry.state, entry.running) {
        (Some(state), Some(true)) => {
            let _ = write!(out, "{}", running_vm(image, state));
        }
        // A stopped guest and a crashed one are both registered and not
        // running, and reading as the same thing is what would have somebody
        // clear away a build directory they meant to keep.
        (Some(state), Some(false)) if state.stopped => {
            let _ = writeln!(
                out,
                "  {} is stopped, holding its overlay and no memory",
                state.vm_name
            );
            let _ = writeln!(
                out,
                "    start:   `cargo xtask vm start {image}` resumes it with what is in it"
            );
            let _ = writeln!(
                out,
                "    down:    `cargo xtask vm down {image}` frees the overlay instead"
            );
        }
        (Some(state), Some(false)) => {
            let _ = writeln!(
                out,
                "  {} is registered but not running, left behind by {}",
                state.vm_name,
                state.reason.label()
            );
            let _ = writeln!(
                out,
                "    `cargo xtask vm down {image}` removes the leftovers"
            );
        }
        (Some(state), None) => {
            // "recorded by <label>" rather than "recorded (<label>)": the
            // labels carry a parenthesis of their own, and a line that reads
            // "recorded (an image build (vm build-image))" reads as a mistake.
            let _ = writeln!(
                out,
                "  {} is recorded by {}; liveness not checked",
                state.vm_name,
                state.reason.label()
            );
            let _ = writeln!(out, "    `cargo xtask vm down {image}` removes it");
        }
        (None, _) => {}
    }

    if let Some(error) = &entry.state_error {
        let _ = writeln!(out, "  state file problem: {error}");
    }
    out
}

fn running_vm(image: Image, state: &RunState) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "  {} is running, started {} ({})",
        state.vm_name,
        format_unix_utc(state.started_unix),
        state.reason.label()
    );
    // Named because a run's results are about whichever desktop it ran under,
    // and the flag that chose it belongs to the command that has already
    // finished by the time anybody reads this.
    if let Some(desktop) = state.desktop.as_deref() {
        let _ = writeln!(
            out,
            "    desktop session: {}",
            state
                .login()
                .map_or_else(|| desktop.to_owned(), |l| l.label().to_owned())
        );
    }
    if state.ssh_port > 0 {
        let _ = writeln!(
            out,
            "    ssh:     `cargo xtask vm ssh {image}`  ({}:{})",
            state.ssh_host, state.ssh_port
        );
    }
    // Every console, not the first: a guest booted with two screens has two of
    // them, `vm view` opens both, and a reader who is told about one would go
    // looking for the other.
    let consoles = state.consoles();
    let _ = writeln!(
        out,
        "    {}: `cargo xtask vm view {image}`{}",
        image.console_label(),
        if consoles.is_empty() {
            String::new()
        } else {
            format!("  (vnc {})", consoles.join(", "))
        }
    );
    // A build's disk is the image being installed, not a throwaway child of an
    // image, and calling it an overlay would say the opposite of what ending
    // one costs: the install is lost and starts again from the media.
    let _ = writeln!(
        out,
        "    down:    `cargo xtask vm down {image}`  ({})",
        if state.reason == StartReason::Build {
            "frees the memory and deletes the unfinished disk, so the install starts \
             over; any golden image already in the store is untouched"
        } else {
            "frees the memory and the overlay; the golden image is untouched"
        }
    );
    out
}

#[cfg(test)]
mod tests;
