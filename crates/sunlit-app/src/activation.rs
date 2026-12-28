//! A second launch hands over to the instance that is already running.
//!
//! The first instance in tray mode always listens on a local socket of its
//! own, apart from the opt-in test IPC of `--ipc-socket`. A second launch that
//! finds the single-instance guard taken connects, reads `pid=<n>`, lets that
//! process take the foreground on Windows, and writes `key=value` lines that
//! say which copy was launched, ending with an empty line. The first instance
//! then shows and focuses its window, and says so when the launched copy is
//! another version.
//!
//! On Linux the socket is a file in `$XDG_RUNTIME_DIR` or `/run/user/<uid>`,
//! which only its user can open. Elsewhere, and on Linux with neither folder,
//! it is a name that carries a per-user part, because Windows named pipes are
//! visible machine-wide and Linux abstract sockets to every user on the host:
//! the session id on Windows, which is also the scope of the guard's mutex
//! there, and the uid on Unix.

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use interprocess::local_socket::traits::{ListenerExt, Stream as _};
use interprocess::local_socket::{
    GenericFilePath, GenericNamespaced, ListenerOptions, Name, ToFsName, ToNsName,
};
use slint::ComponentHandle;
use tracing::{debug, info, warn};

use crate::engine_client::EngineLink;
use crate::{MainWindow, OlderVersionWindow};

/// How long a second launch keeps trying to connect, which covers a first
/// instance that holds the guard and has not bound its socket yet.
pub const CONNECT_RETRY: Duration = Duration::from_secs(2);

/// How long a second launch waits between two attempts to connect.
const CONNECT_POLL: Duration = Duration::from_millis(50);

/// How long a second launch waits for the whole exchange before it gives up
/// and exits. The first instance binds before it selects an adapter and
/// answers once its window exists, so this covers a slow start as well as the
/// connect retry.
pub const EXCHANGE_TIMEOUT: Duration = Duration::from_secs(10);

/// The most lines and bytes one launch may send. A launch sends at most five
/// lines; anything past these limits is not this program talking.
const MAX_LINES: usize = 16;
const MAX_BYTES: u64 = 64 * 1024;

/// How long the running instance waits for a connection to say all it has to
/// say, where the platform's sockets take a read deadline. Windows named pipes
/// take none, which is what [`MAX_ANSWERING`] is for.
const ANSWER_DEADLINE: Duration = Duration::from_secs(5);

/// The most connections answered at once. A launch says its piece in well
/// under a second, so more than this at a time is not launches, and the
/// connections beyond it are closed unanswered rather than given a thread
/// each that a silent peer could hold forever.
const MAX_ANSWERING: usize = 4;

/// What a second launch says about itself. Every field is optional on the
/// wire, so a launch that leaves one out is still understood.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launch {
    /// The version of the copy that was launched.
    pub version: Option<String>,
    /// The executable that was launched.
    pub exe: Option<String>,
    /// The Wayland activation token the launcher gave it.
    pub activation_token: Option<String>,
    /// The X11 startup notification id the launcher gave it.
    pub startup_id: Option<String>,
}

impl Launch {
    /// This process, as the launch it is.
    #[must_use]
    pub fn of_this_process() -> Self {
        Self {
            version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            exe: std::env::current_exe()
                .ok()
                .map(|path| path.to_string_lossy().into_owned()),
            activation_token: non_empty_env("XDG_ACTIVATION_TOKEN"),
            startup_id: non_empty_env("DESKTOP_STARTUP_ID"),
        }
    }

    /// The lines a launch writes, the empty line that ends them included.
    #[must_use]
    pub fn encode(&self) -> String {
        let mut text = String::new();
        for (key, value) in self.fields() {
            if let Some(value) = value {
                text.push_str(key);
                text.push('=');
                text.push_str(&percent_encode(value));
                text.push('\n');
            }
        }
        text.push('\n');
        text
    }

    /// Read a launch back from its lines, without the empty one that ends
    /// them. A key this program does not know, or a value that does not
    /// decode, is left out.
    #[must_use]
    pub fn decode<'a>(lines: impl IntoIterator<Item = &'a str>) -> Self {
        let mut launch = Self::default();
        for line in lines {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let Some(value) = percent_decode(value) else {
                continue;
            };
            let slot = match key {
                "version" => &mut launch.version,
                "exe" => &mut launch.exe,
                "activation-token" => &mut launch.activation_token,
                "startup-id" => &mut launch.startup_id,
                _ => continue,
            };
            *slot = Some(value);
        }
        launch
    }

    /// Whether the launched copy is another version than `running`. A launch
    /// that does not say which version it is, the Dock's reopen being one, is
    /// taken to be this one.
    #[must_use]
    pub fn version_differs(&self, running: &str) -> bool {
        self.version.as_deref().is_some_and(|v| v != running)
    }

    fn fields(&self) -> [(&'static str, Option<&str>); 4] {
        [
            ("version", self.version.as_deref()),
            ("exe", self.exe.as_deref()),
            ("activation-token", self.activation_token.as_deref()),
            ("startup-id", self.startup_id.as_deref()),
        ]
    }
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

/// Percent-encode everything but ASCII letters, digits and `-._~/\:`, so a
/// value of any characters fits on one line and never holds a `=`.
pub(crate) fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/\\:".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// The other side of [`percent_encode`]. `None` for a `%` not followed by two
/// hex digits, or bytes that are not UTF-8.
pub(crate) fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The name of the activation socket for an instance name and a user.
///
/// :param instance: the name the single-instance guard is taken under
/// :param user: the per-user part, [`user_part`] for this process
/// :returns: the socket name
#[must_use]
pub fn socket_name(instance: &str, user: &str) -> String {
    format!("{instance}-activation-{user}")
}

/// Where the activation socket of an instance is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Address {
    /// A name in the platform's namespace for local sockets.
    Namespaced(String),
    /// A socket file.
    File(PathBuf),
}

impl Address {
    fn name(&self) -> std::io::Result<Name<'_>> {
        match self {
            Self::Namespaced(name) => name.as_str().to_ns_name::<GenericNamespaced>(),
            Self::File(path) => path.as_path().to_fs_name::<GenericFilePath>(),
        }
    }
}

impl std::fmt::Display for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Namespaced(name) => f.write_str(name),
            Self::File(path) => write!(f, "{}", path.display()),
        }
    }
}

/// Where the activation socket of `instance` may be, in order: the running
/// instance binds the first it can, and a second launch tries them all.
///
/// On Linux these are files in the user's own runtime folders, which only the
/// user can open: the one in `XDG_RUNTIME_DIR` when that is set and absolute,
/// and the one in `/run/user/<uid>` when that folder exists and is another
/// one, so a launch from a shell without the variable (over ssh, after
/// `su -`) and the instance of the desktop session still meet. The per-user
/// name, which on Linux every user on the host can reach, is the address only
/// where there is neither folder, and always on the other platforms.
///
/// :param instance: the name the single-instance guard is taken under
/// :param user: the per-user part, [`user_part`] for this process
/// :param `runtime_dir`: `XDG_RUNTIME_DIR` on Linux and `None` elsewhere;
///     blank or relative counts as unset
/// :param uid: this user's id on Linux and `None` elsewhere
/// :param `dir_exists`: whether a folder exists
/// :returns: the addresses, never none
#[must_use]
pub fn addresses(
    instance: &str,
    user: &str,
    runtime_dir: Option<&str>,
    uid: Option<u32>,
    dir_exists: impl Fn(&Path) -> bool,
) -> Vec<Address> {
    let file_in = |dir: &Path| Address::File(dir.join(format!("{instance}-activation.sock")));
    let mut addresses = Vec::new();
    if let Some(dir) = runtime_dir.map(str::trim).map(Path::new)
        && dir.is_absolute()
    {
        addresses.push(file_in(dir));
    }
    if let Some(uid) = uid {
        let dir = Path::new("/run/user").join(uid.to_string());
        let file = file_in(&dir);
        if dir_exists(&dir) && !addresses.contains(&file) {
            addresses.push(file);
        }
    }
    if addresses.is_empty() {
        addresses.push(Address::Namespaced(socket_name(instance, user)));
    }
    addresses
}

fn this_addresses(instance: &str) -> Vec<Address> {
    #[cfg(target_os = "linux")]
    let uid = Some(platform::uid());
    #[cfg(not(target_os = "linux"))]
    let uid = None;
    addresses(
        instance,
        &user_part(),
        platform::runtime_dir().as_deref(),
        uid,
        Path::is_dir,
    )
}

/// Each address with the last error it gave, as one line.
fn describe_failures(failures: &[(&Address, String)]) -> String {
    if failures.is_empty() {
        return String::from("there was no address to try");
    }
    failures
        .iter()
        .map(|(address, error)| format!("`{address}`: {error}"))
        .collect::<Vec<_>>()
        .join("; ")
}

/// The per-user part of this process's names: the session id on Windows and
/// the uid on Unix.
#[must_use]
pub fn user_part() -> String {
    platform::user_part()
}

/// The X11 server time a startup notification id carries in its `_TIME`
/// suffix, which a window manager compares against the user's last input.
#[must_use]
pub fn startup_time(startup_id: &str) -> Option<u32> {
    let at = startup_id.rfind("_TIME")?;
    startup_id[at + "_TIME".len()..].parse().ok()
}

/// A socket that is bound and not yet being answered.
pub struct ActivationListener {
    listener: interprocess::local_socket::Listener,
    address: Address,
}

/// Take the activation socket of `instance`, at the first of its
/// [`addresses`] that can be bound.
///
/// A file left by a run that crashed is replaced on the platforms where the
/// name is a file, which is safe because the caller holds the guard.
///
/// :param instance: the name the single-instance guard is taken under
/// :returns: the bound socket, or why it could not be taken
pub fn bind(instance: &str) -> Result<ActivationListener, String> {
    let candidates = this_addresses(instance);
    let mut failures = Vec::new();
    for address in &candidates {
        let listener = address.name().and_then(|name| {
            ListenerOptions::new()
                .name(name)
                .try_overwrite(true)
                .max_spin_time(Duration::from_secs(1))
                .create_sync()
        });
        match listener {
            Ok(listener) => {
                return Ok(ActivationListener {
                    listener,
                    address: address.clone(),
                });
            }
            Err(e) => failures.push((address, e.to_string())),
        }
    }
    Err(format!(
        "the activation socket could not be opened: {}",
        describe_failures(&failures)
    ))
}

impl ActivationListener {
    /// Answer every launch that connects, on a thread of its own.
    ///
    /// Each connection is answered on a short thread of its own, so a client
    /// that connects and never finishes holds up nobody but itself, and at
    /// most [`MAX_ANSWERING`] are answered at once. The listener's consumer is
    /// `on_launch`, and it runs for as long as the process does.
    ///
    /// :param `on_launch`: what a launch that said all it had to say does,
    ///     called on the connection's thread
    /// :returns: the listener thread, or why it could not be started
    pub fn serve(
        self,
        on_launch: impl Fn(Launch) + Send + Sync + 'static,
    ) -> Result<std::thread::JoinHandle<()>, String> {
        let Self { listener, address } = self;
        let on_launch: Arc<dyn Fn(Launch) + Send + Sync> = Arc::new(on_launch);
        let answering = Arc::new(AtomicUsize::new(0));
        let thread = std::thread::Builder::new()
            .name("activation".into())
            .spawn(move || {
                for conn in listener.incoming() {
                    match conn {
                        Ok(stream) => {
                            let Some(slot) = AnswerSlot::take(&answering) else {
                                warn!(
                                    "{MAX_ANSWERING} connections are being answered already, so another was closed"
                                );
                                continue;
                            };
                            let on_launch = Arc::clone(&on_launch);
                            let answered = std::thread::Builder::new()
                                .name("activation-answer".into())
                                .spawn(move || {
                                    let _slot = slot;
                                    answer(stream, on_launch.as_ref());
                                });
                            if let Err(e) = answered {
                                warn!("a second launch could not be answered: {e}");
                            }
                        }
                        Err(e) => warn!("activation accept error: {e}"),
                    }
                }
            })
            .map_err(|e| format!("the activation thread could not be started: {e}"))?;
        info!("activation socket ready on {address}");
        Ok(thread)
    }
}

/// One of the [`MAX_ANSWERING`] places, given back when it drops.
struct AnswerSlot(Arc<AtomicUsize>);

impl AnswerSlot {
    fn take(answering: &Arc<AtomicUsize>) -> Option<Self> {
        answering
            .try_update(Ordering::AcqRel, Ordering::Acquire, |taken| {
                (taken < MAX_ANSWERING).then_some(taken + 1)
            })
            .ok()
            .map(|_| Self(Arc::clone(answering)))
    }
}

impl Drop for AnswerSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Tell one connection this process's id and read the launch it describes.
fn answer(
    mut stream: interprocess::local_socket::Stream,
    on_launch: &(dyn Fn(Launch) + Send + Sync),
) {
    if let Err(e) = stream.set_recv_timeout(Some(ANSWER_DEADLINE)) {
        debug!("this platform's sockets take no read deadline: {e}");
    }
    if let Err(e) = stream
        .write_all(format!("pid={}\n", std::process::id()).as_bytes())
        .and_then(|()| stream.flush())
    {
        debug!("a second launch left before it was told the pid: {e}");
        return;
    }
    if let Some(launch) = read_launch(BufReader::new(stream.take(MAX_BYTES))) {
        on_launch(launch);
    } else {
        debug!("a second launch left before it said which copy it was");
    }
}

/// The lines up to the empty one, or `None` where the connection ends first
/// or says more than any launch would.
fn read_launch(reader: impl BufRead) -> Option<Launch> {
    let mut lines = Vec::new();
    for line in reader.lines() {
        let line = line.ok()?;
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            return Some(Launch::decode(lines.iter().map(String::as_str)));
        }
        if lines.len() == MAX_LINES {
            return None;
        }
        lines.push(line.to_owned());
    }
    None
}

/// What a second launch did about the instance that is already running.
#[derive(Debug, PartialEq, Eq)]
pub enum SecondLaunch {
    /// A hidden start, an autostart entry firing beside a running app, which
    /// must not open the window and so says nothing.
    StayedQuiet,
    /// The running instance, this process id, was told to show its window.
    HandedOver(u32),
    /// Nobody listens at any address, which is what a version that predates
    /// the hand-over looks like, and why.
    OlderVersion(String),
    /// The running instance could not be reached, and why.
    Unreachable(String),
}

/// Why a running instance could not be reached.
#[derive(Debug)]
pub struct Unreached {
    /// Every address was tried and none had anyone listening.
    pub nobody_listens: bool,
    pub message: String,
}

impl Unreached {
    fn other(message: String) -> Self {
        Self {
            nobody_listens: false,
            message,
        }
    }
}

impl std::fmt::Display for Unreached {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// What a launch that found the guard taken does.
///
/// :param instance: the name the single-instance guard is taken under
/// :param hidden: whether this launch was asked to start hidden
/// :returns: what came of it
pub fn second_launch(instance: &str, hidden: bool) -> SecondLaunch {
    if hidden {
        return SecondLaunch::StayedQuiet;
    }
    match hand_over(instance, Launch::of_this_process()) {
        Ok(pid) => SecondLaunch::HandedOver(pid),
        Err(e) if e.nobody_listens => SecondLaunch::OlderVersion(e.message),
        Err(e) => SecondLaunch::Unreachable(e.message),
    }
}

/// Hand this launch over to the running instance of `instance`.
///
/// The exchange runs on a thread of its own and is given up after
/// [`EXCHANGE_TIMEOUT`], so a first instance that never answers cannot keep
/// the second one around.
///
/// :param instance: the name the single-instance guard is taken under
/// :param launch: what to tell it
/// :returns: the running instance's process id, or why it could not be
///     reached
pub fn hand_over(instance: &str, launch: Launch) -> Result<u32, Unreached> {
    let addresses = this_addresses(instance);
    let (tx, rx) = crossbeam_channel::bounded(1);
    std::thread::Builder::new()
        .name("activation-client".into())
        .spawn(move || {
            let _ = tx.send(exchange(&addresses, &launch));
        })
        .map_err(|e| Unreached::other(format!("the hand-over thread could not be started: {e}")))?;
    rx.recv_timeout(EXCHANGE_TIMEOUT).unwrap_or_else(|_| {
        Err(Unreached::other(format!(
            "the running instance did not answer within {} s",
            EXCHANGE_TIMEOUT.as_secs()
        )))
    })
}

fn exchange(addresses: &[Address], launch: &Launch) -> Result<u32, Unreached> {
    let stream = connect(addresses, CONNECT_RETRY)?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).map_err(|e| {
        Unreached::other(format!(
            "the running instance's answer could not be read: {e}"
        ))
    })?;
    let pid: u32 = line
        .trim()
        .strip_prefix("pid=")
        .and_then(|pid| pid.parse().ok())
        .ok_or_else(|| {
            Unreached::other(format!("the running instance answered `{}`", line.trim()))
        })?;
    platform::allow_foreground(pid);
    let stream = reader.get_mut();
    stream
        .write_all(launch.encode().as_bytes())
        .and_then(|()| stream.flush())
        .map_err(|e| Unreached::other(format!("the launch could not be handed over: {e}")))?;
    Ok(pid)
}

/// Connect to the first of `addresses` that answers, trying them all in
/// order until `retry` runs out.
fn connect(
    addresses: &[Address],
    retry: Duration,
) -> Result<interprocess::local_socket::Stream, Unreached> {
    let deadline = Instant::now() + retry;
    loop {
        let mut failures = Vec::with_capacity(addresses.len());
        let mut nobody_listens = !addresses.is_empty();
        for address in addresses {
            let attempt = address
                .name()
                .and_then(interprocess::local_socket::Stream::connect);
            match attempt {
                Ok(stream) => return Ok(stream),
                Err(e) => {
                    nobody_listens &= matches!(
                        e.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                    );
                    failures.push((address, e.to_string()));
                }
            }
        }
        if Instant::now() >= deadline {
            return Err(Unreached {
                nobody_listens,
                message: format!(
                    "the running instance could not be reached: {}",
                    describe_failures(&failures)
                ),
            });
        }
        std::thread::sleep(CONNECT_POLL);
    }
}

/// Show, focus and announce: what a second launch, and on macOS the Dock's
/// reopen, does in the running instance.
///
/// Called on the event loop.
///
/// :param window: the main window
/// :param engine: the engine whose preview follows the window
/// :param launch: what the second launch said about itself
pub fn activate(window: &MainWindow, engine: &EngineLink, launch: &Launch) {
    let running = env!("CARGO_PKG_VERSION");
    let differs = launch.version_differs(running);
    info!(
        launched_version = launch.version.as_deref().unwrap_or("unknown"),
        launched_exe = launch.exe.as_deref().unwrap_or("unknown"),
        version_differs = differs,
        "another launch asked for the window"
    );
    crate::window_state::show_and_focus(window, engine, launch.startup_id.as_deref());
    if differs {
        show_version_notice(
            window,
            running,
            launch.version.as_deref().unwrap_or_default(),
        );
    }
    crate::ipc::signal(&format!("activated version_differs={differs}"));
}

/// Open the notice that the launched copy, another version, did not start.
///
/// :param window: the main window
/// :param running: this instance's version
/// :param launched: the version that was launched
pub fn show_version_notice(window: &MainWindow, running: &str, launched: &str) {
    window.set_version_notice_running(running.into());
    window.set_version_notice_launched(launched.into());
    window.set_version_notice_open(true);
}

/// Wire the notice's "Quit Sunlit Earth", which the File menu's Quit shares,
/// to the same end as the tray's Quit.
///
/// :param window: the main window
pub fn register_version_notice(window: &MainWindow) {
    let window_weak = window.as_weak();
    window.on_quit_app(move || {
        debug!("the version notice or the menu asked to quit");
        if let Some(win) = window_weak.upgrade() {
            crate::menu::quit(&win);
        }
    });
}

/// The window a launch opens when an older version is running: it names this
/// version, and "Close" hides it.
///
/// :returns: the window, not yet shown, or the platform's error
pub fn older_version_window() -> Result<OlderVersionWindow, slint::PlatformError> {
    let window = OlderVersionWindow::new()?;
    window.set_version(env!("CARGO_PKG_VERSION").into());
    let weak = window.as_weak();
    window.on_dismiss(move || {
        if let Some(window) = weak.upgrade() {
            let _ = window.hide();
        }
    });
    Ok(window)
}

#[cfg(windows)]
mod platform {
    pub(super) fn user_part() -> String {
        use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;

        let mut session = 0u32;
        // SAFETY: the pointer is to a live local the call writes one u32 to.
        #[allow(unsafe_code)]
        let ok = unsafe { ProcessIdToSessionId(std::process::id(), &raw mut session) };
        if ok == 0 {
            "session-unknown".to_owned()
        } else {
            format!("session{session}")
        }
    }

    pub(super) fn allow_foreground(pid: u32) {
        use windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;

        // SAFETY: takes a process id by value and touches no memory of ours.
        #[allow(unsafe_code)]
        let ok = unsafe { AllowSetForegroundWindow(pid) };
        if ok == 0 {
            tracing::debug!("the running instance could not be allowed the foreground");
        }
    }

    pub(super) fn runtime_dir() -> Option<String> {
        None
    }
}

#[cfg(unix)]
mod platform {
    pub(super) fn user_part() -> String {
        // SAFETY: getuid has no preconditions and cannot fail.
        #[allow(unsafe_code)]
        let uid = unsafe { libc::getuid() };
        format!("uid{uid}")
    }

    pub(super) fn allow_foreground(_pid: u32) {}

    #[cfg(target_os = "linux")]
    pub(super) fn runtime_dir() -> Option<String> {
        std::env::var("XDG_RUNTIME_DIR").ok()
    }

    #[cfg(not(target_os = "linux"))]
    pub(super) fn runtime_dir() -> Option<String> {
        None
    }

    #[cfg(target_os = "linux")]
    #[allow(unsafe_code)]
    pub(super) fn uid() -> u32 {
        // SAFETY: getuid has no preconditions and cannot fail.
        unsafe { libc::getuid() }
    }
}

#[cfg(test)]
mod tests;
