//! The XFCE arm: xfconf properties, and the ones xfdesktop has not created yet.
//!
//! The only row that asks the session a question before it sets anything, and
//! the only one that addresses a monitor by its own name. The rest of the
//! table is in the parent module.

use super::{Invocation, Placement};

/// The XFCE backdrop property that holds an image path.
///
/// `last-image` is the one xfdesktop reads. The listing also contains
/// `image-style`, `color-style` and per-workspace colours, so the suffix is what
/// picks the right ones out.
pub(super) const XFCE_IMAGE_PROPERTY: &str = "last-image";

/// The one beside it that says how to fit the image, and the value that fills.
///
/// xfdesktop's enum, in which 0 is None and shows no image at all.
const XFCE_STYLE_PROPERTY: &str = "image-style";
const XFCE_ZOOMED: &str = "5";

/// The channel those properties live in.
pub(super) const XFCE_CHANNEL: &str = "xfce4-desktop";

/// The workspace whose backdrop the properties below belong to.
///
/// xfdesktop can give every workspace its own background, and by default does
/// not: `/backdrop/single-workspace-mode` is true out of the box and
/// `/backdrop/single-workspace-number` is 0, so workspace 0 is the one backdrop
/// the whole session shows. A session that turned that off and is sitting on
/// another workspace is the case this does not cover, and it is also a session
/// whose own listing already has the per-workspace properties, which the write
/// below covers because it writes every one of them.
const XFCE_WORKSPACE: &str = "workspace0";

/// The property xfdesktop reads for one monitor, by the monitor's own name.
///
/// This has to be built rather than only read out of the listing, and that is
/// the whole reason it exists. xfdesktop creates these lazily: a session where
/// nobody has ever changed the wallpaper has none of them, and the ones its
/// channel file does ship (`/backdrop/screen0/monitor0/...`, from a much older
/// xfdesktop) it does not read. Writing only what the listing offers is
/// therefore a set that reports success and changes nothing.
fn xfce_live_property(monitor: &str, suffix: &str) -> String {
    format!("/backdrop/screen0/monitor{monitor}/{XFCE_WORKSPACE}/{suffix}")
}

/// Everything to run to make `placement` XFCE's wallpaper, given the listing
/// `discovery` asked for.
pub(super) fn commands(placement: &Placement, discovered: &str) -> Vec<Invocation> {
    let write = |property: String, create: Option<&str>, value: String| {
        let mut args = vec![
            "-c".to_owned(),
            XFCE_CHANNEL.to_owned(),
            "-p".to_owned(),
            property,
        ];
        // `-n` creates a property and fails on one that exists, so
        // the two cases cannot share one command line.
        if let Some(kind) = create {
            args.push("-n".to_owned());
            args.push("-t".to_owned());
            args.push(kind.to_owned());
        }
        args.push("-s".to_owned());
        args.push(value);
        Invocation::new("xfconf-query", args)
    };
    // Every property of each kind that has to end up carrying a
    // value: the ones the session already has, plus the one
    // xfdesktop reads for each connected monitor, which a session
    // that has never had its wallpaper changed does not have yet.
    let plan = |suffix: &str, create_kind: &'static str| {
        // A property naming a screen this publish left alone is not
        // written at all, which is the only way to leave it alone.
        let listed: Vec<String> = xfce_properties(discovered, suffix)
            .filter(|property| {
                xfce_monitor_of(property)
                    .is_none_or(|monitor| !placement.untouched.iter().any(|name| name == monitor))
            })
            .collect();
        let missing: Vec<String> = placement
            .per_monitor
            .iter()
            .map(|(monitor, _)| xfce_live_property(monitor, suffix))
            .filter(|property| !listed.contains(property))
            .collect();
        listed
            .into_iter()
            .map(|property| (property, None))
            .chain(
                missing
                    .into_iter()
                    .map(move |property| (property, Some(create_kind))),
            )
            .collect::<Vec<_>>()
    };
    let images = plan(XFCE_IMAGE_PROPERTY, "string");
    // A set with nowhere to put the image would report a wallpaper
    // nothing is showing, so it is a refusal rather than a success.
    // Reachable only where the session lists no image property and
    // named no monitor, which is a session with no display to ask.
    if images.is_empty() {
        return Vec::new();
    }
    // The style first, so the write that makes xfdesktop repaint is
    // the one carrying the new picture.
    plan(XFCE_STYLE_PROPERTY, "int")
        .into_iter()
        .map(|(property, create)| write(property, create, XFCE_ZOOMED.to_owned()))
        .chain(images.into_iter().map(|(property, create)| {
            // A property carries the picture of the monitor it is
            // named after; one that names no monitor this session
            // has takes the single image, which is what it held
            // before there was more than one.
            let image = xfce_monitor_of(&property)
                .map_or(placement.single.as_path(), |monitor| {
                    placement.for_monitor(monitor)
                })
                .to_string_lossy()
                .into_owned();
            write(property, create, image)
        }))
        .collect()
}

/// The monitor a backdrop property is named after, where it names one.
///
/// `/backdrop/screen0/monitorDP-1/workspace0/last-image` is `DP-1`. A property
/// from a much older xfdesktop names a screen index instead
/// (`/backdrop/screen0/monitor0/...`), which matches no connected monitor and so
/// falls back to the single image, which is what it held before this.
fn xfce_monitor_of(property: &str) -> Option<&str> {
    property
        .split('/')
        .find_map(|segment| segment.strip_prefix("monitor"))
        .filter(|monitor| !monitor.is_empty())
}

/// The backdrop properties in `xfconf-query -c xfce4-desktop -l` with one suffix.
fn xfce_properties<'a>(
    listing: &'a str,
    suffix: &'a str,
) -> impl Iterator<Item = String> + use<'a> {
    listing
        .lines()
        .map(str::trim)
        .filter(move |line| line.starts_with("/backdrop/") && line.ends_with(suffix))
        .map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests;
