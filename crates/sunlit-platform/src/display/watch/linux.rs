//! `RandR`, through the pure-Rust X11 connection.
//!
//! The connection is to the X server the query already talks to, which under a
//! Wayland session is `XWayland`. A Wayland session with no `XWayland` has no
//! `DISPLAY`, no watcher, and no query, all for the same reason.

use std::sync::Arc;
use std::thread::JoinHandle;

use tracing::{debug, warn};
use x11rb::connection::{Connection, RequestConnection as _};
use x11rb::protocol::Event;
use x11rb::protocol::randr::{self, ConnectionExt as _, NotifyMask};
use x11rb::protocol::xproto::{
    Atom, ClientMessageEvent, ConnectionExt as _, CreateWindowAux, EventMask, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;

use super::NotifyFn;

/// The atom the stop message carries, so the wake this module sends is
/// distinguishable from any other client message that reaches the window.
const STOP: &str = "SUNLIT_EARTH_DISPLAY_WATCH_STOP";

/// The running watcher, and the two things stopping it needs.
///
/// The connection is shared with the thread on purpose. It is the one place
/// this program uses a connection from two threads at once, and it is the
/// case `RustConnection` is built for: the reader releases the inner lock
/// while it waits, so the sender below gets through.
#[derive(Debug)]
pub struct Watcher {
    conn: Arc<RustConnection>,
    window: Window,
    stop: Atom,
    thread: JoinHandle<()>,
}

impl Watcher {
    /// Wake the thread and join it.
    ///
    /// Microseconds: the wake is an event sent to a window this process
    /// created, on a connection it already holds.
    pub fn stop(self) {
        if let Err(e) = self.wake() {
            // The thread is blocked on a connection that will not carry the
            // wake, so joining it would block for as long as the process
            // lives. Letting it go is what the process shutdown does anyway.
            warn!(error = %e, "the display watcher could not be woken to stop");
            return;
        }
        if self.thread.join().is_err() {
            warn!("the display watcher thread panicked");
        }
        debug!("display watcher stopped");
    }

    /// Send the stop message and get it onto the wire.
    ///
    /// An empty event mask delivers the event to the client that created
    /// the destination window, which is this connection, and the thread
    /// blocked in `wait_for_event` is what receives it.
    fn wake(&self) -> Result<(), Box<dyn std::error::Error>> {
        let event = ClientMessageEvent::new(32, self.window, self.stop, [0u32; 5]);
        self.conn
            .send_event(false, self.window, EventMask::NO_EVENT, event)?
            .check()?;
        self.conn.flush()?;
        Ok(())
    }
}

/// Start watching, or say why not.
pub fn start(notify: NotifyFn) -> Option<Watcher> {
    // `DISPLAY` unset is the ordinary headless case, and `outputs()` already
    // decided that it is not worth a line in the log.
    crate::env_override("DISPLAY")?;
    match connect(notify) {
        Ok(watcher) => {
            debug!("display watcher running");
            Some(watcher)
        }
        Err(e) => {
            warn!(error = %e, "the displays cannot be watched in this session");
            None
        }
    }
}

/// Everything that can fail, in one place, so `start` reads as a decision.
fn connect(notify: NotifyFn) -> Result<Watcher, Box<dyn std::error::Error>> {
    let (conn, screen) = RustConnection::connect(None)?;
    let conn = Arc::new(conn);
    if conn
        .extension_information(randr::X11_EXTENSION_NAME)?
        .is_none()
    {
        return Err("this X server has no RandR extension".into());
    }
    // The version has to be declared before the server will send anything
    // but the 1.0 screen-change event, so this is what makes the CRTC and
    // output notifications arrive at all.
    conn.randr_query_version(1, 3)?.reply()?;

    let root = conn.setup().roots[screen].root;
    let window = conn.generate_id()?;
    // Something to be woken through, and nothing else: unmapped, one pixel,
    // and `InputOnly`, so it has no pixels to draw and never appears.
    conn.create_window(
        0,
        window,
        root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        x11rb::COPY_FROM_PARENT,
        &CreateWindowAux::new(),
    )?
    .check()?;

    // `OUTPUT_PROPERTY` is deliberately left out: it fires for EDID and
    // backlight properties, which move no rectangle.
    let mask = NotifyMask::SCREEN_CHANGE | NotifyMask::CRTC_CHANGE | NotifyMask::OUTPUT_CHANGE;
    conn.randr_select_input(root, mask)?.check()?;

    let stop = conn.intern_atom(false, STOP.as_bytes())?.reply()?.atom;
    conn.flush()?;

    let thread_conn = Arc::clone(&conn);
    let thread = std::thread::Builder::new()
        .name("display-watch".to_owned())
        .spawn(move || pump(&thread_conn, window, stop, &notify))?;
    Ok(Watcher {
        conn,
        window,
        stop,
        thread,
    })
}

/// Block on the connection until a hint arrives or the stop message does.
///
/// A connection error ends the thread. The app then has what it had before
/// this module existed, which is a monitor list re-queried on every publish.
fn pump(conn: &RustConnection, window: Window, stop: Atom, notify: &NotifyFn) {
    loop {
        match conn.wait_for_event() {
            Ok(Event::ClientMessage(message))
                if message.window == window && message.type_ == stop =>
            {
                return;
            }
            Ok(Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_)) => {
                debug!("randr says the layout may have moved");
                notify();
            }
            Ok(_) => {}
            Err(e) => {
                warn!(error = %e, "the display watcher's X11 connection ended");
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    /// Only the start and the stop can be asserted without a real layout change,
    /// which is still the connection, the extension check, the `select_input`
    /// and the wake: every call this half makes.
    #[test]
    fn a_watcher_starts_and_stops_on_a_session_with_a_display() {
        if crate::env_override("DISPLAY").is_none() {
            println!("skipping: DISPLAY is unset, so there is no X server to watch");
            return;
        }
        let hints = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&hints);
        let Some(watcher) = super::start(Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        })) else {
            println!("skipping: this session's X server could not be watched");
            return;
        };

        // On another thread, so a wake that never arrives is a failed
        // assertion rather than a test that hangs until the harness gives up.
        let (done, stopped) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            watcher.stop();
            let _ = done.send(());
        });
        assert!(
            stopped.recv_timeout(Duration::from_secs(1)).is_ok(),
            "a watcher that cannot be woken leaves a thread blocked for the life \
             of the process"
        );
    }
}
