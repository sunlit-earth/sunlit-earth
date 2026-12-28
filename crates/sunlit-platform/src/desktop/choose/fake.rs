use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::{PortalFacts, Session, X11Facts};

/// A session made of fabricated answers.
#[derive(Default)]
pub(crate) struct FakeSession {
    pub vars: HashMap<String, String>,
    pub programs: HashSet<String>,
    pub processes: HashSet<String>,
    pub bus_names: HashSet<String>,
    pub paths: HashSet<PathBuf>,
    pub x11: Option<X11Facts>,
    pub wayland_globals: Option<Vec<String>>,
    pub portal: Option<PortalFacts>,
    /// Each process's command line, its name first.
    pub cmdlines: Vec<Vec<String>>,
    /// Every program is on `PATH` and every process runs, whatever the
    /// sets hold.
    pub everything: bool,
}

impl FakeSession {
    pub(crate) fn named(desktop: &str) -> Self {
        Self::default().var(super::DESKTOP_ENV, desktop)
    }

    /// A session named `desktop` in which every program and process
    /// anything asks for is there, which is what the table's own tests
    /// assume.
    pub(crate) fn complete(desktop: &str) -> Self {
        Self {
            everything: true,
            x11: Some(X11Facts::default()),
            ..Self::named(desktop)
        }
        .var("XDG_RUNTIME_DIR", "/run/user/1000")
        .var("HYPRLAND_INSTANCE_SIGNATURE", "abc")
        .path("/run/user/1000/hypr/abc/.hyprpaper.sock")
    }

    pub(crate) fn var(mut self, name: &str, value: &str) -> Self {
        self.vars.insert(name.to_owned(), value.to_owned());
        self
    }

    pub(crate) fn program(mut self, name: &str) -> Self {
        self.programs.insert(name.to_owned());
        self
    }

    pub(crate) fn process(mut self, name: &str) -> Self {
        self.processes.insert(name.to_owned());
        self
    }

    pub(crate) fn bus_name(mut self, name: &str) -> Self {
        self.bus_names.insert(name.to_owned());
        self
    }

    pub(crate) fn path(mut self, path: &str) -> Self {
        self.paths.insert(PathBuf::from(path));
        self
    }

    /// An X11 session on `:0` whose server answers with `facts`.
    pub(crate) fn x11(mut self, facts: X11Facts) -> Self {
        self.x11 = Some(facts);
        self.var("DISPLAY", ":0")
    }

    /// A Wayland session on `wayland-1` whose compositor advertises
    /// `globals`.
    pub(crate) fn wayland(mut self, globals: &[&str]) -> Self {
        self.wayland_globals = Some(globals.iter().map(|g| (*g).to_owned()).collect());
        self.var("WAYLAND_DISPLAY", "wayland-1")
            .var("XDG_RUNTIME_DIR", "/run/user/1000")
    }

    /// A portal exporting the wallpaper interface, served by `backends`.
    pub(crate) fn portal(mut self, backends: &[&str], registry: bool) -> Self {
        self.portal = Some(PortalFacts {
            wallpaper: true,
            registry,
            wallpaper_backends: backends.iter().map(|b| (*b).to_owned()).collect(),
        });
        self
    }

    pub(crate) fn running(mut self, cmdline: &[&str]) -> Self {
        self.cmdlines
            .push(cmdline.iter().map(|a| (*a).to_owned()).collect());
        self
    }
}

impl Session for FakeSession {
    fn var(&self, name: &str) -> Option<String> {
        self.vars
            .get(name)
            .filter(|value| !value.trim().is_empty())
            .cloned()
    }

    fn on_path(&self, program: &str) -> bool {
        self.everything || self.programs.contains(program)
    }

    fn process_running(&self, name: &str) -> bool {
        self.everything || self.processes.contains(name)
    }

    fn bus_name_owned(&self, name: &str) -> bool {
        self.bus_names.contains(name)
    }

    fn path_exists(&self, path: &Path) -> bool {
        self.paths.contains(path)
    }

    fn x11(&self) -> Option<X11Facts> {
        self.x11.clone()
    }

    fn wayland_globals(&self) -> Option<Vec<String>> {
        self.wayland_globals.clone()
    }

    fn processes_named(&self, name: &str) -> Vec<Vec<String>> {
        self.cmdlines
            .iter()
            .filter(|cmdline| cmdline.first().is_some_and(|first| first.ends_with(name)))
            .cloned()
            .collect()
    }

    fn wallpaper_dir(&self) -> Option<PathBuf> {
        Some(PathBuf::from(WALLPAPER_DIR))
    }

    fn portal(&self) -> Option<PortalFacts> {
        self.portal.clone()
    }
}

/// Where the fabricated sessions' app publishes.
pub(crate) const WALLPAPER_DIR: &str = "/home/t/.local/share/SunlitEarth/wallpaper";
