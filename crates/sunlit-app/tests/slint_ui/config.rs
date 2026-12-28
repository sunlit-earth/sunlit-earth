//! Load Defaults, Revert to Saved, and what a save writes.

use std::cell::RefCell;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use slint::ComponentHandle;
use sunlit_core::config::AppConfig;
use sunlit_core::params::SceneParams;
use sunlit_earth::{
    CameraPositionSettings, CloudSettings, LightingSettings, MainWindow, ui_callbacks,
};

use crate::support::input::let_pass;
use crate::support::window::{
    create_window, fabricated_monitors, saved_with, scratch_user_state, set_longitude, wired_tray,
    wired_window_and_link,
};

/// The button exists, is unique, and invokes its callback. What the app's own
/// callback then does is the test below this one.
#[test]
fn test_load_defaults_fires_a_callback_that_can_reset_the_window() {
    let window = create_window();

    let window_weak = window.as_weak();
    window.on_load_defaults(move || {
        let Some(win) = window_weak.upgrade() else {
            return;
        };
        ui_callbacks::apply_params_to_window(&win, &SceneParams::default());
    });

    window.set_camera_position(CameraPositionSettings {
        longitude: 123.0,
        zoom: 0.99,
        ..window.get_camera_position()
    });
    window.set_lighting(LightingSettings {
        diffuse_shading: false,
        ..window.get_lighting()
    });

    let buttons: Vec<_> =
        ElementHandle::find_by_accessible_label(&window, "Load Defaults").collect();
    assert_eq!(buttons.len(), 1);
    buttons[0].invoke_accessible_default_action();

    let defaults = AppConfig::default();
    approx::assert_relative_eq!(window.get_camera_position().longitude, defaults.longitude);
    approx::assert_relative_eq!(window.get_camera_position().zoom, defaults.zoom);
    assert_eq!(
        window.get_lighting().diffuse_shading,
        defaults.diffuse_shading
    );
}

/// Load-defaults through the callback the app registers, rather than one this
/// test writes.
///
/// `apply_whole_config` is what load-defaults and reset both run, and it is
/// four things at once: the window, the diagram, the two settings the engine
/// holds itself because they are not in `SceneParams`, and the push. The combo
/// indices' second write lands on an event loop this backend does not run; the
/// first, which the push reads, is the next case's.
#[test]
fn test_load_defaults_applies_the_whole_config_the_app_would() {
    use slint::Model;
    use sunlit_core::engine::EngineCommand;

    let window = create_window();
    let (sender, sent) = crossbeam_channel::unbounded();
    let link = sunlit_earth::engine_client::EngineLink::new(
        sender,
        vec!["None".to_owned(), "MSAA".to_owned()],
        vec![1, 8],
    );
    let screens = sunlit_earth::displays::shared_monitors();
    sunlit_earth::displays::set_monitors(&screens, fabricated_monitors());
    sunlit_earth::ui_callbacks::register_action_callbacks(&window, &link, &screens);

    let defaults = sunlit_core::config::AppConfig::default();
    let wanted = sunlit_core::params::SceneParams::from_config(&defaults);
    set_longitude(&window, wanted.camera.longitude + 47.0);
    let mut celestial = window.get_celestial();
    celestial.sky.fov = wanted.sky_fov - 11.0;
    window.set_celestial(celestial);
    window.set_auto_refresh_enabled(!defaults.auto_refresh_enabled);
    link.set_resolution_is_one_run_only(true);

    window.invoke_load_defaults();

    approx::assert_relative_eq!(
        window.get_camera_position().longitude,
        wanted.camera.longitude
    );
    approx::assert_relative_eq!(window.get_celestial().sky.fov, wanted.sky_fov);
    assert_eq!(
        window.get_auto_refresh_enabled(),
        defaults.auto_refresh_enabled,
        "a setting outside SceneParams is put back too"
    );
    assert_eq!(
        window.get_display_tiles().iter().count(),
        fabricated_monitors().len(),
        "the diagram is rebuilt from the shared monitor list"
    );
    assert!(
        !link.resolution_is_one_run_only(),
        "the texture resolution is the user's again once they ask for defaults"
    );

    let sent: Vec<EngineCommand> = sent.try_iter().collect();
    let resolution = sent.iter().find_map(|command| match command {
        EngineCommand::SetTextureResolution(width) => Some(*width),
        _ => None,
    });
    assert_eq!(resolution, Some(defaults.texture_resolution));

    let plan = sent.iter().find_map(|command| match command {
        EngineCommand::SetDisplayPlan { mode, anchor } => Some((*mode, anchor.clone())),
        _ => None,
    });
    assert_eq!(plan, Some((defaults.display_mode, defaults.anchor())));

    let pushed = sent
        .iter()
        .find_map(|command| match command {
            EngineCommand::UpdateParams(params) => Some(params),
            _ => None,
        })
        .expect("the scene the window now holds reaches the engine");
    approx::assert_relative_eq!(pushed.camera.longitude, wanted.camera.longitude);
}

/// The scene load-defaults pushes carries the config's sample count and
/// texture mode, which are rows of two combo boxes, rather than the rows the
/// window was on. Startup sets the rows through the same
/// `set_combobox_indices` before its own push.
#[test]
fn test_load_defaults_pushes_the_configs_combo_rows() {
    use sunlit_core::engine::EngineCommand;

    let window = create_window();
    let (sender, sent) = crossbeam_channel::unbounded();
    let counts = vec![1, 2, 4, 8];
    let link = sunlit_earth::engine_client::EngineLink::new(
        sender,
        counts.iter().map(|count| format!("{count}x")).collect(),
        counts.clone(),
    );
    let screens = sunlit_earth::displays::shared_monitors();
    sunlit_earth::ui_callbacks::register_action_callbacks(&window, &link, &screens);

    let defaults = sunlit_core::config::AppConfig::default();
    let other_count = counts
        .iter()
        .position(|&count| count != defaults.sample_count)
        .expect("a count the defaults do not ask for");
    window.set_aa_index(i32::try_from(other_count).expect("a small index"));
    window.set_texture_index((defaults.texture_index + 1) % 4);

    window.invoke_load_defaults();

    let pushed = sent
        .try_iter()
        .find_map(|command| match command {
            EngineCommand::UpdateParams(params) => Some(params),
            _ => None,
        })
        .expect("load-defaults pushes the window's scene");
    assert_eq!(pushed.sample_count, defaults.sample_count);
    assert_eq!(pushed.texture_index, defaults.texture_index);
}

/// A wired window whose auto-refresh controls run the app's own callbacks,
/// from `saved`, which is also in the config file, and the tray beside it.
fn window_with_auto_refresh(
    saved: &AppConfig,
) -> (
    MainWindow,
    crossbeam_channel::Receiver<sunlit_core::engine::EngineCommand>,
    Rc<sunlit_earth::TrayIcon>,
) {
    let (window, sent, link) = wired_window_and_link();
    sunlit_core::config::save_config(saved);
    ui_callbacks::apply_config_to_window(&window, saved);
    let tray = Rc::new(wired_tray(&window));
    ui_callbacks::register_auto_refresh_callback(&window, &link, saved, Some(Rc::clone(&tray)));
    sent.try_iter().for_each(drop);
    (window, sent, tray)
}

/// The schedule the engine was last told to keep, if any, and how often it
/// was asked for a wallpaper.
fn schedule_and_publishes(
    sent: &crossbeam_channel::Receiver<sunlit_core::engine::EngineCommand>,
) -> (Option<(bool, std::time::Duration)>, usize) {
    use sunlit_core::engine::EngineCommand;
    let mut schedule = None;
    let mut publishes = 0;
    for command in sent.try_iter() {
        match command {
            EngineCommand::SetAutoRefresh { enabled, interval } => {
                schedule = Some((enabled, interval));
            }
            EngineCommand::RenderWallpaperNow => publishes += 1,
            _ => {}
        }
    }
    (schedule, publishes)
}

fn saved_config_text() -> String {
    std::fs::read_to_string(scratch_user_state().join("config.toml")).expect("a saved config")
}

fn auto_refresh_config(enabled: bool, minutes: u32) -> AppConfig {
    AppConfig {
        auto_refresh_enabled: enabled,
        auto_refresh_interval_minutes: minutes,
        ..AppConfig::default()
    }
}

/// Load Defaults and Revert to Saved hand the auto-refresh they put into the
/// window to the engine and the tray as well. They set no wallpaper and leave
/// the config file as it was.
#[test]
fn test_load_defaults_and_revert_apply_the_auto_refresh() {
    let minutes = |config: &AppConfig| {
        std::time::Duration::from_mins(u64::from(config.auto_refresh_interval_minutes))
    };
    let defaults = AppConfig::default();
    let saved = auto_refresh_config(
        !defaults.auto_refresh_enabled,
        defaults.auto_refresh_interval_minutes + 7,
    );
    let (window, sent, tray) = window_with_auto_refresh(&saved);
    let file = saved_config_text();

    window.invoke_load_defaults();
    assert_eq!(
        schedule_and_publishes(&sent),
        (Some((defaults.auto_refresh_enabled, minutes(&defaults))), 0),
        "load defaults"
    );
    assert_eq!(
        tray.get_auto_refresh_enabled(),
        defaults.auto_refresh_enabled
    );

    window.invoke_reset();
    assert_eq!(
        schedule_and_publishes(&sent),
        (Some((saved.auto_refresh_enabled, minutes(&saved))), 0),
        "revert to saved"
    );
    assert_eq!(tray.get_auto_refresh_enabled(), saved.auto_refresh_enabled);

    let_pass(3000);
    assert!(saved_config_text() == file, "an action saved the config");
}

/// Enabling the auto-refresh by hand sets a wallpaper at once and changing
/// the interval of a running one does not, also when Revert to Saved was what
/// turned it off or on before.
#[test]
fn test_the_refresh_on_enable_counts_from_what_revert_left() {
    let (window, sent, _tray) = window_with_auto_refresh(&auto_refresh_config(true, 5));

    sunlit_core::config::save_config(&auto_refresh_config(false, 5));
    window.invoke_reset();
    schedule_and_publishes(&sent);
    window.set_auto_refresh_enabled(true);
    window.invoke_auto_refresh_changed();
    assert_eq!(
        schedule_and_publishes(&sent).1,
        1,
        "enabled by hand after a revert turned it off"
    );

    window.set_auto_refresh_enabled(false);
    window.invoke_auto_refresh_changed();
    sunlit_core::config::save_config(&auto_refresh_config(true, 5));
    window.invoke_reset();
    schedule_and_publishes(&sent);
    window.set_auto_refresh_interval(9.0);
    window.invoke_auto_refresh_changed();
    assert_eq!(
        schedule_and_publishes(&sent).1,
        0,
        "only the interval changed after a revert turned it on"
    );
}

/// An interval still waiting to be written when Load Defaults replaces it is
/// not written, since the save would take the defaults with it.
#[test]
fn test_load_defaults_drops_an_interval_waiting_to_be_saved() {
    let (window, _sent, _tray) = window_with_auto_refresh(&auto_refresh_config(true, 5));
    let file = saved_config_text();

    window.set_auto_refresh_interval(9.0);
    window.invoke_auto_refresh_interval_moved();
    window.invoke_load_defaults();
    let_pass(3000);
    assert!(saved_config_text() == file, "the defaults were saved");

    window.set_auto_refresh_interval(9.0);
    window.invoke_auto_refresh_interval_moved();
    let_pass(3000);
    assert!(
        saved_config_text() != file,
        "the premise: an interval left alone is written"
    );
}

/// The resolution combo box is the one persisted setting whose widget carries
/// an index rather than a value, so the mapping back to a width is what a save
/// depends on.
#[test]
fn test_save_reads_the_texture_resolution_from_its_combo_box() {
    use sunlit_core::config::{self, AppConfig, TEXTURE_RESOLUTIONS};

    let window = create_window();
    let stored = AppConfig::default();

    for (index, width) in TEXTURE_RESOLUTIONS.iter().enumerate() {
        window.set_texture_resolution_index(i32::try_from(index).unwrap());
        let saved = sunlit_earth::ui_callbacks::read_config_from_window_onto(
            &window,
            &[1, 2, 4, 8],
            &stored,
            false,
        );
        assert_eq!(
            saved.texture_resolution, *width,
            "the combo box index must decide the saved width"
        );
    }

    // An index the model does not have must not write a width nothing offers.
    window.set_texture_resolution_index(99);
    let saved = sunlit_earth::ui_callbacks::read_config_from_window_onto(
        &window,
        &[1, 2, 4, 8],
        &stored,
        false,
    );
    assert_eq!(saved.texture_resolution, config::DEFAULT_TEXTURE_RESOLUTION);
}

/// The one-run resolution flag is cleared by the combo box's own callback, so
/// it matters that setting the index from Rust is not a selection: startup,
/// reset, and load-defaults all set it that way, and any of them clearing the
/// flag would put a `--texture-resolution` override back into the config file.
#[test]
fn test_setting_a_combo_index_is_not_a_selection() {
    let window = create_window();

    let fired = Rc::new(RefCell::new(0));
    let counter = Rc::clone(&fired);
    window.on_texture_resolution_changed(move || *counter.borrow_mut() += 1);
    let counter = Rc::clone(&fired);
    window.on_texture_changed(move || *counter.borrow_mut() += 1);
    let counter = Rc::clone(&fired);
    window.on_msaa_changed(move || *counter.borrow_mut() += 1);

    window.set_texture_resolution_index(2);
    window.set_texture_index(1);
    window.set_aa_index(0);
    // Force the bindings to be evaluated rather than left pending.
    let _ = ElementHandle::find_by_accessible_label(&window, "Europe").count();

    assert_eq!(window.get_texture_resolution_index(), 2);
    assert_eq!(
        *fired.borrow(),
        0,
        "a combo box index set from Rust must not report a user selection"
    );
}

/// `--texture-resolution` is shown in the window, so that the window is not
/// claiming a width the engine is not using, but it is a one-run flag and a
/// save has to leave the stored width alone.
#[test]
fn test_save_keeps_the_stored_resolution_while_the_cli_owns_the_combo_box() {
    use sunlit_core::config::{AppConfig, TEXTURE_RESOLUTIONS};

    let window = create_window();
    let stored = AppConfig {
        texture_resolution: TEXTURE_RESOLUTIONS[0],
        ..AppConfig::default()
    };
    // The window shows something else, as an override does.
    window.set_texture_resolution_index(2);
    set_longitude(&window, 42.0);

    let saved = sunlit_earth::ui_callbacks::read_config_from_window_onto(
        &window,
        &[1, 2, 4, 8],
        &stored,
        true,
    );
    assert_eq!(
        saved.texture_resolution, TEXTURE_RESOLUTIONS[0],
        "a one-run override must not be written to the config"
    );
    // Everything else still comes from the window.
    approx::assert_relative_eq!(saved.longitude, 42.0);

    let chosen = sunlit_earth::ui_callbacks::read_config_from_window_onto(
        &window,
        &[1, 2, 4, 8],
        &stored,
        false,
    );
    assert_eq!(
        chosen.texture_resolution, TEXTURE_RESOLUTIONS[2],
        "once the width is the user's, the window decides again"
    );
}

/// Settings without a widget must survive a save.
///
/// `quality_tier` is the current example: it is persisted but has no control in
/// the window, and building the saved config from `AppConfig::default()` meant
/// every "Set as Wallpaper" in a debug build overwrote a release install's
/// `high` with `low`.
#[test]
fn test_save_preserves_settings_without_a_widget() {
    use sunlit_core::config::{AppConfig, QualityTier};

    let window = create_window();
    set_longitude(&window, 42.0);
    window.set_clouds(CloudSettings {
        opacity: 0.25,
        ..window.get_clouds()
    });

    for tier in [QualityTier::Low, QualityTier::Medium, QualityTier::High] {
        let stored = AppConfig {
            quality_tier: tier,
            ..AppConfig::default()
        };
        let saved = sunlit_earth::ui_callbacks::read_config_from_window_onto(
            &window,
            &[1, 2, 4, 8],
            &stored,
            false,
        );
        assert_eq!(
            saved.quality_tier, tier,
            "a save must not rewrite the stored quality tier"
        );
        // The UI-managed fields must still be taken from the window.
        approx::assert_relative_eq!(saved.longitude, 42.0);
        approx::assert_relative_eq!(saved.cloud_opacity, 0.25);
    }
}

/// The window's geometry is saved only while a person can see it: not while
/// it is hidden, and not while it is minimized, where Windows parks it far off
/// screen although it still counts as visible.
#[test]
fn test_geometry_is_kept_only_from_a_window_on_screen() {
    use sunlit_earth::menu::is_on_screen;

    let window = create_window();
    assert!(!is_on_screen(window.window()), "never shown");
    window.show().unwrap();
    assert!(is_on_screen(window.window()), "shown");
    window.window().set_minimized(true);
    assert!(window.window().is_visible());
    assert!(!is_on_screen(window.window()), "minimized");
    window.window().set_minimized(false);
    assert!(is_on_screen(window.window()), "restored");
    window.hide().unwrap();
    assert!(!is_on_screen(window.window()), "hidden");
}

/// Set as Wallpaper, the display plan and the auto refresh switch all save the
/// whole config, and the tray drives the last with the window hidden. Those
/// saves take the geometry under the same rule as closing the window does.
#[test]
fn test_a_config_save_keeps_the_stored_geometry_unless_the_window_is_on_screen() {
    use sunlit_core::config::AppConfig;

    let window = create_window();
    let stored = AppConfig {
        window_x: Some(300),
        window_y: Some(200),
        window_width: Some(900),
        window_height: Some(700),
        ..AppConfig::default()
    };
    let geometry = |config: &AppConfig| {
        (
            config.window_x,
            config.window_y,
            config.window_width,
            config.window_height,
        )
    };
    let kept = geometry(&stored);

    assert_eq!(geometry(&saved_with(&window, &stored)), kept, "never shown");

    window.show().unwrap();
    let size = window.window().size();
    let position = window.window().position();
    assert_eq!(
        geometry(&saved_with(&window, &stored)),
        (
            Some(position.x),
            Some(position.y),
            Some(size.width),
            Some(size.height)
        ),
        "shown, the window's own geometry is saved"
    );

    window.window().set_minimized(true);
    assert_eq!(geometry(&saved_with(&window, &stored)), kept, "minimized");
    window.window().set_minimized(false);

    window.window().set_fullscreen(true);
    if window.window().is_fullscreen() {
        assert_eq!(geometry(&saved_with(&window, &stored)), kept, "full screen");
    } else {
        println!("skipping the full screen half: the testing backend reports no full screen");
    }
    window.window().set_fullscreen(false);

    window.hide().unwrap();
    assert_eq!(geometry(&saved_with(&window, &stored)), kept, "hidden");
}
