//! IPC control channel for external process communication.
//!
//! When enabled via `--ipc-socket <name>`, a background thread listens on a
//! local socket for single-line commands. This is a fire-and-forget protocol:
//! clients connect, send one command line, and disconnect. No response is sent.
//!
//! Commands that touch the window are dispatched via `invoke_from_event_loop`
//! to the Slint event loop thread, following the recommended Slint cross-thread
//! pattern. Commands that only read process-wide state are answered directly on
//! the listener thread.
//!
//! Supported commands:
//! - `quit` — triggers `slint::quit_event_loop()`
//! - `show-window` — makes the main window visible
//! - `hide-window` — hides the main window
//! - `export-test` — attempts a small GPU export, signals success/failure
//! - `query-memory`: reports the current process memory counters and the
//!   decoded pixel buffers and cloud downloads alive
//! - `memory-report` — prints the full memory report between two signal lines
//! - `set-wallpaper` — renders and publishes the wallpaper, signalling the
//!   outcome once the engine reports it
//! - `displays` — reports the session's monitors and the plan they come to
//! - `autostart-enable`, `autostart-disable`: write or remove the start on
//!   login entry, then answer like `autostart-status`
//! - `autostart-status`: reports the entry as `SIGNAL:autostart state=<off|on|
//!   off-by-system|unsupported> exe=<percent-encoded path>`
//! - `export-image <path> <width> <height> <png|jpeg> [level or quality]`:
//!   runs the export sheet's export without the save dialog, opening the sheet
//!   if it is closed, and answers `SIGNAL:exported path=<path>` or
//!   `SIGNAL:export_failed reason=<text>`
//! - `export-cancel`: cancels the sheet's running export
//! - `enter-full-screen`, `leave-full-screen`: switch the window as the menu
//!   does, and answer `SIGNAL:full_screen_entered` or `SIGNAL:full_screen_left`
//!   with the window's size once it has settled, or `SIGNAL:full_screen_failed`

use std::io::{BufRead, BufReader, Write};

use slint::ComponentHandle;

use crate::engine_client::EngineLink;
use interprocess::local_socket::traits::ListenerExt;
use interprocess::local_socket::{GenericNamespaced, ListenerOptions, ToNsName};
use sunlit_core::assets::cloud_source::DownloadCount;
use sunlit_core::assets::texture_loader::DecodedCount;
use sunlit_core::memory::MemorySnapshot;
use tracing::{debug, info, warn};

/// A socket that is bound and not yet being served.
///
/// Binding and serving are two steps because the name can only be taken once:
/// a name the platform refuses, or one another instance already holds, is an
/// answer the caller wants before it selects an adapter and builds every
/// texture, not after.
pub struct IpcListener {
    listener: interprocess::local_socket::Listener,
    socket_name: String,
}

/// Take the local socket `socket_name` names.
///
/// The error is a sentence for the log: an app that cannot be reached over IPC
/// still draws the globe, so the caller is expected to carry on without it.
///
/// :param `socket_name`: the name from `--ipc-socket`
/// :returns: the bound socket, or why it could not be taken
pub fn bind(socket_name: &str) -> Result<IpcListener, String> {
    let name = socket_name
        .to_ns_name::<GenericNamespaced>()
        .map_err(|e| format!("`{socket_name}` is not a usable socket name: {e}"))?;
    let listener = ListenerOptions::new()
        .name(name)
        .create_sync()
        .map_err(|e| format!("the socket `{socket_name}` could not be opened: {e}"))?;
    Ok(IpcListener {
        listener,
        socket_name: socket_name.to_owned(),
    })
}

impl IpcListener {
    /// Spawn a background thread that dispatches the commands this socket
    /// receives.
    ///
    /// Commands are dispatched directly via `invoke_from_event_loop` to the
    /// Slint event loop thread. The readiness signal is written once the
    /// accepting thread exists, rather than at the bind, so a client that waits
    /// for it finds a socket somebody is answering on.
    ///
    /// :param `window_weak`: the window the window commands reach
    /// :param engine: the engine the rest reach
    /// :returns: the listener thread, or why it could not be started
    pub fn serve(
        self,
        window_weak: slint::Weak<crate::MainWindow>,
        engine: EngineLink,
    ) -> Result<std::thread::JoinHandle<()>, String> {
        let Self {
            listener,
            socket_name,
        } = self;
        let thread = std::thread::Builder::new()
            .name("ipc-listener".into())
            .spawn(move || {
                for conn in listener.incoming() {
                    match conn {
                        Ok(stream) => {
                            let mut reader = BufReader::new(stream);
                            let mut line = String::new();
                            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                                continue;
                            }
                            let cmd = line.trim().to_owned();
                            drop(reader);
                            dispatch_command(&cmd, &window_weak, &engine);
                        }
                        Err(e) => {
                            warn!("ipc accept error: {e}");
                        }
                    }
                }
            })
            .map_err(|e| format!("the ipc listener thread could not be started: {e}"))?;

        info!("ipc listener ready on {socket_name}");
        println!("SIGNAL:ipc_listener_ready");
        Ok(thread)
    }
}

/// Parse and dispatch a single IPC command via `invoke_from_event_loop`.
#[expect(clippy::too_many_lines, reason = "one arm per command")]
fn dispatch_command(cmd: &str, window_weak: &slint::Weak<crate::MainWindow>, engine: &EngineLink) {
    match cmd {
        "quit" => {
            debug!("ipc: received quit command, dispatching to event loop");
            slint::invoke_from_event_loop(|| {
                debug!("ipc: executing quit_event_loop");
                slint::quit_event_loop().ok();
            })
            .ok();
        }
        "show-window" => {
            debug!("ipc: received show-window command");
            let ww = window_weak.clone();
            let engine = engine.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(win) = ww.upgrade() {
                    debug!("ipc: showing window");
                    crate::window_state::show(&win, &engine);
                }
                signal("window_shown");
            })
            .ok();
        }
        "hide-window" => {
            debug!("ipc: received hide-window command");
            let ww = window_weak.clone();
            let engine = engine.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(win) = ww.upgrade() {
                    debug!("ipc: hiding window");
                    crate::menu::save_geometry(&win);
                    crate::window_state::hide(&win, &engine);
                }
                signal("window_hidden");
            })
            .ok();
        }
        "export-test" => {
            debug!("ipc: received export-test command");
            // Answered on this thread: the engine owns the GPU and replies on
            // its own channel, so the probe works while the window is hidden
            // and the Slint event loop has nothing to do.
            match engine.export_pixels(64, 64) {
                Ok(_) => {
                    debug!("ipc: export-test succeeded");
                    signal("export_test_ok");
                }
                Err(e) => {
                    debug!("ipc: export-test failed: {e}");
                    signal("export_test_failed");
                }
            }
        }
        "set-wallpaper" => {
            debug!("ipc: received set-wallpaper command");
            // Fire and forget: the engine renders at the sink's native
            // resolution and publishes, then reports on its own channel. The
            // `wallpaper_set` or `wallpaper_failed` signal comes from the event
            // forwarder when that reply arrives, so a test waits for the
            // outcome rather than for this command to return.
            engine.send(sunlit_core::engine::EngineCommand::RenderWallpaperNow);
        }
        "displays" => {
            debug!("ipc: received displays command");
            report_displays();
        }
        "query-memory" => {
            debug!("ipc: received query-memory command");
            // Answered on this thread: GetProcessMemoryInfo is process-wide,
            // so the reply is correct even when the event loop is idle or busy.
            match sunlit_core::memory::snapshot() {
                Some(snap) => signal(
                    &MemorySignal::new(
                        &snap,
                        sunlit_core::assets::texture_loader::decoded_pixels(),
                        sunlit_core::assets::cloud_source::downloads(),
                    )
                    .line(),
                ),
                None => signal("memory_unavailable"),
            }
        }
        "memory-report" => {
            debug!("ipc: received memory-report command");
            // Answered on this thread for the same reason `export-test` is: the
            // engine owns the device and replies on its own channel, so the
            // report arrives whether or not the event loop has anything to do.
            //
            // A separate command from `query-memory`, whose single line is a
            // parsing contract the e2e suite depends on. This one brackets its
            // own output instead, because the report is many lines and only the
            // section names are promised.
            match engine.memory_report() {
                Ok(report) => {
                    signal("memory_report_begin");
                    print!("{report}");
                    let _ = std::io::stdout().flush();
                    signal("memory_report_end");
                }
                Err(e) => {
                    debug!("ipc: memory-report failed: {e}");
                    signal("memory_report_failed");
                }
            }
        }
        "autostart-enable" | "autostart-disable" | "autostart-status" => {
            debug!("ipc: received {cmd} command");
            report_autostart(cmd, window_weak);
        }
        "check-update" => {
            debug!("ipc: received check-update command");
            slint::invoke_from_event_loop(crate::update::check_now).ok();
        }
        "export-cancel" => {
            debug!("ipc: received export-cancel command");
            slint::invoke_from_event_loop(crate::export::cancel_from_ipc).ok();
        }
        "enter-full-screen" | "leave-full-screen" => {
            debug!("ipc: received {cmd}");
            let target = cmd == "enter-full-screen";
            let ww = window_weak.clone();
            slint::invoke_from_event_loop(move || {
                let Some(win) = ww.upgrade() else {
                    signal("full_screen_failed reason=no window");
                    return;
                };
                if target {
                    if !win.window().is_fullscreen() {
                        win.invoke_toggle_full_screen();
                    }
                } else {
                    win.invoke_leave_full_screen();
                }
                report_full_screen(ww, target, 0, None, 0);
            })
            .ok();
        }
        _ if cmd.starts_with("export-image ") => {
            debug!("ipc: received {cmd}");
            match ExportRequest::parse(&cmd["export-image ".len()..]) {
                Ok(request) => {
                    slint::invoke_from_event_loop(move || {
                        crate::export::export_from_ipc(
                            &request.path,
                            request.width,
                            request.height,
                            request.format,
                            request.value,
                        );
                    })
                    .ok();
                }
                Err(reason) => signal(&format!("export_failed reason={reason}")),
            }
        }
        "" => {}
        _ => {
            warn!("unknown ipc command: {cmd}");
        }
    }
}

/// The arguments of an `export-image` command.
#[derive(Debug, PartialEq, Eq)]
struct ExportRequest {
    path: String,
    width: u32,
    height: u32,
    format: sunlit_core::config::ExportFormat,
    /// The PNG level or the JPEG quality.
    value: u8,
}

impl ExportRequest {
    /// Read `<path> <width> <height> <png|jpeg> [value]` from the right, so
    /// the path may hold spaces.
    fn parse(arguments: &str) -> Result<Self, String> {
        use sunlit_core::config::{AppConfig, ExportFormat};
        let format_of = |word: &str| match word {
            "png" => Some(ExportFormat::Png),
            "jpeg" | "jpg" => Some(ExportFormat::Jpeg),
            _ => None,
        };
        let usage = || {
            "usage: export-image <path> <width> <height> <png|jpeg> [level or quality]".to_owned()
        };
        let arguments = arguments.trim();
        let (rest, format, value) = match arguments.rsplit_once(' ') {
            Some((rest, last)) if format_of(last).is_some() => (rest, format_of(last), None),
            Some((rest, last)) => {
                let (rest, word) = rest.trim_end().rsplit_once(' ').ok_or_else(usage)?;
                (rest, format_of(word), Some(last))
            }
            None => return Err(usage()),
        };
        let format = format.ok_or_else(usage)?;
        let mut words = rest.trim_end().rsplitn(3, ' ');
        let height = words.next().and_then(|word| word.parse().ok());
        let width = words.next().and_then(|word| word.parse().ok());
        let path = words.next().map(str::trim).filter(|path| !path.is_empty());
        let (Some(width), Some(height), Some(path)) = (width, height, path) else {
            return Err(usage());
        };
        let defaults = AppConfig::default();
        let value = match value {
            Some(word) => word.parse().map_err(|_| usage())?,
            None => match format {
                ExportFormat::Png => defaults.export_png_compression,
                ExportFormat::Jpeg => defaults.export_jpeg_quality,
            },
        };
        Ok(Self {
            path: path.to_owned(),
            width,
            height,
            format,
            value,
        })
    }
}

/// Answer the autostart commands on the listener thread, where the registry or
/// the file is as reachable as anywhere, and let the window follow.
fn report_autostart(cmd: &str, window_weak: &slint::Weak<crate::MainWindow>) {
    let state = match cmd {
        "autostart-enable" | "autostart-disable" => {
            let (state, written) = crate::autostart::set(cmd == "autostart-enable");
            if let Err(e) = written {
                warn!("ipc: {cmd} failed: {e}");
            }
            state
        }
        _ => crate::autostart::read(),
    };
    signal(&state.signal_line());
    let ww = window_weak.clone();
    slint::invoke_from_event_loop(move || {
        if let Some(win) = ww.upgrade() {
            crate::autostart::ui::show(&win, &state);
        }
    })
    .ok();
}

/// Answer the `displays` command with the session's layout on one line.
///
/// Answered on the listener thread, like `query-memory`: the monitor list is a
/// platform query rather than window state, and the mode and the anchor are
/// written to the config the moment either changes, so the file is the same plan
/// the engine is holding. One line in the shape `query-memory` established,
/// because the e2e suite parses it.
fn report_displays() {
    use sunlit_core::engine::wallpaper_sink::{SystemWallpaper, WallpaperSink};

    let config = sunlit_core::config::load_config();
    match SystemWallpaper.monitors() {
        Ok(monitors) => signal(&format!(
            "displays {}",
            crate::displays::signal_line(
                &monitors,
                config.display_mode,
                config.anchor().as_deref()
            )
        )),
        Err(e) => {
            debug!("ipc: the monitors could not be listed: {e}");
            signal("displays_unavailable");
        }
    }
}

/// The counters `query-memory` answers with.
///
/// Both halves of that contract in one place. The e2e suite reads the line back
/// through [`MemorySignal::parse`], so a field renamed here is a compile error
/// in the suite rather than a panic in a guest half an hour later. What the line
/// looks like on the wire does not change: `CLAUDE.md` calls it a parsing
/// contract and this makes it one the compiler can see.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemorySignal {
    pub rss_bytes: u64,
    pub peak_rss_bytes: u64,
    pub private_bytes: u64,
    /// Decoded pixel buffers alive in the process.
    pub decoded_frames: u64,
    /// Bytes those buffers hold.
    pub decoded_bytes: u64,
    /// Downloaded cloud images alive in the process.
    pub downloads: u64,
    /// Bytes those downloads hold.
    pub download_bytes: u64,
}

impl MemorySignal {
    /// The process counters, the decoded pixel buffers and the downloads, as
    /// one answer.
    #[must_use]
    pub fn new(snapshot: &MemorySnapshot, decoded: DecodedCount, downloads: DownloadCount) -> Self {
        Self {
            rss_bytes: snapshot.rss_bytes,
            peak_rss_bytes: snapshot.peak_rss_bytes,
            private_bytes: snapshot.private_bytes,
            decoded_frames: decoded.frames,
            decoded_bytes: decoded.bytes,
            downloads: downloads.buffers,
            download_bytes: downloads.bytes,
        }
    }

    /// The signal body, without the `SIGNAL:` prefix.
    #[must_use]
    pub fn line(&self) -> String {
        format!(
            "memory rss_bytes={} peak_rss_bytes={} private_bytes={} decoded_frames={} \
             decoded_bytes={} downloads={} download_bytes={}",
            self.rss_bytes,
            self.peak_rss_bytes,
            self.private_bytes,
            self.decoded_frames,
            self.decoded_bytes,
            self.downloads,
            self.download_bytes
        )
    }

    /// Read the counters back out of a `SIGNAL:memory ...` line.
    ///
    /// `None` where a field is missing or is not a number, which is a line this
    /// program did not write. [`MemorySignal::missing_field`] says which one.
    #[must_use]
    pub fn parse(line: &str) -> Option<Self> {
        Self::read(line).ok()
    }

    /// The first field this line does not carry as a number, or `None` where it
    /// parses.
    ///
    /// What a caller prints when [`MemorySignal::parse`] answers `None`. The
    /// line on its own leaves whoever is reading a guest's log counting fields
    /// by eye.
    #[must_use]
    pub fn missing_field(line: &str) -> Option<&'static str> {
        Self::read(line).err()
    }

    /// One reader behind both, so the name in the error is the field that
    /// actually failed rather than a second list that can drift from this one.
    fn read(line: &str) -> Result<Self, &'static str> {
        Ok(Self {
            rss_bytes: signal_number(line, "rss_bytes")?,
            peak_rss_bytes: signal_number(line, "peak_rss_bytes")?,
            private_bytes: signal_number(line, "private_bytes")?,
            decoded_frames: signal_number(line, "decoded_frames")?,
            decoded_bytes: signal_number(line, "decoded_bytes")?,
            downloads: signal_number(line, "downloads")?,
            download_bytes: signal_number(line, "download_bytes")?,
        })
    }
}

/// The plan `displays` answers with, read back off the line.
///
/// The other side of [`crate::displays::signal_line`], which builds it. The
/// producer stays where the plan is computed; this is the one reader, and the
/// round trip is unit-tested below, so a renamed field fails in `cargo unit`
/// rather than in a guest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplaysSignal {
    pub monitors: usize,
    pub mode: String,
    pub anchor: i32,
    pub fell_back: bool,
    /// One `x,y,width,height` per monitor, in the session's own order.
    pub rects: Vec<String>,
    /// One `width x height` per image the plan would export.
    pub images: Vec<String>,
}

impl DisplaysSignal {
    /// Read the plan back out of a `SIGNAL:displays ...` line.
    ///
    /// `None` where a field is missing or is not the shape it is written in.
    /// [`DisplaysSignal::missing_field`] says which one.
    #[must_use]
    pub fn parse(line: &str) -> Option<Self> {
        Self::read(line).ok()
    }

    /// The first field this line does not carry in the shape the producer
    /// writes it, or `None` where it parses.
    #[must_use]
    pub fn missing_field(line: &str) -> Option<&'static str> {
        Self::read(line).err()
    }

    /// One reader behind both, for the reason [`MemorySignal::read`] has.
    fn read(line: &str) -> Result<Self, &'static str> {
        Ok(Self {
            monitors: signal_number(line, "monitors")?,
            mode: signal_field(line, "mode").ok_or("mode")?.to_owned(),
            anchor: signal_number(line, "anchor")?,
            fell_back: signal_field(line, "fell_back").ok_or("fell_back")? != "0",
            rects: signal_list(line, "rects").ok_or("rects")?,
            images: signal_list(line, "images").ok_or("images")?,
        })
    }
}

/// The value of one `key=` field of a signal line.
///
/// Every signal line is key=value pairs with no spaces in any value, which is
/// the shape `query-memory` established and the reason a field can be found by
/// splitting on whitespace.
/// A whole token and not a substring: `peak_rss_bytes=` ends with `rss_bytes=`,
/// so a reader that searched the line would answer the wrong field.
fn signal_field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let prefix = format!("{key}=");
    line.split_whitespace()
        .find_map(|token| token.strip_prefix(prefix.as_str()))
}

/// A `key=<number>` field, or the key's own name where it is missing or is not
/// a number.
fn signal_number<T: std::str::FromStr>(line: &str, key: &'static str) -> Result<T, &'static str> {
    signal_field(line, key)
        .and_then(|value| value.parse().ok())
        .ok_or(key)
}

/// The value of one `key=` field that carries a `;`-separated list.
///
/// An empty field is an empty list rather than a list holding one empty entry.
fn signal_list(line: &str, key: &str) -> Option<Vec<String>> {
    let value = signal_field(line, key)?;
    if value.is_empty() {
        return Some(Vec::new());
    }
    Some(value.split(';').map(str::to_owned).collect())
}

/// Which window system the main window is a client of, announced once as
/// `SIGNAL:windowing <name>` after the first window exists.
///
/// Read from the window's own raw handle rather than from the environment,
/// because the environment says what the session offers and the handle says
/// what winit chose. A session with `WAYLAND_DISPLAY` whose app still came up
/// through Xwayland is the case this exists to catch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Windowing {
    Wayland,
    X11,
    Other,
}

impl Windowing {
    const ALL: [Self; 3] = [Self::Wayland, Self::X11, Self::Other];

    #[must_use]
    pub fn of(handle: raw_window_handle::RawWindowHandle) -> Self {
        use raw_window_handle::RawWindowHandle;
        match handle {
            RawWindowHandle::Wayland(_) => Self::Wayland,
            RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_) => Self::X11,
            _ => Self::Other,
        }
    }

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Wayland => "wayland",
            Self::X11 => "x11",
            Self::Other => "other",
        }
    }

    /// The signal body, without the `SIGNAL:` prefix.
    #[must_use]
    pub fn line(self) -> String {
        format!("windowing {}", self.name())
    }

    /// Read the answer back out of a `SIGNAL:windowing <name>` line.
    #[must_use]
    pub fn parse(line: &str) -> Option<Self> {
        let body = line.trim().strip_prefix("SIGNAL:").unwrap_or(line.trim());
        let name = body.strip_prefix("windowing ")?.trim();
        Self::ALL.into_iter().find(|w| w.name() == name)
    }
}

/// How often a full screen switch asked for over IPC looks at the window.
const FULL_SCREEN_POLL: std::time::Duration = std::time::Duration::from_millis(50);

/// Signal `full_screen_entered` or `full_screen_left` once the window is in
/// the state asked for and its size has held for a few looks, which is when
/// the system has finished moving it; `full_screen_failed` after five
/// seconds without that.
fn report_full_screen(
    window: slint::Weak<crate::MainWindow>,
    target: bool,
    looks: u32,
    last: Option<slint::PhysicalSize>,
    steady: u32,
) {
    const STEADY_LOOKS: u32 = 4;
    const MOST_LOOKS: u32 = 100;
    slint::Timer::single_shot(FULL_SCREEN_POLL, move || {
        let Some(win) = window.upgrade() else {
            signal("full_screen_failed reason=no window");
            return;
        };
        let size = win.window().size();
        let steady = if last == Some(size) { steady + 1 } else { 0 };
        if win.window().is_fullscreen() == target && steady >= STEADY_LOOKS {
            signal(&format!(
                "{} width={} height={}",
                if target {
                    "full_screen_entered"
                } else {
                    "full_screen_left"
                },
                size.width,
                size.height
            ));
        } else if looks >= MOST_LOOKS {
            signal("full_screen_failed reason=the window did not settle");
        } else {
            report_full_screen(window, target, looks + 1, Some(size), steady);
        }
    });
}

pub(crate) fn signal(name: &str) {
    let msg = format!("SIGNAL:{name}\n");
    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    let _ = lock.write_all(msg.as_bytes());
    let _ = lock.flush();
}

#[cfg(test)]
mod tests;
