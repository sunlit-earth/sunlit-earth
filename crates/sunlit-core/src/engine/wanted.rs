//! What the frame needs resident: the month in force, and the tiles the
//! preview and the waiting exports want.

use super::Engine;
use super::drag::Watched;
use super::excursion::Excursion;
use super::tile_loader::View;
use crate::params::OutputParams;
use crate::renderer::residency::{Output, surfaces_for};
use crate::scene::framing::{self, Framing};
use crate::scene::sky::{self, SkyState};

impl Engine {
    /// Derive the month in force from the date, as the sky state is, and move
    /// the surface to it when it changed.
    ///
    /// Outside the digest like the sun direction: the month is not a
    /// parameter anyone sets but a consequence of the date. A floor that
    /// is not resident yet reopens the readiness latch, so clients hear
    /// `TexturesReady` again when it lands. A change marks the frame dirty
    /// whichever path saw it first, a draw or a publish, so the next tick
    /// draws the new month and asks for its tiles; a publish that is owed
    /// and still waiting returns without drawing, and nothing else would.
    pub(super) fn sync_month(&mut self, at: time::OffsetDateTime) {
        // The live clock only goes forward; a fixed time and an excursion can
        // go either way.
        let both_ways = !self.params.time.is_live() || self.excursion.is_some();
        let Some(surface) = &mut self.surface else {
            return;
        };
        let scene_time = crate::scene::scene_time::SceneTime::fixed(at);
        let month = crate::scene::month::month_in_force(&scene_time, at);
        let ahead = crate::scene::month::month_across_at(at, both_ways);
        if surface.set_month(month, ahead, &mut self.renderer) {
            self.dirty = true;
        }
        if !self.renderer.textures_ready(&self.params) {
            self.textures_ready = false;
        }
    }

    /// Ask the tile loader for the tiles the preview wants under `sky`, and
    /// every export waiting for its tiles, before the frame is drawn, so the
    /// page table it draws with is held to the preview's cap.
    ///
    /// The preview is resolved under the sky of the instant it shows, and
    /// the exports under the time setting's, which is the one they are drawn
    /// at; the two are one sky but during an excursion. While an excursion
    /// runs, the motion observer watches the Sun as well as the camera, and
    /// the camera the preview shows rather than the one the settings hold, so
    /// in the Sun-fixed mode the read-ahead follows the Earth's turn; outside
    /// one it watches the held camera alone, as a drag always was. A run
    /// starting or stopping changes what is watched, which is not a move.
    ///
    /// In Blend mode the set has one Sun to choose the day and the night by:
    /// the setting's while a wallpaper or an export waits, as the month in
    /// force is (plan departure 9), and the preview's otherwise.
    pub(super) fn want_tiles(&mut self, sky: &SkyState) {
        let exports_sky = if self.excursion.is_some() && self.held.is_none() {
            sky::compute_sky_state_for(self.export_instant())
        } else {
            sky.clone()
        };
        let sun = if self.outputs_waiting() {
            exports_sky.sun_direction
        } else {
            sky.sun_direction
        };
        let running = self.excursion.as_ref().is_some_and(Excursion::is_running);
        let (preview, _) = self.preview_output();
        let Some(surface) = &mut self.surface else {
            return;
        };
        let (width, height) = self.renderer.size();
        let mut outputs = vec![tile_output(&preview, sky, width, height, false)];
        outputs.extend(self.wallpaper_shots.iter().map(|shot| {
            tile_output(
                &shot.framing.applied_to(&self.params),
                &exports_sky,
                shot.width,
                shot.height,
                true,
            )
        }));
        outputs.extend(self.exports.iter().map(|export| {
            tile_output(
                &framing::screen_framing(Framing::from(&self.params), export.width, export.height)
                    .applied_to(&self.params),
                &exports_sky,
                export.width,
                export.height,
                true,
            )
        }));
        let view = View {
            outputs: &outputs,
            month: surface.month(),
            ahead: surface.ahead(),
            surfaces: surfaces_for(&self.params, sun),
            texture_resolution: self.renderer.texture_resolution(),
            drag: surface.drag(
                &if running {
                    self.params.camera_at(sky)
                } else {
                    self.params.held_camera()
                },
                // Outside a run the Sun's motion is the live clock's, which the
                // read-ahead has never treated as a drag.
                if running {
                    sky.sun_direction
                } else {
                    glam::Vec3::ZERO
                },
                if running { Watched::Run } else { Watched::Held },
                self.clock.elapsed(),
            ),
        };
        surface.want_tiles(&view, &mut self.renderer);
        self.wanted_sky = Some(exports_sky);
    }

    /// Bring the wanted set up to date with the outputs as they stand,
    /// without drawing: for renders planned while a cube is still on its
    /// way, whose tiles are read ahead of it.
    pub(super) fn want_now(&mut self) {
        let sky = self.sky_state();
        self.want_tiles(&sky);
    }

    /// The camera the motion observer last watched, for deciding whether it
    /// has rested: the one the preview shows while an excursion runs.
    pub(super) fn watched_camera(&self) -> crate::scene::camera::CameraParams {
        if self.excursion.as_ref().is_some_and(Excursion::is_running) {
            self.params.camera_at(&self.sky_state())
        } else {
            self.params.held_camera()
        }
    }
}

/// One output of the wanted set: `framed` is the scene with the output's
/// framing applied, as the render takes it (`OutputFraming::applied_to`), and its
/// camera is resolved under `sky`, the sky the output is drawn under, so the
/// tiles and the picture cannot disagree on what is in the frame.
pub(super) fn tile_output(
    framed: &OutputParams,
    sky: &SkyState,
    width: u32,
    height: u32,
    export: bool,
) -> Output {
    Output {
        camera: framed.camera_at(sky),
        width,
        height,
        export,
    }
}
