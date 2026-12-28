//! Which setter this session gets, and on what evidence.
//!
//! A pure function over [`Session`], which is every question the choice asks of
//! the machine it runs on. The live answers are in `probe.rs`; the tests answer
//! from a table, which is what lets the whole choice be checked on a machine
//! with no Linux desktop at all.

use std::path::{Path, PathBuf};

use super::{
    APP_ID, AWWW, Backend, COMPOSITING_SHELLS, DEEPIN_BUS_NAMES, DEEPIN_LEGACY, DESKTOP_ENV,
    DESKTOP_WINDOW_OWNERS, GTK_PORTAL_BACKEND, Gate, Kind, LADDER, LAYER_SHELL, PORTAL,
    ROOT_PIXMAP, ROWS, Row, SWAY, SWAYBG, SWWW, WPAPERD, names_a_file_under,
};

/// The variables walked, in order, for the name a session gives itself.
///
/// The second and third only when the first is empty: a display manager that
/// starts a bare window manager often exports no `XDG_CURRENT_DESKTOP` and still
/// names the session it started in one of the others.
const NAME_SOURCES: [&str; 3] = [DESKTOP_ENV, "XDG_SESSION_DESKTOP", "DESKTOP_SESSION"];

/// The variable that forces a setter by name, past everything that would have
/// chosen one.
pub const FORCE_ENV: &str = "SUNLIT_EARTH_WALLPAPER_SETTER";

/// What the choice needs to know about the session it is choosing for.
///
/// Each question is asked only when a rung reaches it, so a session decided by
/// its first token asks for nothing else.
pub trait Session {
    /// An environment variable, blank being the same as unset.
    fn var(&self, name: &str) -> Option<String>;
    /// Whether a program of this name is on `PATH`.
    fn on_path(&self, program: &str) -> bool;
    /// Whether a process of this user with this name runs.
    fn process_running(&self, name: &str) -> bool;
    /// Whether this name has an owner on the session bus.
    fn bus_name_owned(&self, name: &str) -> bool;
    /// Whether something exists at this path: a socket, most often.
    fn path_exists(&self, path: &Path) -> bool;
    /// What the X server says about the desktop, or `None` where no X display
    /// could be opened.
    fn x11(&self) -> Option<X11Facts>;
    /// The interfaces the Wayland compositor advertises, or `None` where no
    /// Wayland display could be opened.
    fn wayland_globals(&self) -> Option<Vec<String>>;
    /// The command lines of this user's processes with this name.
    fn processes_named(&self, name: &str) -> Vec<Vec<String>>;
    /// The directory this app publishes its wallpapers into.
    fn wallpaper_dir(&self) -> Option<PathBuf>;
    /// What the XDG desktop portal offers, or `None` where the session bus
    /// could not be asked.
    fn portal(&self) -> Option<PortalFacts>;
}

/// What the portal rung asks of the session bus.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PortalFacts {
    /// Whether `org.freedesktop.portal.Wallpaper` is exported.
    pub wallpaper: bool,
    /// Whether `org.freedesktop.host.portal.Registry` is, which lets the app
    /// be known by its own id.
    pub registry: bool,
    /// The backends that implement `org.freedesktop.impl.portal.Wallpaper`,
    /// by the last part of their bus name: `gnome`, `gtk`, `kde`.
    pub wallpaper_backends: Vec<String>,
}

/// The two things an X11 session is asked before its root is painted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct X11Facts {
    /// The `WM_CLASS` of every window typed `_NET_WM_WINDOW_TYPE_DESKTOP`, both
    /// halves of each.
    pub desktop_windows: Vec<Vec<String>>,
    /// The window manager's own name, from `_NET_SUPPORTING_WM_CHECK`, where
    /// it sets one.
    pub wm_name: Option<String>,
}

/// The windows typed as a desktop, from the window manager's client list where
/// it names one, and otherwise from the root's own children.
///
/// A session whose window manager never ran has no `_NET_CLIENT_LIST`, and one
/// whose window manager died keeps the last list it wrote, which a desktop
/// window mapped since is not on. The tree is therefore walked whenever the
/// list yields no desktop window. A child without the type is also looked
/// through one level down, since a reparenting window manager puts the type on
/// the client inside its frame.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn desktop_windows<W: Copy>(
    client_list: Option<Vec<W>>,
    top_level: impl FnOnce() -> Vec<W>,
    children: impl Fn(W) -> Vec<W>,
    is_desktop: impl Fn(W) -> bool,
) -> Vec<W> {
    let listed: Vec<W> = client_list
        .unwrap_or_default()
        .into_iter()
        .filter(|&w| is_desktop(w))
        .collect();
    if !listed.is_empty() {
        return listed;
    }
    top_level()
        .into_iter()
        .flat_map(|window| {
            if is_desktop(window) {
                vec![window]
            } else {
                children(window)
                    .into_iter()
                    .filter(|&w| is_desktop(w))
                    .collect()
            }
        })
        .collect()
}

/// The setter a session gets, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub backend: Backend,
    /// The facts the choice rests on, in the order they were found.
    pub evidence: Vec<String>,
}

impl Choice {
    /// The evidence as one sentence, for a log line or a report.
    pub fn explanation(&self) -> String {
        format!("{}: {}", self.backend.desktop, self.evidence.join("; "))
    }
}

/// One way of setting the wallpaper that was considered and did not apply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declined {
    /// What was tried: a desktop row or a rung of the ladder.
    pub rung: String,
    pub reason: String,
}

/// No setter for this session, with everything that was tried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub declined: Vec<Declined>,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "no way to set the wallpaper was found in this session")?;
        for declined in &self.declined {
            write!(f, "; {}: {}", declined.rung, declined.reason)?;
        }
        write!(
            f,
            ". {FORCE_ENV} can name one of: {}.",
            setter_names().join(", ")
        )
    }
}

/// The setter for `session`, or every reason there is none.
pub fn choose(session: &dyn Session) -> Result<Choice, Refusal> {
    if let Some(name) = session.var(FORCE_ENV) {
        return forced(session, name.trim());
    }
    let mut declined = Vec::new();
    if let Some(choice) = from_names(session, &mut declined) {
        return Ok(choice);
    }
    if let Some(choice) = from_sway_socket(session, &mut declined) {
        return Ok(choice);
    }
    if let Some(choice) = ladder(session, &mut declined) {
        return Ok(choice);
    }
    Err(Refusal { declined })
}

/// The rungs for a session no row claimed, first working one wins.
fn ladder(session: &dyn Session, declined: &mut Vec<Declined>) -> Option<Choice> {
    let mut decline = |rung: &str, reason: String| {
        declined.push(Declined {
            rung: rung.to_owned(),
            reason,
        });
    };
    let wayland = session.var("WAYLAND_DISPLAY");
    let display = session.var("DISPLAY");
    match (&wayland, &display) {
        (Some(wayland), _) => {
            match wayland_rungs(session, wayland) {
                Ok(choice) => return Some(choice),
                Err(reasons) => {
                    for (rung, reason) in reasons {
                        decline(rung, reason);
                    }
                }
            }
            let reason = format!("WAYLAND_DISPLAY={wayland}, so the X11 root is not what is shown");
            decline("desktop window owner", reason.clone());
            decline("root pixmap", reason);
        }
        (None, None) => {
            for rung in WAYLAND_RUNGS {
                decline(rung, "WAYLAND_DISPLAY is not set".to_owned());
            }
            decline(
                "desktop window owner",
                "neither WAYLAND_DISPLAY nor DISPLAY is set".to_owned(),
            );
            decline("root pixmap", "DISPLAY is not set".to_owned());
        }
        (None, Some(display)) => {
            for rung in WAYLAND_RUNGS {
                decline(rung, "WAYLAND_DISPLAY is not set".to_owned());
            }
            match x11_rungs(session, display) {
                Ok(choice) => return Some(choice),
                Err(reasons) => {
                    for (rung, reason) in reasons {
                        decline(rung, reason);
                    }
                }
            }
        }
    }
    let mut evidence = Vec::new();
    match portal_applies(session, &mut evidence) {
        Ok(()) => Some(Choice {
            backend: PORTAL,
            evidence,
        }),
        Err(reason) => {
            decline("portal", reason);
            None
        }
    }
}

/// Whether the portal can set a wallpaper that something draws.
///
/// The GTK backend writes GNOME's key, so where it is the only backend that
/// implements the wallpaper portal and no GNOME shell runs, a success would
/// change nothing on screen.
fn portal_applies(session: &dyn Session, evidence: &mut Vec<String>) -> Result<(), String> {
    let Some(portal) = session.portal() else {
        return Err("the session bus could not be asked for the portal".to_owned());
    };
    if !portal.wallpaper {
        return Err(
            "org.freedesktop.portal.Wallpaper is not exported, so no portal backend here \
             sets wallpapers"
                .to_owned(),
        );
    }
    evidence.push("org.freedesktop.portal.Wallpaper exported".to_owned());
    if portal.wallpaper_backends == [GTK_PORTAL_BACKEND] {
        if !session.process_running("gnome-shell") {
            return Err(
                "the only portal backend that sets wallpapers is xdg-desktop-portal-gtk, which \
                 writes GNOME's key, and no gnome-shell runs to draw it"
                    .to_owned(),
            );
        }
        evidence.push("the GTK backend, with gnome-shell running to draw its key".to_owned());
    } else if !portal.wallpaper_backends.is_empty() {
        evidence.push(format!(
            "wallpaper backends: {}",
            portal.wallpaper_backends.join(", ")
        ));
    }
    evidence.push(if portal.registry {
        format!("registered with the portal as {APP_ID}")
    } else {
        "no portal Registry, so the permission is shared with every other unidentified app"
            .to_owned()
    });
    Ok(())
}

/// The Wayland rungs, in the order they are tried.
const WAYLAND_RUNGS: [&str; 3] = ["awww", "wpaperd", "swaybg"];

/// The three Wayland rungs: a daemon the user already runs, then a `swaybg` of
/// this app's own.
///
/// A running daemon comes first so the app does not put a second background
/// surface under one the user already has.
fn wayland_rungs(
    session: &dyn Session,
    wayland: &str,
) -> Result<Choice, Vec<(&'static str, String)>> {
    let mut reasons = Vec::new();
    let session_line = format!("Wayland session on WAYLAND_DISPLAY={wayland}");
    let runtime = session.var("XDG_RUNTIME_DIR");

    let daemon = |backends: &[(Backend, PathBuf)]| -> Result<Choice, String> {
        let mut found = None;
        for (backend, socket) in backends {
            if !session.path_exists(socket) {
                continue;
            }
            let mut evidence = vec![
                session_line.clone(),
                format!("{} daemon socket at {}", backend.desktop, socket.display()),
            ];
            match present(session, backend, &mut evidence) {
                Ok(()) => {
                    return Ok(Choice {
                        backend: *backend,
                        evidence,
                    });
                }
                Err(reason) => found = Some(reason),
            }
        }
        Err(found.unwrap_or_else(|| {
            let sockets: Vec<String> = backends
                .iter()
                .map(|(_, socket)| socket.display().to_string())
                .collect();
            format!("no daemon listens: nothing at {}", sockets.join(" or "))
        }))
    };

    if let Some(runtime) = &runtime {
        let display = Path::new(wayland).file_name().map_or_else(
            || wayland.to_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
        let runtime = Path::new(runtime);
        let awww = [
            (AWWW, runtime.join(format!("{display}-awww-daemon.sock"))),
            (SWWW, runtime.join(format!("{display}-swww-daemon.sock"))),
        ];
        match daemon(&awww) {
            Ok(choice) => return Ok(choice),
            Err(reason) => reasons.push(("awww", reason)),
        }
        match daemon(&[(WPAPERD, runtime.join("wpaperd.sock"))]) {
            Ok(choice) => return Ok(choice),
            Err(reason) => reasons.push(("wpaperd", reason)),
        }
    } else {
        let reason = "XDG_RUNTIME_DIR is not set, so there is no daemon socket to look for";
        reasons.push(("awww", reason.to_owned()));
        reasons.push(("wpaperd", reason.to_owned()));
    }

    let Some(globals) = session.wayland_globals() else {
        reasons.push((
            "swaybg",
            format!("WAYLAND_DISPLAY={wayland} could not be opened to ask what it offers"),
        ));
        return Err(reasons);
    };
    if !globals.iter().any(|global| global == LAYER_SHELL) {
        reasons.push((
            "swaybg",
            format!("the compositor does not offer {LAYER_SHELL}, which swaybg draws with"),
        ));
        return Err(reasons);
    }
    let mut evidence = vec![session_line, format!("{LAYER_SHELL} advertised")];
    if let Err(reason) = present(session, &SWAYBG, &mut evidence) {
        reasons.push(("swaybg", reason));
        return Err(reasons);
    }
    let foreign = match session.wallpaper_dir() {
        Some(dir) => session
            .processes_named("swaybg")
            .iter()
            .filter(|cmdline| !names_a_file_under(cmdline, &dir))
            .count(),
        None => 0,
    };
    if foreign > 0 {
        evidence.push(format!(
            "{foreign} swaybg not started by this app already runs and is left alone"
        ));
    }
    Ok(Choice {
        backend: SWAYBG,
        evidence,
    })
}

/// The two X11 rungs: the program that owns a desktop window, or the root.
fn x11_rungs(session: &dyn Session, display: &str) -> Result<Choice, Vec<(&'static str, String)>> {
    let owner = "desktop window owner";
    let root = "root pixmap";
    let Some(facts) = session.x11() else {
        let reason = format!("DISPLAY={display} could not be opened");
        return Err(vec![(owner, reason.clone()), (root, reason)]);
    };
    let mut evidence = vec![format!("X11 session on DISPLAY={display}")];
    if let Some(classes) = facts.desktop_windows.first() {
        let class = classes.join(".");
        let row = DESKTOP_WINDOW_OWNERS
            .iter()
            .find(|(owner, _)| classes.iter().any(|c| c.eq_ignore_ascii_case(owner)))
            .and_then(|(_, setter)| ROWS.iter().find(|row| row.backend.setter == *setter));
        let covered = format!("a desktop window ({class}) covers the root");
        let Some(row) = row else {
            return Err(vec![
                (
                    owner,
                    format!("the desktop window's class {class} has no row here"),
                ),
                (root, covered),
            ]);
        };
        evidence.push(format!(
            "desktop window of class {class}, which is {}'s",
            row.backend.desktop
        ));
        let backend = resolve(session, row.backend, &mut evidence);
        return match present(session, &backend, &mut evidence) {
            Ok(()) => Ok(Choice { backend, evidence }),
            Err(reason) => Err(vec![(owner, reason), (root, covered)]),
        };
    }
    let no_window = "no desktop window".to_owned();
    let wm = facts.wm_name.as_deref();
    if let Some((name, shell)) = wm.and_then(|name| {
        COMPOSITING_SHELLS
            .iter()
            .find(|shell| name.contains(*shell))
            .map(|shell| (name, shell))
    }) {
        return Err(vec![
            (owner, no_window),
            (
                root,
                format!(
                    "the window manager is {name}, and {shell} draws its own background \
                     over the root"
                ),
            ),
        ]);
    }
    evidence.push(no_window);
    evidence.push(wm.map_or_else(
        || "the window manager names itself nowhere".to_owned(),
        |name| format!("window manager {name}"),
    ));
    Ok(Choice {
        backend: ROOT_PIXMAP,
        evidence,
    })
}

/// Every setter [`FORCE_ENV`] can name: the table's rows, then the ladder's.
fn forcible() -> impl Iterator<Item = &'static Backend> {
    ROWS.iter().map(|row| &row.backend).chain(LADDER)
}

/// Every name [`FORCE_ENV`] accepts, in the order the table has them.
fn setter_names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = Vec::new();
    for backend in forcible() {
        if !names.contains(&backend.setter) {
            names.push(backend.setter);
        }
    }
    names
}

/// The setter [`FORCE_ENV`] names, if it is there to run.
///
/// Detection is skipped and presence is not: a forced setter whose program is
/// missing is still a refusal, and it says which variable asked for it.
fn forced(session: &dyn Session, name: &str) -> Result<Choice, Refusal> {
    let refuse = |reason: String| Refusal {
        declined: vec![Declined {
            rung: format!("{FORCE_ENV}={name}"),
            reason,
        }],
    };
    let Some(backend) = forcible().find(|backend| backend.setter.eq_ignore_ascii_case(name)) else {
        return Err(refuse("no setter goes by that name".to_owned()));
    };
    let mut evidence = vec![format!("{FORCE_ENV}={name}")];
    let backend = resolve(session, *backend, &mut evidence);
    present(session, &backend, &mut evidence).map_err(refuse)?;
    Ok(Choice { backend, evidence })
}

/// The first row of the table the session names itself as, whose setter is
/// there and whose gate holds.
///
/// A row that does not apply does not end the walk: the next token may name a
/// desktop that can do the job, and the refusal lists the row either way.
fn from_names(session: &dyn Session, declined: &mut Vec<Declined>) -> Option<Choice> {
    let mut named_any = false;
    for source in NAME_SOURCES {
        let Some(value) = session.var(source) else {
            continue;
        };
        for token in tokens(&value) {
            let Some(row) = row_for(&token) else {
                continue;
            };
            named_any = true;
            let evidence = vec![format!("{source}={value} names {}", row.backend.desktop)];
            match applies(session, row, evidence) {
                Ok(choice) => return Some(choice),
                Err(reason) => declined.push(Declined {
                    rung: row.backend.desktop.to_owned(),
                    reason,
                }),
            }
        }
        if source == DESKTOP_ENV {
            break;
        }
    }
    if !named_any {
        declined.push(Declined {
            rung: "desktop table".to_owned(),
            reason: names_nothing(session),
        });
    }
    None
}

/// sway by its socket, for a session that runs it without naming it.
fn from_sway_socket(session: &dyn Session, declined: &mut Vec<Declined>) -> Option<Choice> {
    if declined.iter().any(|d| d.rung == SWAY.desktop) {
        return None;
    }
    let socket = session.var("SWAYSOCK")?;
    let row = ROWS.iter().find(|row| row.backend == SWAY)?;
    match applies(session, row, vec![format!("SWAYSOCK={socket}")]) {
        Ok(choice) => Some(choice),
        Err(reason) => {
            declined.push(Declined {
                rung: SWAY.desktop.to_owned(),
                reason,
            });
            None
        }
    }
}

/// Whether a row the session named applies: its gate holds and its setter is
/// there.
fn applies(session: &dyn Session, row: &Row, mut evidence: Vec<String>) -> Result<Choice, String> {
    let desktop = row.backend.desktop;
    match row.gate {
        Gate::None => {}
        Gate::Process(names) => match names.iter().find(|name| session.process_running(name)) {
            Some(name) => evidence.push(format!("{name} running")),
            None => {
                return Err(format!(
                    "the session names {desktop}, and none of {} runs to draw its wallpaper",
                    names.join(", ")
                ));
            }
        },
        Gate::HyprpaperSocket => match hyprpaper_socket(session) {
            Some(socket) if session.path_exists(&socket) => {
                evidence.push(format!("hyprpaper socket at {}", socket.display()));
            }
            Some(socket) => {
                return Err(format!(
                    "no hyprpaper socket at {}, so hyprpaper is not running",
                    socket.display()
                ));
            }
            None => {
                return Err(
                    "XDG_RUNTIME_DIR or HYPRLAND_INSTANCE_SIGNATURE is not set, so there is \
                     no hyprpaper socket to look for"
                        .to_owned(),
                );
            }
        },
    }
    let backend = resolve(session, row.backend, &mut evidence);
    present(session, &backend, &mut evidence)?;
    Ok(Choice { backend, evidence })
}

/// The variant of a row this session has, where a row has more than one.
fn resolve(session: &dyn Session, backend: Backend, evidence: &mut Vec<String>) -> Backend {
    if backend == AWWW && !session.on_path("awww") && session.on_path("swww") {
        evidence.push("swww, awww's name before its rename, on PATH".to_owned());
        return SWWW;
    }
    if let Kind::Deepin { .. } = backend.kind {
        let [current, legacy] = DEEPIN_BUS_NAMES;
        if !session.bus_name_owned(current) && session.bus_name_owned(legacy) {
            evidence.push(format!("{legacy} on the session bus, {current} not"));
            return DEEPIN_LEGACY;
        }
    }
    backend
}

/// Whether the setter a choice settled on can run here.
fn present(
    session: &dyn Session,
    backend: &Backend,
    evidence: &mut Vec<String>,
) -> Result<(), String> {
    if let Some(program) = backend.program {
        if !session.on_path(program) {
            return Err(format!(
                "this is {desktop}, whose wallpaper is set with `{program}`, and that \
                 program is not on PATH",
                desktop = backend.desktop,
            ));
        }
        evidence.push(format!("{program} on PATH"));
    }
    if backend.kind == Kind::RootPixmap && session.x11().is_none() {
        return Err("no X display could be opened to paint the root of".to_owned());
    }
    if backend.kind == Kind::Portal && !session.portal().is_some_and(|p| p.wallpaper) {
        return Err(
            "org.freedesktop.portal.Wallpaper is not exported on the session bus".to_owned(),
        );
    }
    Ok(())
}

/// Where hyprpaper listens, for the Hyprland instance this session runs.
pub(crate) fn hyprpaper_socket(session: &dyn Session) -> Option<PathBuf> {
    let runtime = session.var("XDG_RUNTIME_DIR")?;
    let instance = session.var("HYPRLAND_INSTANCE_SIGNATURE")?;
    Some(
        Path::new(&runtime)
            .join("hypr")
            .join(instance)
            .join(".hyprpaper.sock"),
    )
}

/// Why the session's own name picked no row.
fn names_nothing(session: &dyn Session) -> String {
    let set: Vec<String> = NAME_SOURCES
        .iter()
        .filter_map(|name| session.var(name).map(|value| format!("{name}={value}")))
        .collect();
    if set.is_empty() {
        format!("{} are not set", NAME_SOURCES.join(", "))
    } else {
        format!("{} names no desktop with a row here", set.join(", "))
    }
}

/// The tokens of one variable, lower case, in the session's own order.
///
/// `DESKTOP_SESSION` is sometimes a path to the session file rather than its
/// name, so each token is reduced to its last path component.
fn tokens(value: &str) -> impl Iterator<Item = String> + '_ {
    value
        .split(':')
        .map(|token| {
            token
                .trim()
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase()
        })
        .filter(|token| !token.is_empty())
}

fn row_for(token: &str) -> Option<&'static Row> {
    ROWS.iter().find(|row| row.names.contains(&token))
}

#[cfg(test)]
pub(crate) mod fake;

#[cfg(test)]
mod tests;
