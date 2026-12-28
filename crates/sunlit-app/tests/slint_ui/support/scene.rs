//! What the window pushed to the engine, and the scene it holds.

use i_slint_backend_testing::ElementHandle;
use slint::ComponentHandle;
use sunlit_core::engine::excursion::{ExcursionCommand, ExcursionKind, ExcursionState};
use sunlit_core::params::SceneParams;
use sunlit_earth::{CameraPositionSettings, FramingSettings, MainWindow, ui_callbacks};

use crate::AA_COUNTS;
use crate::support::find::{point_in, the_element};

const LONGITUDE_ROW: &str = "CameraPositionGroup::longitude-slider";

pub(crate) const SOLAR_TIME_ROW: &str = "CameraPositionGroup::solar-time-slider";

/// The camera the window's scene is drawn with at the instant it names.
pub(crate) fn resolved(window: &MainWindow) -> sunlit_core::scene::camera::CameraParams {
    let params = ui_callbacks::read_params_from_window(window, &AA_COUNTS);
    params.camera_at(&sunlit_core::scene::sky::compute_sky_state(&params.time))
}

/// `a` minus `b` in degrees of longitude, the short way round.
pub(crate) fn east_of(a: f32, b: f32) -> f32 {
    (a - b + 180.0).rem_euclid(360.0) - 180.0
}

pub(crate) fn rows_shown(window: &MainWindow) -> (usize, usize) {
    (
        ElementHandle::find_by_element_id(window, LONGITUDE_ROW).count(),
        ElementHandle::find_by_element_id(window, SOLAR_TIME_ROW).count(),
    )
}

/// The last scene the window pushed.
pub(crate) fn last_pushed(
    sent: &crossbeam_channel::Receiver<sunlit_core::engine::EngineCommand>,
) -> SceneParams {
    sent.try_iter()
        .filter_map(|command| match command {
            sunlit_core::engine::EngineCommand::UpdateParams(params) => Some(*params),
            _ => None,
        })
        .last()
        .expect("the window pushed its scene")
}

/// The excursion commands the window sent, in order, and the last scene it
/// pushed among them.
pub(crate) fn excursion_commands(
    sent: &crossbeam_channel::Receiver<sunlit_core::engine::EngineCommand>,
) -> (Vec<ExcursionCommand>, Option<SceneParams>) {
    let mut commands = Vec::new();
    let mut pushed = None;
    for command in sent.try_iter() {
        match command {
            sunlit_core::engine::EngineCommand::Excursion(command) => commands.push(command),
            sunlit_core::engine::EngineCommand::UpdateParams(params) => pushed = Some(*params),
            _ => {}
        }
    }
    (commands, pushed)
}

/// Rest the pointer on the folded bar, which opens it.
pub(crate) fn open_the_bar(window: &MainWindow) {
    let bar = the_element(window, "MainWindow::time-bar");
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: point_in(&bar, 0.5, 0.5),
        });
    assert!(bar.size().height > 100.0, "hovering the pill opens the bar");
}

/// The engine reporting play running on the clock at `rate`.
pub(crate) fn running_at(window: &MainWindow, rate: i32) {
    sunlit_earth::time_bar::excursion_changed(
        window,
        Some(ExcursionState {
            running: true,
            rate,
            kind: ExcursionKind::Clock,
        }),
    );
}

/// The camera's position, orientation and framing.
pub(crate) fn camera(
    window: &MainWindow,
) -> (
    CameraPositionSettings,
    sunlit_earth::CameraOrientationSettings,
    FramingSettings,
) {
    (
        window.get_camera_position(),
        window.get_camera_orientation(),
        window.get_framing(),
    )
}
