//! `WM_DISPLAYCHANGE`, on an invisible top-level window of this module's own.
//!
//! A message-only window will not do: it receives no broadcast messages, and
//! `WM_DISPLAYCHANGE` is a broadcast to top-level windows. So this is an
//! ordinary top-level window that is never shown, pumping its own messages on
//! its own thread.
//!
//! Not a second use of the app's `session_end` window, and not Slint's. The two
//! listeners are the same dozen lines of Win32 and nothing else: different
//! messages, different consumers, different lifetimes, and their Linux halves
//! have nothing in common, so a shared module would be shared on one platform
//! only. Slint's window is winit's, it is hidden in tray mode, and the message
//! would have to be caught in a procedure this program does not own.
//!
//! `WM_DEVICECHANGE` and `WM_SETTINGCHANGE` are deliberately not taken.
//! `EnumDisplayMonitors` lists the active monitors, and that set moves only
//! through an applied display configuration change, which is what
//! `WM_DISPLAYCHANGE` announces; a monitor Windows has not activated is absent
//! from the list either way. Adding a second message here is one line, and the
//! rest of the path takes a redundant hint at the cost of one comparison.

use std::sync::{Mutex, OnceLock};
use std::thread::JoinHandle;

use tracing::{debug, warn};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG,
    PostMessageW, PostQuitMessage, RegisterClassW, WM_CLOSE, WM_DESTROY, WNDCLASSW, WS_OVERLAPPED,
};

use super::NotifyFn;

/// `WM_DISPLAYCHANGE`: the display resolution, depth or arrangement has
/// changed. Spelled here the way `session_end` spells the two it answers.
const WM_DISPLAYCHANGE: u32 = 0x007E;

/// The window class this module registers.
const CLASS_NAME: &str = "SunlitEarthDisplayWatch";

/// The running watcher.
#[derive(Debug)]
pub struct Watcher {
    hwnd: isize,
    thread: JoinHandle<()>,
}

impl Watcher {
    /// The listening window, for a test that delivers the message Windows
    /// would.
    #[cfg(test)]
    fn hwnd(&self) -> isize {
        self.hwnd
    }

    /// Wake the thread and join it.
    ///
    /// `WM_CLOSE` is what `DefWindowProcW` turns into `DestroyWindow`, and
    /// the procedure answers `WM_DESTROY` with `PostQuitMessage`, which is
    /// what ends the pump.
    pub fn stop(self) {
        // SAFETY: posting a documented message to a window this module
        // created and has not destroyed.
        #[allow(unsafe_code)]
        let posted = unsafe { PostMessageW(self.hwnd as _, WM_CLOSE, 0, 0) };
        if posted == 0 {
            warn!("the display watcher could not be woken to stop");
            clear_notify();
            return;
        }
        if self.thread.join().is_err() {
            warn!("the display watcher thread panicked");
        }
        clear_notify();
        debug!("display watcher stopped");
    }
}

/// The callback the window procedure reaches, which is a plain function
/// pointer with nowhere to keep state of its own.
///
/// A `Mutex` rather than a `OnceLock` so that stopping a watcher really does
/// end it: the slot is emptied on the way out and a later `start` can fill
/// it again. The lock is released before the callback runs, because what it
/// does is send on a channel and nothing here may depend on how long that
/// takes.
static NOTIFY: OnceLock<Mutex<Option<NotifyFn>>> = OnceLock::new();

fn notify_slot() -> &'static Mutex<Option<NotifyFn>> {
    NOTIFY.get_or_init(|| Mutex::new(None))
}

fn clear_notify() {
    if let Ok(mut slot) = notify_slot().lock() {
        *slot = None;
    }
}

/// Start watching, or say why not.
pub fn start(notify: NotifyFn) -> Option<Watcher> {
    {
        let mut slot = notify_slot().lock().ok()?;
        if slot.is_some() {
            warn!("a display watcher is already running");
            return None;
        }
        *slot = Some(notify);
    }

    let (tx, rx) = std::sync::mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("display-watch".to_owned())
        .spawn(move || {
            let hwnd = create_window();
            let _ = tx.send(hwnd);
            if hwnd != 0 {
                pump();
            }
        });
    let Ok(thread) = thread else {
        clear_notify();
        return None;
    };

    let hwnd = rx.recv().unwrap_or(0);
    if hwnd == 0 {
        warn!("could not create the display watcher window");
        clear_notify();
        return None;
    }
    debug!("display watcher running");
    Some(Watcher { hwnd, thread })
}

/// A NUL-terminated UTF-16 copy of `text`, as every wide Win32 call wants.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A zeroed `WNDCLASSW` or `MSG`, which is what Win32 wants for the fields
/// this code does not set.
fn zeroed<T>() -> T {
    // SAFETY: both structures are plain C aggregates of integers and
    // pointers, and all-zero is the documented "unused" value for every
    // field left alone here.
    #[allow(unsafe_code)]
    unsafe {
        std::mem::zeroed()
    }
}

/// Register the class and create the invisible top-level window.
fn create_window() -> isize {
    let class = wide(CLASS_NAME);
    let title = wide("Sunlit Earth display watcher");

    // SAFETY: `GetModuleHandleW(null)` is the documented way to ask for
    // this executable's own module handle, and it takes nothing else.
    #[allow(unsafe_code)]
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };

    let mut class_def: WNDCLASSW = zeroed();
    class_def.lpfnWndProc = Some(wndproc);
    class_def.hInstance = instance;
    class_def.lpszClassName = class.as_ptr();

    // SAFETY: a valid `WNDCLASSW` whose string outlives the call. A class
    // that is already registered fails harmlessly and the creation below
    // still succeeds, so the result is only worth logging.
    #[allow(unsafe_code)]
    let atom = unsafe { RegisterClassW(&raw const class_def) };
    if atom == 0 {
        debug!("the display watcher window class was already registered");
    }

    // SAFETY: both wide strings outlive the call, the parent and menu
    // handles are null because this is an unowned top-level window, and the
    // instance is this module's own. The window is never shown, and it is a
    // top-level one because a message-only window receives no broadcast.
    #[allow(unsafe_code)]
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPED,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        )
    };
    hwnd as isize
}

/// The message loop. `GetMessageW` blocks in the kernel until something
/// arrives, which is what makes this thread free.
fn pump() {
    loop {
        let mut message: MSG = zeroed();
        // SAFETY: a valid, writable `MSG` and a null window filter, which
        // means every message for this thread.
        #[allow(unsafe_code)]
        let result = unsafe { GetMessageW(&raw mut message, std::ptr::null_mut(), 0, 0) };
        if result <= 0 {
            return;
        }
        // SAFETY: dispatching the message just filled in, unmodified.
        #[allow(unsafe_code)]
        unsafe {
            DispatchMessageW(&raw const message);
        }
    }
}

/// The window procedure. Windows calls this on the watcher thread.
#[allow(unsafe_code)]
unsafe extern "system" fn wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_DISPLAYCHANGE => {
            let notify = notify_slot().lock().ok().and_then(|slot| slot.clone());
            if let Some(notify) = notify {
                debug!("windows says the display configuration changed");
                notify();
            }
            0
        }
        WM_DESTROY => {
            // SAFETY: ending this thread's own message loop, which is what
            // a destroyed window with nothing else on the thread wants.
            unsafe {
                PostQuitMessage(0);
            }
            0
        }
        // SAFETY: forwarding a message the system sent, unchanged, to the
        // default handler, which is what a window procedure must do with
        // everything it does not handle itself. `WM_CLOSE` goes here too,
        // and that is what turns the stop into a `DestroyWindow`.
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use windows_sys::Win32::UI::WindowsAndMessaging::{SMTO_ABORTIFHUNG, SendMessageTimeoutW};

    /// How long the watcher's thread has to answer before this test gives up.
    ///
    /// The bare `SendMessageW` has no timeout, and a window whose thread has
    /// stopped pumping would block `cargo unit` itself rather than fail.
    const ANSWER_TIMEOUT_MS: u32 = 5_000;

    /// Deliver `message` to the watcher's window and wait, with a bound, for
    /// its window procedure to run.
    fn send_and_wait(hwnd: isize, message: u32) {
        let mut answer = 0_usize;
        // SAFETY: a window this test installed, a documented message with null
        // parameters, and an out parameter owned by this frame.
        #[allow(unsafe_code)]
        let delivered = unsafe {
            SendMessageTimeoutW(
                hwnd as _,
                message,
                0,
                0,
                SMTO_ABORTIFHUNG,
                ANSWER_TIMEOUT_MS,
                &raw mut answer,
            )
        };
        assert!(
            delivered != 0,
            "the watcher window did not answer {message:#x} within {ANSWER_TIMEOUT_MS} ms"
        );
    }

    /// The message the guest cannot produce, delivered the way Windows does.
    ///
    /// The Windows guest's video is a single fixed mode, so no automated case
    /// can make it send a real `WM_DISPLAYCHANGE`; sending it runs the window
    /// procedure synchronously, which is the same path and needs no waiting.
    /// This is the `session_end` test's pattern for the same reason.
    #[test]
    fn the_display_message_reaches_the_callback_once_per_message() {
        const WM_DISPLAYCHANGE: u32 = 0x007E;

        let hints = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&hints);
        let Some(watcher) = super::start(Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        })) else {
            // No window station, which is a property of the environment rather
            // than of this code.
            println!("skipping: could not create a display watcher window here");
            return;
        };
        let hwnd = watcher.hwnd();

        send_and_wait(hwnd, WM_DISPLAYCHANGE);
        assert_eq!(hints.load(Ordering::SeqCst), 1);

        // A message the watcher does not answer must not become a hint.
        // `WM_SETTINGCHANGE` with null parameters is passed to `DefWindowProcW`
        // unread.
        send_and_wait(hwnd, 0x001A);
        assert_eq!(
            hints.load(Ordering::SeqCst),
            1,
            "WM_SETTINGCHANGE is not one"
        );

        let (done, stopped) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            watcher.stop();
            let _ = done.send(());
        });
        assert!(
            stopped.recv_timeout(Duration::from_secs(5)).is_ok(),
            "a watcher that cannot be woken leaves a thread blocked for the life \
             of the process"
        );
    }
}
