//! What moves the camera: the drags and the wheel on the globe, the camera panel
//! over it, the presets, and the switch of the camera's mode.

use slint::ComponentHandle;

use sunlit_core::scene::camera::{self, CameraParams, PRESETS};
use sunlit_core::scene::sky::{self, SkyState};

use crate::camera_controls::{self, EaseField};
use crate::convert::slider_index;
use crate::datetime_fields::scene_time_of;
use crate::engine_client::EngineLink;
use crate::mouse_math;
use crate::time_bar::{leave_eclipse, push_params};
use crate::{
    CameraOrientationSettings, CameraPositionSettings, CameraReset, CameraStick, FramingSettings,
    MainWindow, OverlayHints, OverlayStyle, SceneSettings,
};

/// Register the left-drag: rotate the globe, tilt-corrected, at a gain that
/// follows the hand.
///
/// The estimator and the moment of the previous move are this callback's
/// alone: no other drag reads the cursor's speed, and the interval between two
/// moves is the only thing the toolkit does not hand over. They are shared with
/// the press, which clears both, because they describe one gesture: without
/// that, a deliberate drag begun a few tens of milliseconds after a sweep
/// inherits the sweep's speed and takes its first steps at the coarse gain.
fn register_globe_drag(window: &MainWindow, link: &EngineLink) {
    let window_weak = window.as_weak();
    let engine = link.clone();
    let speed = std::rc::Rc::new(std::cell::Cell::new(mouse_math::DragSpeed::default()));
    let previous_move = std::rc::Rc::new(std::cell::Cell::new(None::<std::time::Instant>));

    let pressed_speed = std::rc::Rc::clone(&speed);
    let pressed_move = std::rc::Rc::clone(&previous_move);
    window.on_mouse_drag_globe_begin(move || {
        pressed_speed.set(mouse_math::DragSpeed::default());
        pressed_move.set(None);
    });

    window.on_mouse_drag_globe(move |dx, dy| {
        let Some(win) = window_weak.upgrade() else {
            return;
        };
        let now = std::time::Instant::now();
        let seconds = previous_move
            .replace(Some(now))
            .map_or(mouse_math::DRAG_SPEED_MAX_INTERVAL, |previous| {
                now.duration_since(previous).as_secs_f32()
            });
        let mut estimator = speed.get();
        let cursor_speed = estimator.observe(dx.hypot(dy), seconds);
        speed.set(estimator);
        // The first move of a drag takes the camera over from eclipse mode,
        // and the drag carries on from the camera shown.
        leave_eclipse(&win);
        let mut position = win.get_camera_position();
        let gain = mouse_math::drag_gain(
            cursor_speed,
            mouse_math::coarse_drag_gain(position.zoom),
            mouse_math::fine_drag_gain(win.get_celestial().sky.fov, win.get_displayed_short_edge()),
        );
        // The Sun-fixed mode turns the globe through the longitude its time of
        // day stands for, so the drag keeps its gain, its tilt correction and
        // its wrap, and a later time is a drag to the east.
        let (longitude, latitude) = mouse_math::apply_globe_drag_at(
            held_longitude_of(&position),
            position.latitude,
            win.get_camera_orientation().tilt,
            dx,
            dy,
            gain,
        );
        set_held_longitude(&mut position, longitude);
        position.latitude = latitude;
        win.set_camera_position(position);
        push_params(&win, &engine);
    });
}

/// The sky at the instant the window's scene is drawn at: the override's when
/// it is on, the system clock's otherwise. The engine draws within a tick of
/// this, which is a fifth of a thousandth of a degree of the Earth's turn.
fn sky_now(window: &MainWindow) -> SkyState {
    sky::compute_sky_state(&scene_time_of(&window.get_datetime()))
}

/// Carry the view across a switch of the camera mode: the value the mode now
/// reads is converted from the one it read before, at the instant the window
/// draws, so the frame before and after the switch is the same.
pub fn convert_camera_frame(window: &MainWindow) {
    let sun = sky_now(window).sun_direction;
    let mut position = window.get_camera_position();
    if position.sun_fixed {
        position.solar_time = camera::solar_time_of(position.longitude, sun);
    } else {
        position.longitude = camera::longitude_of(position.solar_time, sun);
    }
    window.set_camera_position(position);
}

/// Put a preset's position, orientation and framing into the window.
///
/// In the Sun-fixed mode the mode stays on and the preset's place is put
/// beneath the camera as of now, through the time of day; the longitude is the
/// other mode's and keeps what it held.
pub fn apply_preset(window: &MainWindow, preset: &CameraParams) {
    let current = window.get_camera_position();
    let (longitude, solar_time) = if current.sun_fixed {
        let sun = sky_now(window).sun_direction;
        (
            current.longitude,
            camera::solar_time_of(preset.longitude, sun),
        )
    } else {
        (preset.longitude, current.solar_time)
    };
    window.set_camera_position(CameraPositionSettings {
        longitude,
        latitude: preset.latitude,
        zoom: preset.zoom,
        sun_fixed: current.sun_fixed,
        solar_time,
        eclipse_follow: false,
    });
    window.set_camera_orientation(CameraOrientationSettings {
        tilt: preset.tilt_deg,
        yaw: preset.yaw_deg,
        pitch: preset.pitch_deg,
    });
    window.set_framing(FramingSettings {
        fov: preset.fov_deg,
        offset_x: preset.offset_x,
        offset_y: preset.offset_y,
    });
}

/// The longitude the globe drag and the orbit controls move: the camera's
/// own, or in the Sun-fixed mode the one its time of day stands for.
fn held_longitude_of(position: &CameraPositionSettings) -> f32 {
    if position.sun_fixed {
        camera::held_longitude(position.solar_time)
    } else {
        position.longitude
    }
}

/// Write a held longitude back to whichever field the mode reads.
fn set_held_longitude(position: &mut CameraPositionSettings, longitude: f32) {
    if position.sun_fixed {
        position.solar_time = camera::solar_time_of_held(longitude);
    } else {
        position.longitude = longitude;
    }
}

/// Where an eased camera value stands in the window now.
fn ease_value(window: &MainWindow, field: EaseField) -> f32 {
    let position = window.get_camera_position();
    let orientation = window.get_camera_orientation();
    let framing = window.get_framing();
    match field {
        EaseField::Longitude => held_longitude_of(&position),
        EaseField::Latitude => position.latitude,
        EaseField::Zoom => position.zoom,
        EaseField::Tilt => orientation.tilt,
        EaseField::Yaw => orientation.yaw,
        EaseField::Pitch => orientation.pitch,
        EaseField::OffsetX => framing.offset_x,
        EaseField::OffsetY => framing.offset_y,
    }
}

/// Put an eased camera value into the window.
fn set_ease_value(window: &MainWindow, field: EaseField, value: f32) {
    match field {
        EaseField::Longitude | EaseField::Latitude | EaseField::Zoom => {
            let mut position = window.get_camera_position();
            match field {
                EaseField::Longitude => set_held_longitude(&mut position, value),
                EaseField::Latitude => position.latitude = value,
                _ => position.zoom = value,
            }
            window.set_camera_position(position);
        }
        EaseField::Tilt | EaseField::Yaw | EaseField::Pitch => {
            let mut orientation = window.get_camera_orientation();
            match field {
                EaseField::Tilt => orientation.tilt = value,
                EaseField::Yaw => orientation.yaw = value,
                _ => orientation.pitch = value,
            }
            window.set_camera_orientation(orientation);
        }
        EaseField::OffsetX | EaseField::OffsetY => {
            let mut framing = window.get_framing();
            if field == EaseField::OffsetX {
                framing.offset_x = value;
            } else {
                framing.offset_y = value;
            }
            window.set_framing(framing);
        }
    }
}

/// The eases in progress, and which field the held longitude stood for when
/// its ease started.
#[derive(Default)]
struct CameraEases {
    runs: camera_controls::Eases,
    sun_fixed: bool,
}

type SharedEases = std::rc::Rc<std::cell::RefCell<CameraEases>>;

/// Start easing camera values toward their targets and let the ease timer run.
fn ease_to(window: &MainWindow, eases: &SharedEases, targets: &[(EaseField, f32)]) {
    let mut eases = eases.borrow_mut();
    for &(field, target) in targets {
        if field == EaseField::Longitude {
            eases.sun_fixed = window.get_camera_position().sun_fixed;
        }
        eases.runs.start(field, ease_value(window, field), target);
    }
    window.set_camera_easing(eases.runs.is_running());
}

/// Stop easing camera values that a control has taken over.
fn cancel_eases(eases: &SharedEases, fields: &[EaseField]) {
    let mut eases = eases.borrow_mut();
    for &field in fields {
        eases.runs.cancel(field);
    }
}

/// Move the eases on by a tick and write where they are, after letting go
/// of every field something else wrote since the last tick: a drag, the
/// wheel, a sidebar slider, a preset, or the Sun-fixed switch, which also
/// changes what the held longitude means.
fn advance_eases(window: &MainWindow, eases: &SharedEases, seconds: f32) {
    let values = {
        let mut eases = eases.borrow_mut();
        if window.get_camera_position().sun_fixed != eases.sun_fixed {
            eases.runs.cancel(EaseField::Longitude);
        }
        eases.runs.release_taken(|field| ease_value(window, field));
        eases.runs.advance(seconds)
    };
    for &(field, value) in &values {
        set_ease_value(window, field, value);
    }
    let mut eases = eases.borrow_mut();
    for &(field, _) in &values {
        eases.runs.left(field, ease_value(window, field));
    }
    window.set_camera_easing(eases.runs.is_running());
}

/// Move the camera by one report of a stick on the panel or of held keys.
fn apply_camera_stick(
    window: &MainWindow,
    eases: &SharedEases,
    stick: CameraStick,
    x: f32,
    y: f32,
    seconds: f32,
) {
    match stick {
        CameraStick::Orbit => {
            cancel_eases(eases, &[EaseField::Longitude, EaseField::Latitude]);
            leave_eclipse(window);
            let mut position = window.get_camera_position();
            let (longitude, latitude) = camera_controls::orbit_by_stick(
                held_longitude_of(&position),
                position.latitude,
                window.get_camera_orientation().tilt,
                position.zoom,
                x,
                y,
                seconds,
            );
            set_held_longitude(&mut position, longitude);
            position.latitude = latitude;
            window.set_camera_position(position);
        }
        CameraStick::Look => {
            cancel_eases(eases, &[EaseField::Yaw, EaseField::Pitch]);
            let mut orientation = window.get_camera_orientation();
            (orientation.yaw, orientation.pitch) =
                camera_controls::look_by_stick(orientation.yaw, orientation.pitch, x, y, seconds);
            window.set_camera_orientation(orientation);
        }
        CameraStick::Frame => {
            cancel_eases(eases, &[EaseField::OffsetX, EaseField::OffsetY]);
            let mut framing = window.get_framing();
            (framing.offset_x, framing.offset_y) =
                camera_controls::frame_by_stick(framing.offset_x, framing.offset_y, x, y, seconds);
            window.set_framing(framing);
        }
    }
}

/// Where a ↺ or the N on the camera panel takes the values it resets: north
/// up, or the defaults.
fn reset_targets(defaults: &SceneSettings, which: CameraReset) -> Vec<(EaseField, f32)> {
    match which {
        CameraReset::North => vec![(EaseField::Tilt, 0.0)],
        CameraReset::Look => vec![
            (EaseField::Yaw, defaults.camera_orientation.yaw),
            (EaseField::Pitch, defaults.camera_orientation.pitch),
        ],
        CameraReset::Frame => vec![
            (EaseField::OffsetX, defaults.framing.offset_x),
            (EaseField::OffsetY, defaults.framing.offset_y),
        ],
    }
}

/// Register the camera panel over the preview: the three sticks, the orbit
/// arrows, the roll ring and its N, the zoom buttons, the ↺ badges, and the
/// timer that carries the eases.
///
/// The sticks and the held keys report the seconds since their previous
/// report, so the camera moves by the time that passed rather than by the
/// number of ticks.
fn register_camera_panel(window: &MainWindow, link: &EngineLink) {
    window
        .global::<OverlayHints>()
        .set_is_macos(cfg!(target_os = "macos"));
    window
        .global::<OverlayStyle>()
        .set_grab_cursors(!cfg!(target_os = "windows"));
    let eases = SharedEases::default();

    let window_weak = window.as_weak();
    let engine = link.clone();
    let stick_eases = std::rc::Rc::clone(&eases);
    window.on_camera_stick(move |stick, x, y, seconds| {
        let Some(win) = window_weak.upgrade() else {
            return;
        };
        apply_camera_stick(&win, &stick_eases, stick, x, y, seconds);
        push_params(&win, &engine);
    });

    let window_weak = window.as_weak();
    let step_eases = std::rc::Rc::clone(&eases);
    window.on_camera_orbit_step(move |right, up| {
        let Some(win) = window_weak.upgrade() else {
            return;
        };
        leave_eclipse(&win);
        let position = win.get_camera_position();
        let (longitude, latitude) = camera_controls::orbit_step(
            held_longitude_of(&position),
            position.latitude,
            win.get_camera_orientation().tilt,
            right,
            up,
        );
        ease_to(
            &win,
            &step_eases,
            &[
                (EaseField::Longitude, longitude),
                (EaseField::Latitude, latitude),
            ],
        );
    });

    let window_weak = window.as_weak();
    let engine = link.clone();
    let roll_eases = std::rc::Rc::clone(&eases);
    window.on_camera_roll(move |degrees| {
        let Some(win) = window_weak.upgrade() else {
            return;
        };
        cancel_eases(&roll_eases, &[EaseField::Tilt]);
        let mut orientation = win.get_camera_orientation();
        orientation.tilt = camera_controls::roll_by(orientation.tilt, degrees);
        win.set_camera_orientation(orientation);
        push_params(&win, &engine);
    });

    let window_weak = window.as_weak();
    let reset_eases = std::rc::Rc::clone(&eases);
    window.on_camera_reset(move |which| {
        let Some(win) = window_weak.upgrade() else {
            return;
        };
        let targets = reset_targets(&win.get_defaults(), which);
        ease_to(&win, &reset_eases, &targets);
    });

    let window_weak = window.as_weak();
    let zoom_step_eases = std::rc::Rc::clone(&eases);
    window.on_camera_zoom_step(move |direction| {
        let Some(win) = window_weak.upgrade() else {
            return;
        };
        let target = camera_controls::zoom_step(win.get_camera_position().zoom, direction);
        ease_to(&win, &zoom_step_eases, &[(EaseField::Zoom, target)]);
    });

    let window_weak = window.as_weak();
    let engine = link.clone();
    let zoom_rate_eases = std::rc::Rc::clone(&eases);
    window.on_camera_zoom_rate(move |direction, seconds| {
        let Some(win) = window_weak.upgrade() else {
            return;
        };
        cancel_eases(&zoom_rate_eases, &[EaseField::Zoom]);
        let mut position = win.get_camera_position();
        position.zoom = camera_controls::zoom_by_rate(position.zoom, direction, seconds);
        win.set_camera_position(position);
        push_params(&win, &engine);
    });

    let window_weak = window.as_weak();
    let engine = link.clone();
    window.on_camera_ease_tick(move |seconds| {
        let Some(win) = window_weak.upgrade() else {
            return;
        };
        advance_eases(&win, &eases, seconds);
        push_params(&win, &engine);
    });
}

/// Register mouse interaction callbacks: globe drag (left), frame drag
/// (right), orient drag (middle), tilt drag (left and right together), scroll
/// zoom, and preset application, and the camera panel's controls that do the
/// same.
pub fn register_mouse_callbacks(window: &MainWindow, link: &EngineLink) {
    register_globe_drag(window, link);
    register_camera_panel(window, link);

    let window_weak = window.as_weak();
    let engine = link.clone();
    window.on_mouse_drag_frame(move |dx, dy| {
        let Some(win) = window_weak.upgrade() else {
            return;
        };
        let mut framing = win.get_framing();
        (framing.offset_x, framing.offset_y) = mouse_math::apply_frame_drag(
            framing.offset_x,
            framing.offset_y,
            win.get_camera_position().zoom,
            dx,
            dy,
        );
        win.set_framing(framing);
        push_params(&win, &engine);
    });

    let window_weak = window.as_weak();
    let engine = link.clone();
    window.on_mouse_drag_orient(move |dx, dy| {
        let Some(win) = window_weak.upgrade() else {
            return;
        };
        let mut orientation = win.get_camera_orientation();
        (orientation.yaw, orientation.pitch) =
            mouse_math::apply_orient_drag(orientation.yaw, orientation.pitch, dx, dy);
        win.set_camera_orientation(orientation);
        push_params(&win, &engine);
    });

    let window_weak = window.as_weak();
    let engine = link.clone();
    window.on_mouse_drag_tilt(move |dx, _dy| {
        let Some(win) = window_weak.upgrade() else {
            return;
        };
        let mut orientation = win.get_camera_orientation();
        orientation.tilt = mouse_math::apply_tilt_drag(orientation.tilt, dx);
        win.set_camera_orientation(orientation);
        push_params(&win, &engine);
    });

    let window_weak = window.as_weak();
    let engine = link.clone();
    window.on_mouse_scroll(move |delta| {
        let Some(win) = window_weak.upgrade() else {
            return;
        };
        let mut position = win.get_camera_position();
        position.zoom = mouse_math::apply_zoom_scroll(position.zoom, delta);
        win.set_camera_position(position);
        push_params(&win, &engine);
    });

    let window_weak = window.as_weak();
    let engine = link.clone();
    window.on_apply_preset(move |index| {
        let Some(win) = window_weak.upgrade() else {
            return;
        };
        let Some(preset) = PRESETS.get(slider_index(index)) else {
            return;
        };
        leave_eclipse(&win);
        apply_preset(&win, preset);
        push_params(&win, &engine);
    });
}
