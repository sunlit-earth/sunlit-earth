//! The program itself: the entry point every mode goes through, and the
//! windowed and tray-mode run that most of them end in.

use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use clap::Parser;
use slint::ComponentHandle;
use tracing::{debug, error, info, warn};

use sunlit_core::assets::texture_loader;
use sunlit_core::config::{self, AppConfig};
use sunlit_core::display;
use sunlit_core::engine::{self, EngineCommand, EngineHandle};
use sunlit_core::renderer;

use crate::MainWindow;
use crate::cli::{Cli, Commands, Mode, TrayStart};
use crate::displays;
use crate::engine_client::{self, EngineLink};
use crate::headless::{run_displays, run_render};
use crate::logging::init_logging;
use crate::startup::{effective_texture_resolution, engine_config, quality_tier};
use crate::ui_callbacks;

/// The app id a Wayland compositor matches the window to its desktop entry by.
///
/// The basename of `assets/linux/sunlit-earth.desktop`, which is also its
/// `StartupWMClass`, so an X11 task manager and a Wayland one find the same
/// entry.
#[cfg(any(test, all(unix, not(target_os = "macos"))))]
const APP_ID: &str = "sunlit-earth";

/// How often the app checks whether a window handle exists yet, and how many
/// times before it gives up: the windowing signal then answers `other`, and the
/// second placement on macOS leaves the window where it was created.
const WINDOW_HANDLE_POLL: Duration = Duration::from_millis(50);
const WINDOW_HANDLE_ATTEMPTS: u32 = 100;

/// How long the auto-refresh interval must sit still before it is written.
///
/// A drag is written when the handle is released, and the keyboard's arrows,
/// Home and End release too. What has no release at all is the accessibility
/// action a screen reader drives, which every Slint style routes straight to
/// `changed`, so without this the value would reach the engine and never reach
/// the disk.
const AUTO_REFRESH_SAVE_DELAY: Duration = Duration::from_secs(1);

/// Parse the command line, install logging, and run whichever mode was asked
/// for.
///
/// The binary is a `main` over this and the console attach that has to happen
/// before it; everything else about the program lives in the library, where the
/// tests can reach it.
pub fn run() -> ExitCode {
    let cli = Cli::parse();
    let _guards = init_logging(cli.log_level.as_deref());
    info!("sunlit earth v{}", env!("CARGO_PKG_VERSION"));

    if matches!(cli.tray_start, TrayStart::Hidden) && matches!(cli.mode, Mode::Window) {
        eprintln!("error: --tray-start hidden is only valid with --mode tray");
        return ExitCode::from(2);
    }

    debug!(
        software_rendering = cli.software_rendering,
        texture_resolution = ?cli.texture_resolution,
        textures_dir = ?cli.textures_dir,
        log_level = ?cli.log_level,
        mode = ?cli.mode,
        tray_start = ?cli.tray_start,
        ipc_socket = ?cli.ipc_socket,
        "parsed CLI arguments"
    );

    let config = match &cli.command {
        Some(Commands::Render {
            config: Some(path), ..
        }) => config::load_config_from(path),
        _ => config::load_and_upgrade_config(),
    };

    match &cli.command {
        Some(Commands::Render {
            output,
            width,
            height,
            ..
        }) => {
            let (output, width, height) = (output.clone(), *width, *height);
            run_render(&cli, &config, &output, width, height)
        }
        Some(Commands::Displays { out }) => {
            let out = out.clone();
            run_displays(&cli, &config, out.as_deref())
        }
        None => {
            // Single-instance enforcement (tray mode only), before the window
            // and the GPU device exist. Returning from `main` rather than
            // exiting in place drops the logging guard, which is what flushes
            // the message below to stderr.
            let instance = if matches!(cli.mode, Mode::Tray) {
                let mutex_name = match &cli.ipc_socket {
                    Some(name) => format!("sunlit-earth-{name}"),
                    None => crate::tray::APP_INSTANCE.to_string(),
                };
                match crate::tray::acquire_single_instance(&mutex_name) {
                    crate::tray::InstanceCheck::AlreadyRunning => {
                        second_launch(&mutex_name, cli.tray_start);
                        return ExitCode::SUCCESS;
                    }
                    crate::tray::InstanceCheck::OlderVersionRunning => {
                        older_version_running(
                            cli.tray_start,
                            "it holds the guard's name from before the per-user part",
                        );
                        return ExitCode::SUCCESS;
                    }
                    crate::tray::InstanceCheck::Alone(guard) => Some(Instance {
                        name: mutex_name,
                        _guard: guard,
                    }),
                }
            } else {
                None
            };
            run_app(cli, &config, instance)
        }
    }
}

/// The single-instance guard this run holds, and the name it holds it under.
struct Instance {
    name: String,
    /// Held for the whole run: dropping it lets another instance start.
    _guard: crate::tray::InstanceGuard,
}

/// Hand a launch that found the guard taken over to the running instance, or
/// stay quiet when it was asked to start hidden.
fn second_launch(instance: &str, tray_start: TrayStart) {
    use crate::activation::SecondLaunch;
    match crate::activation::second_launch(instance, matches!(tray_start, TrayStart::Hidden)) {
        SecondLaunch::StayedQuiet => info!(
            "another instance is already running and this launch asked to start hidden, so it leaves that one alone"
        ),
        SecondLaunch::HandedOver(pid) => {
            info!(
                "another instance is already running (pid {pid}), so its window was asked to show"
            );
        }
        SecondLaunch::OlderVersion(e) => older_version_running(tray_start, &e),
        SecondLaunch::Unreachable(e) => {
            info!(
                "another instance is already running, but it could not be asked to show its window: {e}"
            );
        }
    }
}

/// Tell the user that an older version is running and this launch did not
/// start, in a window of its own, unless it was asked to start hidden.
///
/// Returns once the window is closed.
///
/// :param `tray_start`: how this launch was asked to start
/// :param why: what showed that the running instance is an older version
fn older_version_running(tray_start: TrayStart, why: &str) {
    info!(
        "another instance is already running, an older version that cannot be asked to show its window: {why}"
    );
    if matches!(tray_start, TrayStart::Hidden) {
        return;
    }
    let window = match crate::activation::older_version_window() {
        Ok(window) => window,
        Err(e) => {
            error!("no window could be created to say so: {e}");
            return;
        }
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    if let Err(e) = slint::set_xdg_app_id(APP_ID) {
        warn!("the app id could not be set: {e}");
    }
    if let Err(e) = crate::window_state::show_at_startup(&window, false) {
        error!("the window that says so could not be shown: {e}");
        return;
    }
    crate::ipc::signal("older_version_notice");
    if let Err(e) = slint::run_event_loop() {
        error!("the event loop failed: {e}");
    }
}

/// Set up the UI models and register every callback.
///
/// `texture_resolution` is what the engine started with, which is the config
/// value unless `--texture-resolution` overrode it.
fn init_ui(
    window: &MainWindow,
    config: &AppConfig,
    texture_resolution: u32,
    link: &EngineLink,
    screens: &displays::SharedMonitors,
) {
    let aa_labels: Vec<slint::SharedString> = link
        .aa_labels()
        .iter()
        .map(|label| slint::SharedString::from(label.as_str()))
        .collect();
    window.set_aa_options(slint::ModelRc::new(slint::VecModel::from(aa_labels)));

    let texture_labels: Vec<slint::SharedString> = renderer::TEXTURE_LABELS
        .iter()
        .map(|name| slint::SharedString::from(*name))
        .collect();
    window.set_texture_options(slint::ModelRc::new(slint::VecModel::from(texture_labels)));

    let resolution_labels: Vec<slint::SharedString> = config::TEXTURE_RESOLUTIONS
        .iter()
        .map(|w| slint::SharedString::from(w.to_string()))
        .collect();
    window.set_texture_resolution_options(slint::ModelRc::new(slint::VecModel::from(
        resolution_labels,
    )));

    let monitors = displays::monitors_of(screens);
    displays::apply_models_to_window(window, &monitors);
    displays::apply_diagram_to_window(window, &monitors, config.anchor().as_deref());

    ui_callbacks::register_color_text(window);
    ui_callbacks::apply_config_to_window(window, config);
    ui_callbacks::set_combobox_indices(
        &window.as_weak(),
        ui_callbacks::ComboIndices::of(
            config,
            link.aa_counts(),
            texture_resolution,
            &displays::screen_ids(&monitors),
        ),
    );

    ui_callbacks::register_change_callbacks(window, link);
    ui_callbacks::register_mouse_callbacks(window, link);
    crate::time_bar::register(window, link);
    ui_callbacks::register_action_callbacks(window, link, screens);
    ui_callbacks::register_display_callbacks(window, link, screens);
    crate::export::register(window, link, screens);
    crate::update::start(window, config.update_check_enabled);
}

/// Wire the auto-refresh controls to the engine's scheduler and the tray mark.
///
/// Two callbacks, because the interval slider reports every pixel of a drag:
/// the schedule follows the handle, and the config file is written once, when
/// the change is settled. A change that never settles because nothing released
/// the handle is written by [`AUTO_REFRESH_SAVE_DELAY`]'s timer instead, since
/// closing the window saves the geometry and not the settings.
fn register_auto_refresh_callback(
    window: &MainWindow,
    link: &EngineLink,
    config: &AppConfig,
    tray: Option<std::rc::Rc<crate::TrayIcon>>,
) {
    let save_timer = std::rc::Rc::new(slint::Timer::default());

    let window_weak = window.as_weak();
    let engine = link.clone();
    let prev_enabled = std::cell::Cell::new(config.auto_refresh_enabled);
    let settled = std::rc::Rc::clone(&save_timer);
    window.on_auto_refresh_changed(move || {
        let Some(win) = window_weak.upgrade() else {
            return;
        };
        let enabled = win.get_auto_refresh_enabled();
        let was_enabled = prev_enabled.replace(enabled);

        // Keep the tray's mark in step with the main window.
        if let Some(tray) = tray.as_ref() {
            crate::tray::follow_auto_refresh(tray, enabled);
        }

        send_auto_refresh(&engine, &win);

        if enabled && !was_enabled {
            info!("auto-refresh: immediate refresh on enable");
            engine.push_params(&win);
            engine.send(EngineCommand::RenderWallpaperNow);
        }

        // What this writes covers anything the timer below was still holding.
        settled.stop();
        config::save_config(&ui_callbacks::read_config_from_window(&win, &engine));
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
        save_timer.start(
            slint::TimerMode::SingleShot,
            AUTO_REFRESH_SAVE_DELAY,
            move || {
                if let Some(win) = deferred_window.upgrade() {
                    config::save_config(&ui_callbacks::read_config_from_window(
                        &win,
                        &deferred_engine,
                    ));
                }
            },
        );
    });
}

/// Tell the engine what the auto-refresh controls now say.
fn send_auto_refresh(engine: &EngineLink, window: &MainWindow) {
    let interval_minutes = u64::from(ui_callbacks::slider_u32(
        window.get_auto_refresh_interval().max(1.0),
    ));
    engine.send(EngineCommand::SetAutoRefresh {
        enabled: window.get_auto_refresh_enabled(),
        interval: Duration::from_mins(interval_minutes),
    });
}

/// Run the windowed or tray-mode application.
///
/// The order of the steps below is the whole of this function, and every one of
/// them has something before it that it cannot be moved ahead of. Each helper's
/// own doc says which, so a reader who wants to reorder meets the reason first.
///
/// `instance` holds the single-instance mutex in tray mode; it is acquired in
/// `main` so a second instance can exit before creating a window or a GPU
/// device.
#[expect(
    clippy::needless_pass_by_value,
    reason = "run_app owns the run: the single-instance guard is dropped when it returns"
)]
fn run_app(cli: Cli, config: &AppConfig, instance: Option<Instance>) -> ExitCode {
    texture_loader::register_jxl_hook();
    debug!("registered JXL decoding hook");
    sunlit_core::wgpu_init::without_validation();

    // Ahead of the window and the engine: a name the platform refuses, or one
    // another instance is already holding, is an answer worth having before the
    // adapter is selected and every texture decoded rather than six seconds
    // after. The app runs without the control channel either way.
    let ipc = cli.ipc_socket.as_deref().and_then(|name| {
        info!("binding the IPC socket {name}");
        crate::ipc::bind(name)
            .inspect_err(|e| warn!("{e}; carrying on without IPC"))
            .ok()
    });
    // Bound as early for the same reason, and so a second launch that comes
    // while this one starts connects at once and waits for the answer.
    let activation = instance.as_ref().and_then(|instance| {
        crate::activation::bind(&instance.name)
            .inspect_err(|e| warn!("{e}; a second launch will not reach this one"))
            .ok()
    });

    let Ok(window) = MainWindow::new().inspect_err(|e| error!("no window could be created: {e}"))
    else {
        return ExitCode::FAILURE;
    };
    window.set_version(env!("CARGO_PKG_VERSION").into());
    sunlit_core::memory::log_memory_usage("after window creation");
    // After the window exists, because that is what brings the platform up and
    // the call has nowhere to put the id before it, and before the window is
    // shown, because that is when winit reads it.
    #[cfg(all(unix, not(target_os = "macos")))]
    if let Err(e) = slint::set_xdg_app_id(APP_ID) {
        warn!(
            "the app id could not be set, so a Wayland task manager may not match the window to its desktop entry: {e}"
        );
    }

    // One monitor list for the whole window: the Displays group's callbacks read
    // it, and the engine's `MonitorsChanged` event replaces it.
    let screens = displays::shared_monitors();
    // The query the main window and the preview's framing start from. The
    // engine re-queries on every publish and announces a layout that moved,
    // which is what replaces this list; `None` is a platform with no way to ask,
    // which leaves the Displays group with nothing to show and hides it, and
    // frames the preview on its own height.
    displays::set_monitors(&screens, display::monitors().unwrap_or_default());
    let Some(running) = start_engine(&cli, config, &window, &screens) else {
        return ExitCode::FAILURE;
    };
    let Running {
        engine,
        link,
        display_watch,
        first_refresh,
    } = running;

    init_ui(
        &window,
        config,
        effective_texture_resolution(&cli, config),
        &link,
        &screens,
    );
    let about = crate::about::AboutController::default();
    about.register_main_window_callback(&window);
    crate::window_state::register_main_window(&window, &link);
    crate::window_state::register_other_window(about.visibility());
    crate::activation::register_version_notice(&window);
    crate::menu::wire(&window);
    crate::autostart::ui::register(&window);
    {
        let window_weak = window.as_weak();
        let link = link.clone();
        crate::window_state::install_reopen_handler(move || {
            if let Some(win) = window_weak.upgrade() {
                crate::activation::activate(&win, &link, &crate::activation::Launch::default());
            }
        });
    }

    // Answered from here on, before the tray wait below, so a second launch
    // during the wait completes its exchange at once. Its activation runs once
    // the event loop does, after the deferred hide of a hidden start.
    let _activation_thread =
        activation.and_then(|listener| serve_activation(listener, &window, &link));

    // Only when starting hidden, so a launch from the app menu is not slowed.
    #[cfg(target_os = "linux")]
    if matches!(cli.mode, Mode::Tray) && matches!(cli.tray_start, TrayStart::Hidden) {
        crate::tray::wait_for_tray_host();
    }

    let tray = install_tray_and_geometry(
        &window,
        &link,
        &about,
        config,
        matches!(cli.mode, Mode::Tray),
    );
    // After the tray, so the first read reaches its item too.
    crate::autostart::ui::refresh(&window);
    // A session with no tray host leaves the window as the only way to reach
    // the app, so from here on this run is a windowed one: the close button
    // ends it and the window is shown whatever `--tray-start` asked for.
    let use_tray = tray.is_some();
    if use_tray {
        debug!("startup mode: tray");
    } else {
        debug!("startup mode: windowed");
    }

    // The engine started from the config; push once more so anything the UI
    // clamped on the way in (day-of-year, year index) reaches it too.
    link.push_params(&window);

    let viewport_timer = crate::viewport::wire(&window, &link, quality_tier(&cli, config));
    let startup_refresh_timer = start_startup_refresh_timer(&link, first_refresh);
    register_close_handler(&window, &link, use_tray);

    // The socket taken at the top of this function starts being answered here,
    // now that there is a window and an engine to answer for.
    let _ipc_thread = ipc.and_then(|listener| {
        listener
            .serve(window.as_weak(), link.clone())
            .inspect_err(|e| warn!("{e}; carrying on without IPC"))
            .ok()
    });

    let _instance = instance;
    let status = run_event_loop(&window, &link, use_tray, cli.tray_start);

    tear_down(
        engine,
        display_watch,
        viewport_timer,
        startup_refresh_timer,
        tray,
    );
    status
}

/// Answer second launches by showing this window.
///
/// The activation runs from a zero timer posted to the event loop, so a launch
/// that arrives while a hidden start is still coming up is shown after the
/// deferred hide rather than before it.
fn serve_activation(
    listener: crate::activation::ActivationListener,
    window: &MainWindow,
    link: &EngineLink,
) -> Option<std::thread::JoinHandle<()>> {
    let window_weak = window.as_weak();
    let link = link.clone();
    listener
        .serve(move |launch| {
            let window_weak = window_weak.clone();
            let link = link.clone();
            let posted = slint::invoke_from_event_loop(move || {
                slint::Timer::single_shot(Duration::ZERO, move || {
                    if let Some(win) = window_weak.upgrade() {
                        crate::activation::activate(&win, &link, &launch);
                    }
                });
            });
            if let Err(e) = posted {
                warn!("a second launch could not reach the event loop: {e}");
            }
        })
        .inspect_err(|e| warn!("{e}; a second launch will not reach this one"))
        .ok()
}

/// What a started engine leaves the rest of the run holding.
struct Running {
    engine: EngineHandle,
    link: EngineLink,
    /// `None` on a platform with no way to watch for a layout change, which is
    /// a nudge missing rather than a feature: the monitor list is re-queried on
    /// every publish regardless.
    display_watch: Option<display::watch::Watcher>,
    /// Fires once, when the textures behind the first wallpaper have arrived.
    /// `None` when auto-refresh is off at startup, and then nothing waits.
    first_refresh: Option<crossbeam_channel::Receiver<()>>,
}

/// Start the engine against this window, and the display watcher against the
/// engine.
///
/// After the window, which the event callback needs, and before the UI
/// callbacks, which need the engine. That cycle is what decides the shape here:
/// the callback is built first and moved into the config, so the engine can be
/// started from inside this function and everything it produces handed back at
/// once.
///
/// `None` is a renderer that could not start, which ends the run.
fn start_engine(
    cli: &Cli,
    config: &AppConfig,
    window: &MainWindow,
    screens: &displays::SharedMonitors,
) -> Option<Running> {
    let auto_refresh_at_startup = config.auto_refresh_enabled;
    let startup_refresh_done = Arc::new(AtomicBool::new(!auto_refresh_at_startup));
    let refresh_flag = Arc::clone(&startup_refresh_done);
    let (refresh_tx, refresh_rx) = crossbeam_channel::bounded::<()>(1);
    let on_event = engine_client::event_forwarder(window, screens, move || {
        if !refresh_flag.swap(true, Ordering::SeqCst) {
            let _ = refresh_tx.try_send(());
        }
    });

    let mut engine_config = engine_config(cli, config, (800, 600), true);
    engine_config.on_event = on_event;
    engine_config.monitors = displays::monitors_of(screens);
    crate::export::CLOUDS
        .has_source
        .store(engine_config.cloud.is_some(), Ordering::Relaxed);
    let engine: EngineHandle = match engine::start(engine_config) {
        Ok(engine) => engine,
        Err(e) => {
            // The window that would have carried this message is never shown,
            // so the console is the only place left to put it. A release build
            // attaches the parent's console at startup for exactly this.
            error!("the renderer could not start: {e}");
            eprintln!("sunlit earth: the renderer could not start: {e}");
            if !cli.software_rendering {
                eprintln!("try --software-rendering if this machine has no usable GPU driver");
            }
            return None;
        }
    };
    window.set_renderer_info(engine.adapter_info().into());

    // The display watcher's one consumer is the engine, and its condition is
    // "always": it runs from here until the teardown, whether or not a window
    // is shown. A hint is a nudge and nothing more, so a session that cannot be
    // watched, one with no `DISPLAY` among them, leaves the app exactly as it
    // was, with the monitor list re-queried on every publish.
    let hint_tx = engine.sender();
    let display_watch = display::watch::start(Arc::new(move || {
        let _ = hint_tx.send(EngineCommand::DisplaysChanged);
    }));

    let quality = quality_tier(cli, config);
    let (aa_labels, aa_counts) =
        renderer::build_aa_options(engine.supported_sample_counts(), quality.max_sample_count());
    let link = EngineLink::new(engine.sender(), aa_labels, aa_counts);
    // The window is about to show the override, and a save must not write it.
    link.set_resolution_is_one_run_only(cli.texture_resolution.is_some());

    Some(Running {
        engine,
        link,
        display_watch,
        first_refresh: auto_refresh_at_startup.then_some(refresh_rx),
    })
}

/// Put the tray icon in the tray, wire the auto-refresh controls, and place the
/// window where it was left.
///
/// The tray is a top-level Slint component of its own and has to exist before
/// the auto-refresh callback, which is why the two are one step: the callback
/// keeps the tray's checkmark and the window's checkbox in step, and cannot do
/// that for a tray that is not there yet.
///
/// The geometry restore is the third step and has no such constraint. It has to
/// happen before the window is shown, which `run_event_loop` does several steps
/// later, and nothing else here reads or writes a position or a size; it sits
/// in this helper because it is the last thing the stored config decides. The
/// geometry is the saved one fitted to the screen its title bar is on, and on
/// macOS that fitted position goes on again once the system window exists
/// ([`PLACES_AGAIN_ONCE_CREATED`]).
///
/// `None` is a session with no tray host, or `--mode window`, and the caller
/// reads it as "this run is a windowed one".
fn install_tray_and_geometry(
    window: &MainWindow,
    link: &EngineLink,
    about: &crate::about::AboutController,
    config: &AppConfig,
    use_tray: bool,
) -> Option<std::rc::Rc<crate::TrayIcon>> {
    let tray = if use_tray {
        crate::tray::create_tray(window, link, about).map(std::rc::Rc::new)
    } else {
        None
    };
    register_auto_refresh_callback(window, link, config, tray.clone());
    if let Some((x, y, w, h)) = config::validated_window_geometry(config) {
        let position = slint::PhysicalPosition::new(x, y);
        window.window().set_position(position);
        window.window().set_size(slint::PhysicalSize::new(w, h));
        if PLACES_AGAIN_ONCE_CREATED {
            place_once_created(window.as_weak(), position, 0);
        }
    }
    debug!("loaded config from disk");
    tray
}

/// Whether the saved position goes on the window a second time once the
/// system window exists.
///
/// The saved position is the frame's top-left (`outer_position`). Before the
/// window exists Slint hands a position to winit as the creation position,
/// which winit on macOS takes as the content's top-left and puts the title bar
/// above, so every save and restart would move the window up by one title bar.
/// On the live window Slint calls `set_outer_position`, which on macOS goes
/// through `setFrameOrigin` and places the frame itself. Windows and X11 take
/// the frame's top-left both ways, and Wayland places windows itself.
const PLACES_AGAIN_ONCE_CREATED: bool = cfg!(target_os = "macos");

/// What one look at the window decides for the saved position's second
/// placement.
#[derive(Debug, PartialEq, Eq)]
enum Placement {
    Place,
    Wait,
    GiveUp,
}

/// :param `window_exists`: whether the system window exists yet
/// :param attempt: how many looks came before this one
/// :returns: what this look does
fn placement(window_exists: bool, attempt: u32) -> Placement {
    if window_exists {
        Placement::Place
    } else if attempt + 1 < WINDOW_HANDLE_ATTEMPTS {
        Placement::Wait
    } else {
        Placement::GiveUp
    }
}

/// Set the saved position on the window again as soon as the system window
/// exists.
///
/// On macOS Slint creates it on the event loop's first turns, hidden or shown,
/// so with `--tray-start hidden` the frame is in place before the tray first
/// shows it.
/// The handle is what tells: Slint has one only while the system window
/// exists.
///
/// :param window: the main window
/// :param position: the restored position, the frame's top-left, after the
///     fit to the screen
/// :param attempt: how many looks came before this one
fn place_once_created(
    window: slint::Weak<MainWindow>,
    position: slint::PhysicalPosition,
    attempt: u32,
) {
    use raw_window_handle::HasWindowHandle;
    let delay = if attempt == 0 {
        Duration::ZERO
    } else {
        WINDOW_HANDLE_POLL
    };
    slint::Timer::single_shot(delay, move || {
        let Some(win) = window.upgrade() else {
            return;
        };
        let exists = win.window().window_handle().window_handle().is_ok();
        match placement(exists, attempt) {
            Placement::Place => {
                debug!(
                    x = position.x,
                    y = position.y,
                    "placing the window's frame at the saved position"
                );
                win.window().set_position(position);
            }
            Placement::Wait => place_once_created(window, position, attempt + 1),
            Placement::GiveUp => {
                warn!("the window was never created, so its saved position was not placed again");
            }
        }
    });
}

/// Hold the first unattended wallpaper update back until the textures are in.
///
/// After the engine, whose event callback owns the other end of
/// `first_refresh`. Without the wait the first publish of a run would be the
/// procedural grid, since the engine is ready long before the surface is. The
/// cloud layer is not waited for here: the engine's publish holds for its
/// first answer itself.
fn start_startup_refresh_timer(
    link: &EngineLink,
    first_refresh: Option<crossbeam_channel::Receiver<()>>,
) -> std::rc::Rc<slint::Timer> {
    let startup_refresh_timer = std::rc::Rc::new(slint::Timer::default());
    let Some(first_refresh) = first_refresh else {
        return startup_refresh_timer;
    };

    let engine_link = link.clone();
    let timer = std::rc::Rc::clone(&startup_refresh_timer);
    startup_refresh_timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(200),
        move || {
            if first_refresh.try_recv().is_ok() {
                info!("auto-refresh: initial wallpaper update on startup");
                engine_link.send(EngineCommand::AutoRefreshNow);
                timer.stop();
            }
        },
    );
    startup_refresh_timer
}

/// Decide what the window's close button does.
///
/// After the tray, because `use_tray` is what the tray host answered rather
/// than what `--mode` asked for: a session with no tray must not hide the only
/// window the app has.
fn register_close_handler(window: &MainWindow, link: &EngineLink, use_tray: bool) {
    if use_tray {
        let window_weak = window.as_weak();
        let engine_link = link.clone();
        window.window().on_close_requested(move || {
            if let Some(win) = window_weak.upgrade() {
                crate::menu::save_geometry(&win);
                crate::full_screen::leave(&win);
            }
            debug!("main window hidden (minimized to tray)");
            sunlit_core::memory::log_memory_usage("after window hidden");
            // Slint does the hiding for us once this answers.
            crate::window_state::hidden(&engine_link);
            slint::CloseRequestResponse::HideWindow
        });
    } else {
        let window_weak = window.as_weak();
        window.window().on_close_requested(move || {
            debug!("window closed, quitting");
            if let Some(win) = window_weak.upgrade() {
                crate::menu::quit(&win);
            }
            slint::CloseRequestResponse::KeepWindowShown
        });
    }
}

/// Take the run down, in the one order that works.
///
/// After the event loop has returned. The engine goes first because it owns the
/// GPU device and shutting it down is an ordinary join on a worker thread; the
/// display watcher second, so a hint that arrives during the teardown still has
/// an engine to reach; the timers and the tray last, because they hold clones
/// of the link the two above were reached through.
fn tear_down(
    engine: EngineHandle,
    display_watch: Option<display::watch::Watcher>,
    viewport_timer: slint::Timer,
    startup_refresh_timer: std::rc::Rc<slint::Timer>,
    tray: Option<std::rc::Rc<crate::TrayIcon>>,
) {
    sunlit_core::memory::log_memory_usage("before exit");

    engine.shutdown();
    crate::export::shutdown();
    crate::update::shut_down();
    if let Some(watcher) = display_watch {
        watcher.stop();
    }
    drop(viewport_timer);
    drop(startup_refresh_timer);
    drop(tray);

    debug!("exiting");
}

/// Announce which window system the window is a client of, once its handle
/// exists.
///
/// The handle appears only after the event loop has run following `show()`, so
/// this asks from a timer and asks again until it answers.
fn report_windowing(window: slint::Weak<MainWindow>, attempt: u32) {
    use raw_window_handle::HasWindowHandle;
    let delay = if attempt == 0 {
        Duration::ZERO
    } else {
        WINDOW_HANDLE_POLL
    };
    slint::Timer::single_shot(delay, move || {
        let Some(win) = window.upgrade() else {
            return;
        };
        let answer = win
            .window()
            .window_handle()
            .window_handle()
            .map(|handle| crate::ipc::Windowing::of(handle.as_raw()));
        let windowing = match answer {
            Ok(windowing) => windowing,
            Err(_) if attempt + 1 < WINDOW_HANDLE_ATTEMPTS => {
                report_windowing(window, attempt + 1);
                return;
            }
            Err(e) => {
                warn!("the window has no handle to read its window system from: {e}");
                crate::ipc::Windowing::Other
            }
        };
        info!(
            windowing = windowing.name(),
            "the window is a {} client",
            windowing.name()
        );
        crate::ipc::signal(&windowing.line());
    });
}

/// Show the window and run the event loop until something quits it.
///
/// Both steps answer with a `PlatformError` when the session has no display
/// server or no usable backend, which is a message for the user rather than a
/// backtrace. The caller tears the engine down either way.
fn run_event_loop(
    window: &MainWindow,
    link: &EngineLink,
    use_tray: bool,
    tray_start: TrayStart,
) -> ExitCode {
    let hides_at_once = use_tray && matches!(tray_start, TrayStart::Hidden);
    if let Err(e) = crate::window_state::show_at_startup(window, hides_at_once) {
        error!("the window could not be shown: {e}");
        return ExitCode::FAILURE;
    }
    // Under Wayland the handle can appear only after the first event loop
    // iterations, so with `--tray-start hidden` the retry may read it after the
    // deferred hide below. It is read either way: hiding keeps the handle.
    report_windowing(window.as_weak(), 0);

    // In tray mode with --tray-start hidden, defer the hide to a zero-duration
    // timer so it fires after the event loop is running. Hiding synchronously
    // before run_event_loop_until_quit() causes the loop to exit immediately.
    if hides_at_once {
        let ww = window.as_weak();
        let engine_link = link.clone();
        slint::Timer::single_shot(Duration::ZERO, move || {
            match ww.upgrade() {
                Some(win) => {
                    debug!("hiding window for --tray-start hidden (deferred)");
                    crate::window_state::hide(&win, &engine_link);
                }
                None => crate::window_state::hidden(&engine_link),
            }
            println!("SIGNAL:window_hidden_deferred");
        });
    }

    // Windows asks its top-level windows for permission before a reboot and
    // then tells them the session is ending; a Linux session sends SIGTERM and
    // kills what has not gone. The listener quits the loop, and the ordinary
    // teardown then runs.
    let _session_end =
        crate::session_end::install(Some(crate::session_end::FORCE_EXIT_AFTER), || {
            let _ = slint::invoke_from_event_loop(|| {
                debug!("session end: quitting the event loop");
                slint::quit_event_loop().ok();
            });
        });

    info!("entering event loop");
    if let Err(e) = slint::run_event_loop_until_quit() {
        error!("the event loop stopped: {e}");
        return ExitCode::FAILURE;
    }
    info!("event loop exited");
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::{Placement, placement};

    #[test]
    fn the_saved_position_is_placed_once_the_window_exists_and_the_wait_ends() {
        let waits = (0..u32::MAX)
            .take_while(|&attempt| placement(false, attempt) == Placement::Wait)
            .count();
        let waits = u32::try_from(waits).expect("the wait fits in u32");
        assert!(waits > 0, "the first look waits for a window not yet made");
        assert_eq!(placement(false, waits), Placement::GiveUp);
        for attempt in 0..=waits {
            assert_eq!(placement(true, attempt), Placement::Place, "look {attempt}");
        }
    }

    #[test]
    fn the_app_id_is_the_desktop_entry_it_is_matched_to() {
        let entry = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/linux")
            .join(format!("{}.desktop", super::APP_ID));
        let text =
            std::fs::read_to_string(&entry).unwrap_or_else(|e| panic!("{}: {e}", entry.display()));
        assert!(
            text.lines()
                .any(|line| line.trim() == format!("StartupWMClass={}", super::APP_ID)),
            "the X11 match and the Wayland one name different entries:
{text}"
        );
    }
}
