//! The auto-refresh controls: the check box and the interval, the engine's
//! schedule they set, and the tray's mark.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use slint::ComponentHandle;
use tracing::info;

use sunlit_core::config::{self, AppConfig};
use sunlit_core::engine::EngineCommand;

use crate::MainWindow;
use crate::convert::slider_u32;
use crate::engine_client::EngineLink;
use crate::time_bar::push_params;
use crate::window_bridge::read_config_from_window;

/// How long the auto-refresh interval must sit still before it is written.
///
/// A drag is written when the handle is released, and the keyboard's arrows,
/// Home and End release too. What has no release at all is the accessibility
/// action a screen reader drives, which every Slint style routes straight to
/// `changed`, so without this the value would reach the engine and never reach
/// the disk.
const AUTO_REFRESH_SAVE_DELAY: Duration = Duration::from_secs(1);

/// What the auto-refresh callbacks keep between calls. Load-defaults and reset
/// change the setting without calling them, and bring it up to date through
/// [`AUTO_REFRESH`].
struct AutoRefreshControls {
    tray: Option<Rc<crate::TrayIcon>>,
    /// What the window last showed, which tells switching the auto-refresh on
    /// from changing the interval of a running one.
    enabled: Cell<bool>,
    /// Holds an interval that is not saved yet.
    save_timer: slint::Timer,
}

thread_local! {
    /// The registered controls, which the window's callbacks own.
    static AUTO_REFRESH: RefCell<Weak<AutoRefreshControls>> = const { RefCell::new(Weak::new()) };
}

impl AutoRefreshControls {
    /// Take over what the window shows, and drop an interval still waiting to
    /// be saved: the caller's change either saves it or replaces it.
    ///
    /// :returns: whether the auto-refresh was on before
    fn follow(&self, window: &MainWindow) -> bool {
        self.save_timer.stop();
        let enabled = window.get_auto_refresh_enabled();
        if let Some(tray) = &self.tray {
            tray.set_auto_refresh_enabled(enabled);
        }
        self.enabled.replace(enabled)
    }
}

/// Wire the auto-refresh controls to the engine's scheduler and the tray mark.
///
/// Two callbacks, because the interval slider reports every pixel of a drag:
/// the schedule follows the handle, and the config file is written once, when
/// the change is settled. A change that never settles because nothing released
/// the handle is written by [`AUTO_REFRESH_SAVE_DELAY`]'s timer instead, since
/// closing the window saves the geometry and not the settings.
pub fn register_auto_refresh_callback(
    window: &MainWindow,
    link: &EngineLink,
    config: &AppConfig,
    tray: Option<Rc<crate::TrayIcon>>,
) {
    let controls = Rc::new(AutoRefreshControls {
        tray,
        enabled: Cell::new(config.auto_refresh_enabled),
        save_timer: slint::Timer::default(),
    });
    AUTO_REFRESH.with(|slot| *slot.borrow_mut() = Rc::downgrade(&controls));

    let window_weak = window.as_weak();
    let engine = link.clone();
    let settled = Rc::clone(&controls);
    window.on_auto_refresh_changed(move || {
        let Some(win) = window_weak.upgrade() else {
            return;
        };
        let was_enabled = settled.follow(&win);
        send_auto_refresh(&engine, &win);

        if win.get_auto_refresh_enabled() && !was_enabled {
            info!("auto-refresh: immediate refresh on enable");
            push_params(&win, &engine);
            engine.send(EngineCommand::RenderWallpaperNow);
        }

        config::save_config(&read_config_from_window(&win, &engine));
    });

    let window_weak = window.as_weak();
    let engine = link.clone();
    window.on_auto_refresh_interval_moved(move || {
        let Some(win) = window_weak.upgrade() else {
            return;
        };
        send_auto_refresh(&engine, &win);

        let deferred_window = window_weak.clone();
        let deferred_engine = engine.clone();
        controls.save_timer.start(
            slint::TimerMode::SingleShot,
            AUTO_REFRESH_SAVE_DELAY,
            move || {
                if let Some(win) = deferred_window.upgrade() {
                    config::save_config(&read_config_from_window(&win, &deferred_engine));
                }
            },
        );
    });
}

/// Tell the engine what the auto-refresh controls now say.
fn send_auto_refresh(engine: &EngineLink, window: &MainWindow) {
    let interval_minutes = u64::from(slider_u32(window.get_auto_refresh_interval().max(1.0)));
    engine.send(EngineCommand::SetAutoRefresh {
        enabled: window.get_auto_refresh_enabled(),
        interval: Duration::from_mins(interval_minutes),
    });
}

/// Bring the engine and the controls up to date with a window whose settings
/// were replaced as a whole, which calls none of the callbacks above.
pub(crate) fn follow_window(window: &MainWindow, engine: &EngineLink) {
    send_auto_refresh(engine, window);
    if let Some(controls) = AUTO_REFRESH.with(|slot| slot.borrow().upgrade()) {
        controls.follow(window);
    }
}
