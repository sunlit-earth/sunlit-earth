//! The window's change, action and display callbacks.

use slint::ComponentHandle;

use sunlit_core::config::{self, AppConfig};
use sunlit_core::engine::EngineCommand;

use crate::MainWindow;
use crate::auto_refresh;
use crate::camera_callbacks::convert_camera_frame;
use crate::datetime_fields::{
    display_offset, instant_of_sliders, set_fixed_time, update_datetime_labels,
};
use crate::displays;
use crate::engine_client::EngineLink;
use crate::time_bar::push_params;
use crate::window_bridge::read_config_from_window;

pub use crate::auto_refresh::register_auto_refresh_callback;
pub use crate::camera_callbacks::register_mouse_callbacks;
pub use crate::combo::{ComboIndices, set_combobox_indices};
pub use crate::window_bridge::{
    apply_config_to_window, apply_params_to_window, read_config_from_window_onto,
    read_params_from_window, register_color_text, rgb8, scene_settings,
};

/// Register slider and combo box change callbacks. Each one pushes the whole
/// scene to the engine, which decides whether anything actually changed.
pub fn register_change_callbacks(window: &MainWindow, link: &EngineLink) {
    let window_weak = window.as_weak();
    let engine = link.clone();
    window.on_sliders_changed(move || {
        if let Some(win) = window_weak.upgrade() {
            update_datetime_labels(&win);
            push_params(&win, &engine);
        }
    });

    let window_weak = window.as_weak();
    let engine = link.clone();
    window.on_datetime_override_toggled(move || {
        if let Some(win) = window_weak.upgrade() {
            if win.get_datetime().use_custom {
                let now = time::OffsetDateTime::now_utc();
                set_fixed_time(&win, now.replace_nanosecond(0).unwrap_or(now));
            } else {
                crate::time_bar::leave_eclipse(&win);
            }
            update_datetime_labels(&win);
            push_params(&win, &engine);
        }
    });

    let window_weak = window.as_weak();
    let engine = link.clone();
    window.on_datetime_edited(move || {
        if let Some(win) = window_weak.upgrade() {
            let settings = win.get_datetime();
            let utc = win.get_time_zone_utc();
            let at = instant_of_sliders(settings.hour, settings.day_of_year, settings.year, |at| {
                display_offset(utc, at)
            });
            crate::time_bar::leave_eclipse_for_a_new_day(&win, at);
            set_fixed_time(&win, at);
            update_datetime_labels(&win);
            push_params(&win, &engine);
        }
    });

    let window_weak = window.as_weak();
    let engine = link.clone();
    window.on_camera_frame_toggled(move || {
        if let Some(win) = window_weak.upgrade() {
            // The switch has moved by the time this runs, so eclipse mode is
            // left into the field the mode it moved from reads, which the
            // conversion then carries across.
            let switched_to = win.get_camera_position().sun_fixed;
            crate::time_bar::leave_eclipse_as(&win, !switched_to);
            convert_camera_frame(&win);
            push_params(&win, &engine);
        }
    });

    let window_weak = window.as_weak();
    let engine = link.clone();
    window.on_msaa_changed(move || {
        if let Some(win) = window_weak.upgrade() {
            push_params(&win, &engine);
        }
    });

    let window_weak = window.as_weak();
    let engine = link.clone();
    window.on_texture_changed(move || {
        if let Some(win) = window_weak.upgrade() {
            push_params(&win, &engine);
        }
    });

    // The resolution is the one control that does not go through `push_params`:
    // it decides which pixels to load rather than what to draw.
    let window_weak = window.as_weak();
    let engine = link.clone();
    window.on_texture_resolution_changed(move || {
        if let Some(win) = window_weak.upgrade() {
            engine.set_resolution_is_one_run_only(false);
            engine.send(EngineCommand::SetTextureResolution(
                config::texture_resolution_at(win.get_texture_resolution_index()),
            ));
        }
    });
}

/// Register action callbacks: set wallpaper, load defaults, reset.
///
/// `screens` is the shared monitor list the Displays group is built from, read
/// rather than copied so a layout change reaches these callbacks too.
/// Load-defaults and reset both move the display plan, and the engine has to be
/// told: it holds the mode and the anchor of its own, exactly as it holds the
/// texture resolution.
pub fn register_action_callbacks(
    window: &MainWindow,
    link: &EngineLink,
    screens: &displays::SharedMonitors,
) {
    {
        let window_weak = window.as_weak();
        let engine = link.clone();
        window.on_set_wallpaper(move || {
            let Some(win) = window_weak.upgrade() else {
                return;
            };
            config::save_config(&read_config_from_window(&win, &engine));
            push_params(&win, &engine);
            engine.send(EngineCommand::RenderWallpaperNow);
        });
    }

    let window_weak = window.as_weak();
    let engine = link.clone();
    let for_defaults = std::sync::Arc::clone(screens);
    window.on_load_defaults(move || {
        let Some(win) = window_weak.upgrade() else {
            return;
        };
        apply_whole_config(&win, &engine, &for_defaults, &AppConfig::default());
    });

    let window_weak = window.as_weak();
    let engine = link.clone();
    let for_reset = std::sync::Arc::clone(screens);
    window.on_reset(move || {
        let Some(win) = window_weak.upgrade() else {
            return;
        };
        apply_whole_config(&win, &engine, &for_reset, &config::load_config());
    });
}

/// Put a whole config into the window, the engine and the diagram at once.
///
/// Load-defaults and reset differ only in where the config comes from. Both
/// replace every setting rather than one, which is why the texture resolution,
/// the display plan and the auto-refresh are sent explicitly: none travels in
/// `SceneParams`, and the engine holds its own copy of each.
///
/// Neither saves the config, nor sets a wallpaper when it turns the
/// auto-refresh on: they put settings back, and the desktop changes when the
/// schedule next falls due.
fn apply_whole_config(
    window: &MainWindow,
    engine: &EngineLink,
    screens: &displays::SharedMonitors,
    config: &AppConfig,
) {
    apply_config_to_window(window, config);

    set_combobox_indices(
        &window.as_weak(),
        ComboIndices::of(
            config,
            engine.aa_counts(),
            config.texture_resolution,
            &displays::screen_ids_of_window(window),
        ),
    );
    displays::apply_diagram_to_window(
        window,
        &displays::monitors_of(screens),
        config.anchor().as_deref(),
    );
    engine.set_resolution_is_one_run_only(false);
    engine.send(EngineCommand::SetTextureResolution(
        config.texture_resolution,
    ));
    engine.send(EngineCommand::SetDisplayPlan {
        mode: config.display_mode,
        anchor: config.anchor(),
    });
    auto_refresh::follow_window(window, engine);
    push_params(window, engine);
}

/// Wire the Displays group: the mode, the anchor screen, and the diagram.
///
/// The monitor list is the one the group's rows were built from rather than a
/// fresh query, so a row and a rectangle never name different screens. A change
/// is persisted at once, the way the auto-refresh checkbox is: it is a setting
/// somebody chose rather than a slider they are still moving.
pub fn register_display_callbacks(
    window: &MainWindow,
    link: &EngineLink,
    screens: &displays::SharedMonitors,
) {
    let window_weak = window.as_weak();
    let engine = link.clone();
    let screens = std::sync::Arc::clone(screens);
    window.on_display_plan_changed(move || {
        let Some(win) = window_weak.upgrade() else {
            return;
        };
        let anchor = displays::anchor_from_window(&win).filter(|id| !id.is_empty());
        displays::apply_diagram_to_window(
            &win,
            &displays::monitors_of(&screens),
            anchor.as_deref(),
        );
        engine.send(EngineCommand::SetDisplayPlan {
            mode: displays::mode_from_window(&win),
            anchor,
        });
        config::save_config(&read_config_from_window(&win, &engine));
    });
}
