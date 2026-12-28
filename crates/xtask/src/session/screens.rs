//! Placing the screens of a Linux guest that has more than one, and mapping its
//! pointer to one of them.

use std::fmt::Write as _;

use crate::provider::Provider;
use crate::store::state::RunState;

/// One connected output of a Linux guest, as `xrandr --query` prints it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    pub name: String,
    /// `1920x1080+1920+0`, or empty for a connected output with no mode
    /// assigned, which is a screen the session has not put anything on.
    pub geometry: String,
}

impl Screen {
    /// Where this screen's top left corner is, as xrandr wrote it.
    fn origin(&self) -> Option<&str> {
        let (_, offsets) = self.geometry.split_once('+')?;
        Some(offsets)
    }
}

/// The command that lays a session's outputs out in a row and prints the result.
///
/// X's own configuration leaves every connected output at the origin, which is
/// one screen shown twice rather than two screens side by side, so the session
/// has to be told. Told from here rather than from the image, because a line in
/// the image costs a rebuild and because a guest with one screen must not be
/// touched at all.
///
/// The session's environment comes from the file the guest contract writes at
/// login, which is the same file every job sources: an SSH command starts with
/// no `DISPLAY` and no X credentials of its own, and `xrandr` without those is
/// a command that fails for a reason that has nothing to do with the screens.
///
/// No `set -e`: an output that refuses its mode must not stop the ones after it,
/// and the answer to what happened is the `xrandr --query` at the end rather
/// than any exit code. `/ connected/` matches the connected outputs and not the
/// disconnected ones, whose word has no space in front of `connected`.
pub fn place_screens_command() -> String {
    format!(
        "set -a; . {root}/session.env 2>/dev/null; set +a; \
         export DISPLAY=\"${{DISPLAY:-:0}}\"; \
         prev=; \
         for out in $(xrandr --query | awk '/ connected/ {{print $1}}'); do \
         if [ -z \"$prev\" ]; then xrandr --output \"$out\" --auto --primary; \
         else xrandr --output \"$out\" --auto --right-of \"$prev\"; fi; \
         prev=\"$out\"; \
         done; \
         xrandr --query",
        root = crate::provider::GUEST_ROOT_LINUX,
    )
}

/// The marker the pointer mapping prints, followed by the output it mapped to
/// or `none`.
pub const POINTER_MARK: &str = "SUNLIT_POINTER=";

/// The command that confines the guest's tablet to one screen, and says which.
///
/// A guest with two screens has one absolute pointer for a desktop twice its
/// width, so a click lands at twice the x it was aimed at. X gives an absolute
/// device the whole screen until something maps it to one output, and this is
/// that something: the first screen becomes exact, and the others become
/// something to look at. Both halves of a per-screen pointer are missing from
/// QEMU rather than from here, which `qemu::pointer_args` records.
///
/// The device is found by name out of `xinput list` rather than by
/// `xinput list --id-only`, which prints nothing at all when two devices share a
/// name, and the mapping goes to the output xrandr calls primary.
///
/// `xinput` is not in every image: a guest without it prints `none` and the boot
/// says what that costs rather than failing, so an older image still boots and
/// still shows two screens.
pub fn map_pointer_command() -> String {
    format!(
        "set -a; . {root}/session.env 2>/dev/null; set +a; \
         export DISPLAY=\"${{DISPLAY:-:0}}\"; \
         out=$(xrandr --query | awk '/ connected primary/ {{print $1; exit}}'); \
         [ -n \"$out\" ] || out=$(xrandr --query | awk '/ connected/ {{print $1; exit}}'); \
         id=$(xinput list 2>/dev/null | \
         sed -n 's/.*QEMU Virtio Tablet.*id=\\([0-9][0-9]*\\).*/\\1/p' | head -1); \
         if [ -n \"$id\" ] && [ -n \"$out\" ] && xinput --map-to-output \"$id\" \"$out\"; then \
         echo \"{POINTER_MARK}$out\"; else echo \"{POINTER_MARK}none\"; fi",
        root = crate::provider::GUEST_ROOT_LINUX,
    )
}

/// What the mapping did, as a line to print.
pub fn pointer_report(stdout: &str) -> String {
    let mapped = stdout
        .lines()
        .find_map(|line| line.trim().strip_prefix(POINTER_MARK))
        .unwrap_or("none");
    if mapped == "none" {
        return "warning: the pointer covers the whole desktop, so a click lands \
                at twice the x it was aimed at. Mapping it to one screen needs \
                `xinput`, which this image does not carry."
            .to_owned();
    }
    format!(
        "pointer: mapped to {mapped}, so that screen's window clicks where it \
         points. The other screens are for looking at: QEMU sends every screen's \
         pointer to the same device, so their windows drive {mapped} too."
    )
}

/// The connected outputs in `xrandr --query` output, in the order it listed
/// them.
///
/// `connected` as its own word, so `disconnected` is not one of them, and the
/// geometry is the first token shaped like one, so the word `primary` between
/// the two changes nothing and the free text after it is not mistaken for more
/// of it.
pub fn parse_screens(text: &str) -> Vec<Screen> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let name = parts.next()?;
            if parts.next()? != "connected" {
                return None;
            }
            let geometry = parts.find(|token| is_geometry(token)).unwrap_or_default();
            Some(Screen {
                name: name.to_owned(),
                geometry: geometry.to_owned(),
            })
        })
        .collect()
}

/// `1920x1080+0+0`, and not the mode list's `1920x1080` or anything with words
/// in it.
fn is_geometry(token: &str) -> bool {
    let Some((size, offsets)) = token.split_once('+') else {
        return false;
    };
    let sized = size.split_once('x').is_some_and(|(w, h)| {
        !w.is_empty()
            && w.chars().all(|c| c.is_ascii_digit())
            && !h.is_empty()
            && h.chars().all(|c| c.is_ascii_digit())
    });
    sized && offsets.contains('+')
}

/// What the session has, and what is wrong with it if anything is.
///
/// A count is not evidence: two screens stacked on one origin are what X does
/// on its own, and they read as two everywhere except on the console, so the
/// origins are checked as well as the number. Neither failure ends the boot. The
/// guest is up either way and looking at it is how the reason gets found.
pub fn screen_report(screens: &[Screen], asked: u16) -> String {
    let mut report = if screens.is_empty() {
        "screens: the session reports no connected output".to_owned()
    } else {
        let listed: Vec<String> = screens
            .iter()
            .map(|screen| {
                let geometry = if screen.geometry.is_empty() {
                    "no mode"
                } else {
                    &screen.geometry
                };
                format!("{} {geometry}", screen.name)
            })
            .collect();
        format!("screens: {}", listed.join(", "))
    };
    if screens.len() < usize::from(asked) {
        let _ = write!(
            report,
            "\nwarning: {asked} screens were asked for and the session has {}. \
             The guest is up; `cargo xtask vm ssh linux \"xrandr --query\"` is \
             what it sees.",
            screens.len()
        );
        return report;
    }
    let origins: Vec<&str> = screens.iter().filter_map(Screen::origin).collect();
    let stacked = origins
        .iter()
        .enumerate()
        .any(|(index, origin)| origins[index + 1..].contains(origin));
    if stacked {
        report.push_str(
            "\nwarning: two screens share an origin, so they are one picture \
             shown twice rather than a desktop across both. Placing them again \
             by hand is `cargo xtask vm ssh linux \"xrandr --output <b> \
             --right-of <a>\"`.",
        );
    }
    report
}

/// Place the guest's screens and report what came of it.
pub(super) fn place_screens(provider: &dyn Provider, state: &RunState, asked: u16) -> String {
    let mut report = match provider.exec(state, &place_screens_command()) {
        Ok(output) => screen_report(&parse_screens(&output.stdout), asked),
        Err(e) => return format!("warning: the guest's screens could not be placed: {e}"),
    };
    // After the placement and not before: the mapping is computed from where the
    // outputs are, so a pointer mapped to a screen that then moves is mapped to
    // where that screen used to be.
    let pointer = match provider.exec(state, &map_pointer_command()) {
        Ok(output) => pointer_report(&output.stdout),
        Err(e) => format!("warning: the guest's pointer could not be mapped: {e}"),
    };
    report.push('\n');
    report.push_str(&pointer);
    report
}

#[cfg(test)]
mod tests;
