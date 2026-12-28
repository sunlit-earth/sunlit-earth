//! What the displays are, on the platforms that answer with a program rather
//! than with an API.
//!
//! Two questions need the same answer: how large to render a wallpaper, and
//! whether a saved window position is still somewhere a person can reach. On
//! Windows both come from Win32 monitor enumeration. On Linux the query is
//! `xrandr --query`, whose output is parsed here.
//!
//! xrandr rather than a windowing dependency. `sunlit-core` owns no window, and
//! Slint's public `Window` API reports the window's own size and nothing about
//! the display behind it, so there is no API here to ask. Under a Wayland
//! session the answer comes through `XWayland`, whose one known distortion is
//! that display scaling can make the reported size differ from the compositor's
//! own idea of it; `docs/platforms.md` has the rest.
//!
//! The parser is separate from the process, so it is tested on every platform
//! against real xrandr output rather than only where xrandr exists.

pub mod layout;
#[cfg(target_os = "macos")]
pub(crate) mod macos;
pub mod watch;
#[cfg(windows)]
pub(crate) mod windows;

#[cfg(windows)]
pub(crate) use windows::ensure_dpi_awareness;

/// One output, as xrandr describes a connected one with a mode assigned.
///
/// The geometry is post-rotation: xrandr reports a rotated output as the shape
/// it presents, so a portrait monitor is taller than it is wide here and nothing
/// downstream has to know about rotation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub name: String,
    /// Whether xrandr marked this one primary. At most one output is.
    pub primary: bool,
    pub width: u32,
    pub height: u32,
    /// Position in the X screen's coordinate space, which is what makes a
    /// multi-monitor bounds check possible at all.
    pub x: i32,
    pub y: i32,
}

/// Read the connected outputs out of `xrandr --query` output.
///
/// One line per output, unindented, with `connected` as a whole word: the
/// disconnected ones say `disconnected`, which contains the same letters and is
/// why this compares tokens rather than searching the line. A connected output
/// with no mode assigned carries no geometry token and is skipped, because an
/// output nothing is displayed on is not somewhere to put a window.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn parse_outputs(text: &str) -> Vec<Output> {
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
#[cfg(any(target_os = "linux", test))]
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
#[cfg(any(target_os = "linux", test))]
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

/// The output a wallpaper is sized for: the primary one, or the first there is.
///
/// Falling back to the first rather than refusing, because a single-output
/// session is not always marked primary and that is the commonest case here.
pub fn primary_of(outputs: &[Output]) -> Option<&Output> {
    outputs
        .iter()
        .find(|output| output.primary)
        .or_else(|| outputs.first())
}

/// One monitor a wallpaper can be put on.
///
/// The same shape on every platform, which is the point: everything above this
/// is a pure function over a list of these, and the only per-OS work left is
/// filling the list in and handing the finished images back out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Monitor {
    /// Stable per connector, and the key a setter needs: the xrandr output name
    /// on Linux, the display device path on Windows.
    pub id: String,
    /// What the UI shows. Never used to address anything.
    pub label: String,
    /// Virtual-desktop coordinates in physical pixels, post-rotation.
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

impl Monitor {
    /// This monitor's rectangle in the virtual desktop.
    pub fn rect(&self) -> layout::Rect {
        layout::Rect {
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
        }
    }
}

impl From<Output> for Monitor {
    /// An xrandr output is already a monitor; the connector name is both the
    /// key a setter needs and the name a person recognizes.
    fn from(output: Output) -> Self {
        Self {
            label: output.name.clone(),
            id: output.name,
            x: output.x,
            y: output.y,
            width: output.width,
            height: output.height,
            primary: output.primary,
        }
    }
}

/// Every monitor this session has, in the order the platform lists them.
///
/// Three-valued the way [`outputs`] is, and load-bearing in the same way:
/// `None` where there is no way to ask, an empty list where the query answered
/// with nothing usable, and a list otherwise.
#[cfg(target_os = "linux")]
pub fn monitors() -> Option<Vec<Monitor>> {
    Some(outputs()?.into_iter().map(Monitor::from).collect())
}

#[cfg(windows)]
pub fn monitors() -> Option<Vec<Monitor>> {
    match windows::enumerate_monitors() {
        Ok(monitors) => Some(monitors),
        Err(e) => {
            tracing::warn!(error = %e, "cannot enumerate the monitors");
            None
        }
    }
}

#[cfg(target_os = "macos")]
pub fn monitors() -> Option<Vec<Monitor>> {
    macos::monitors()
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn monitors() -> Option<Vec<Monitor>> {
    None
}

/// Ask the display server what it has.
///
/// `None` where there is no way to ask, which is every platform but Linux, and
/// an empty list where xrandr answered with no usable output, which is what a
/// headless run looks like. The two are deliberately different: a caller that
/// cannot ask keeps whatever it did before, and a caller that asked and got
/// nothing knows there is no display.
#[cfg(target_os = "linux")]
pub fn outputs() -> Option<Vec<Output>> {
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

#[cfg(target_os = "macos")]
pub fn outputs() -> Option<Vec<Output>> {
    macos::outputs()
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn outputs() -> Option<Vec<Output>> {
    None
}

#[cfg(test)]
mod tests;
