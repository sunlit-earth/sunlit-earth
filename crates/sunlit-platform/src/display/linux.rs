//! Linux: `xrandr --query`, and the parser for what it prints.
//!
//! xrandr rather than a windowing dependency. This crate owns no window, and
//! Slint's public `Window` API reports the window's own size and nothing about
//! the display behind it, so there is no API here to ask. Under a Wayland
//! session the answer comes through `XWayland`, whose one known distortion is
//! that display scaling can make the reported size differ from the compositor's
//! own idea of it; `docs/platforms.md` has the rest.
//!
//! The parser is separate from the process, so it is tested on every platform
//! against real xrandr output rather than only where xrandr exists.

// Compiled everywhere for those tests, and called on Linux only.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use super::{Monitor, Output};

/// Every connected output as a monitor.
pub(super) fn monitors() -> Option<Vec<Monitor>> {
    Some(outputs()?.into_iter().map(Monitor::from).collect())
}

/// Ask the display server what it has.
pub(super) fn outputs() -> Option<Vec<Output>> {
    // `DISPLAY` unset is the ordinary headless case: the `render` subcommand,
    // CI, the golden suite. Running xrandr there costs a process and a message
    // on stderr to learn what the missing variable already said.
    crate::env_override("DISPLAY")?;
    let out = std::process::Command::new("xrandr")
        .arg("--query")
        .output()
        .ok()?;
    if !out.status.success() {
        tracing::debug!(
            status = ?out.status.code(),
            "xrandr --query failed; falling back to the documented default size"
        );
        return None;
    }
    Some(parse_outputs(&String::from_utf8_lossy(&out.stdout)))
}

/// Read the connected outputs out of `xrandr --query` output.
///
/// One line per output, unindented, with `connected` as a whole word: the
/// disconnected ones say `disconnected`, which contains the same letters and is
/// why this compares tokens rather than searching the line. A connected output
/// with no mode assigned carries no geometry token and is skipped, because an
/// output nothing is displayed on is not somewhere to put a window.
pub(super) fn parse_outputs(text: &str) -> Vec<Output> {
    let mut outputs = Vec::new();
    for line in text.lines() {
        // The mode list under each output is indented; the output's own line is
        // not, and neither is the `Screen 0:` header, which has no `connected`.
        if line.starts_with(char::is_whitespace) {
            continue;
        }
        let mut tokens = line.split_whitespace();
        let Some(name) = tokens.next() else { continue };
        let mut connected = false;
        let mut primary = false;
        let mut geometry = None;
        for token in tokens {
            match token {
                "connected" => connected = true,
                "primary" => primary = true,
                other => {
                    if geometry.is_none() {
                        geometry = parse_geometry(other);
                    }
                }
            }
        }
        if let (true, Some((width, height, x, y))) = (connected, geometry) {
            outputs.push(Output {
                name: name.to_owned(),
                primary,
                width,
                height,
                x,
                y,
            });
        }
    }
    outputs
}

/// `WIDTHxHEIGHT+X+Y`, with either sign on the offsets.
///
/// Rejecting anything else matters more than it looks: the rest of an output's
/// line is free text ("normal left inverted right x axis y axis", "0mm x 0mm"),
/// and the first token that happens to parse is taken as the geometry.
fn parse_geometry(token: &str) -> Option<(u32, u32, i32, i32)> {
    let (size, offsets) = token.split_once('+')?;
    let (width, height) = size.split_once('x')?;
    let width: u32 = width.parse().ok()?;
    let height: u32 = height.parse().ok()?;
    // The remainder is `X+Y` or `X-Y`, and X itself may be negative, so the
    // split is on the separator between them rather than on the first sign.
    let (x, y) = split_offsets(offsets)?;
    (width > 0 && height > 0).then_some((width, height, x, y))
}

/// The two offsets out of what follows the first `+`.
fn split_offsets(text: &str) -> Option<(i32, i32)> {
    let at = text
        .char_indices()
        .skip(1)
        .find(|&(_, c)| c == '+' || c == '-')?
        .0;
    let x: i32 = text[..at].parse().ok()?;
    // Kept with its sign: `+0-1080` is an output above the origin.
    let y: i32 = text[at..].trim_start_matches('+').parse().ok()?;
    Some((x, y))
}
