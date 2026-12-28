//! The engine handle and the waits every case is written against.

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::Once;
use std::sync::PoisonError;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering;
use std::time::Duration;

use crossbeam_channel::Receiver;
use crossbeam_channel::Sender;
use sunlit_core::display::Monitor;
use sunlit_core::engine::EngineCommand;
use sunlit_core::engine::EngineConfig;
use sunlit_core::engine::EngineEvent;
use sunlit_core::engine::EngineHandle;
use sunlit_core::engine::clock::MockClock;
use sunlit_core::params::SceneParams;
use sunlit_core::scene::scene_time::SceneTime;

/// Start an engine through [`try_start_engine`], which has to work.
pub(crate) fn start_engine(config: EngineConfig) -> EngineHandle {
    try_start_engine(config).expect("the harness needs a working adapter")
}

/// Start an engine, one at a time, or say why it did not start.
///
/// Two threads asking wgpu for an adapter at once make the GL backend fail on
/// Linux. The start returns once the device is made, so the engines run side by
/// side from there on, without debug labels on Linux, where an engine that
/// stops could otherwise crash one that draws (`wgpu_init::without_labels`).
pub(crate) fn try_start_engine(config: EngineConfig) -> Result<EngineHandle, String> {
    static STARTING: Mutex<()> = Mutex::new(());
    static LABELS: Once = Once::new();
    let _starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
    if cfg!(target_os = "linux") {
        LABELS.call_once(sunlit_core::wgpu_init::without_labels);
    }
    sunlit_core::engine::start(config)
}

/// How long to wait for something that has to happen before giving up.
///
/// It only ends a case that hangs, so it is far past what any of them needs. A
/// wait for packs that are still to be built takes [`PACK_TIMEOUT`].
pub(crate) const TIMEOUT: Duration = Duration::from_mins(1);

/// The same for a wait that lasts until the engine has built packs: a year of
/// them beside a busy compiler takes over a minute.
pub(crate) const PACK_TIMEOUT: Duration = Duration::from_mins(5);

/// Deterministic test parameters: the procedural grid texture, no MSAA, a
/// fixed date so the sun does not move between runs.
///
/// The four overlays are switched off rather than left at their defaults,
/// because a shared engine has fixtures behind slots an individual case may
/// know nothing about. Off here is the same frame the case would have got from
/// an engine with an empty slot, and a case about one of them switches its own
/// back on.
///
/// The sky is pinned rather than left at its default, and pinned to what the
/// cases were written against: a sky 140 degrees across the 2:1 frame every
/// case renders at, the shared `FRAME` and the preview alike, given in the
/// short edge units the settings take.
pub(crate) fn test_params() -> SceneParams {
    let mut params = SceneParams {
        texture_index: 0,
        sample_count: 1,
        sky_fov: output_sky_as_setting(140.0),
        // Camera mode is off for every case here, the way the goldens pin it:
        // the spikes and the ghosts reach past the glare's own cone, so a
        // default-on flare would put pixels in frames that are counting what
        // the Sun itself paints.
        sun_flare: 0.0,
        moon_brightness: 0.0,
        milky_way_intensity: 0.0,
        cloud_opacity: 0.0,
        cloud_opacity_night: 0.0,
        ..SceneParams::default()
    };
    params.time = SceneTime::fixed(time::macros::datetime!(2026-03-21 12:00 UTC));
    params
}

/// The sky setting that draws `horizontal` degrees across a 2:1 frame.
pub(crate) fn output_sky_as_setting(horizontal: f32) -> f32 {
    output_sky_as_setting_for(horizontal, (2, 1))
}

/// The sky setting that draws `horizontal` degrees across an export of `size`.
pub(crate) fn output_sky_as_setting_for(horizontal: f32, (width, height): (u32, u32)) -> f32 {
    let output = SceneParams {
        sky_fov: horizontal,
        ..SceneParams::default()
    };
    crate::support::settings_for_output(&output, width, height).sky_fov
}

/// The scene an export of `viewport` draws from `settings`: the fields of view
/// and the pan in the units the renderer takes, which is what a case measuring
/// where something lands with `scene::sky_lens` needs.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(crate) fn drawn_at(settings: &SceneParams, viewport: glam::Vec2) -> SceneParams {
    let framing = sunlit_core::scene::framing::screen_framing(
        sunlit_core::scene::framing::Framing::from(settings),
        viewport.x.round() as u32,
        viewport.y.round() as u32,
    );
    *framing.applied_to(settings)
}

/// The pinned time of `time` moved to `day_of_year` of its year, the time of
/// day kept.
pub(crate) fn on_day(time: SceneTime, day_of_year: u16) -> SceneTime {
    let SceneTime::Fixed(at) = time else {
        panic!("a pinned time");
    };
    let date = time::Date::from_ordinal_date(at.year(), day_of_year).expect("a day of the year");
    SceneTime::fixed(at.replace_date(date))
}

/// A preview frame and what it says about its framing.
pub(crate) struct Framed {
    pub(crate) rgba: Vec<u8>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) short_edge: f32,
}

pub(crate) struct Harness {
    pub(crate) engine: EngineHandle,
    pub(crate) events: Receiver<EngineEvent>,
    /// What `reset` puts the preview back to.
    preview_size: (u32, u32),
    /// The width the slots load at when no case has asked for another, and
    /// what the last case to ask left behind.
    texture_resolution: AtomicU32,
    default_resolution: u32,
}

impl Harness {
    pub(crate) fn start(configure: impl FnOnce(&mut EngineConfig)) -> Self {
        let (tx, events): (Sender<EngineEvent>, Receiver<EngineEvent>) =
            crossbeam_channel::unbounded();
        let mut config = EngineConfig::headless((512, 256));
        config.params = test_params();
        config.on_event = Arc::new(move |event| {
            let _ = tx.send(event);
        });
        configure(&mut config);
        let preview_size = config.preview_size;
        let default_resolution = config.texture_resolution;
        Self {
            engine: start_engine(config),
            events,
            preview_size,
            texture_resolution: AtomicU32::new(default_resolution),
            default_resolution,
        }
    }

    /// Wait until the engine has acted on everything sent so far, and leave
    /// what it emitted in the queue.
    ///
    /// Not a round trip through a report: the engine empties its queue before
    /// it draws, so a quick caller can have several reports answered before the
    /// scene it sent ahead of them is drawn.
    pub(crate) fn finish_a_tick(&self) {
        self.engine.finish_tick().expect("the engine runs");
    }

    /// Wait until the engine has acted on everything sent so far and has had a
    /// few whole iterations more, and leave what it emitted in the queue.
    ///
    /// For a case that has to show that something does not happen. Whatever a
    /// tick publishes, draws or asks the sink is done, and its event queued,
    /// before the tick is reported finished, so a wrong one cannot come later
    /// than the look at it. What another thread does has no such order.
    pub(crate) fn finish_a_few_ticks(&self) {
        for _ in 0..3 {
            self.finish_a_tick();
        }
    }

    /// The events queued so far and those of a few iterations more.
    pub(crate) fn events_after_ticks(&self) -> Vec<EngineEvent> {
        self.finish_a_few_ticks();
        self.events.try_iter().collect()
    }

    /// Wait until the engine has acted on everything sent so far, then throw
    /// away every event it has produced.
    pub(crate) fn settle(&self) {
        self.finish_a_tick();
        while self.events.try_recv().is_ok() {}
    }

    /// Put a shared engine back the way its group's cases expect to find it.
    ///
    /// The scene is deliberately not part of this: every case sets its own
    /// before it looks at anything, and re-rendering a baseline nobody reads
    /// would cost a render per case. Neither is the texture width, because how
    /// to wait for a reload depends on what is behind the slots, which is the
    /// group's business rather than the harness's.
    pub(crate) fn reset(&self) {
        self.engine.send(EngineCommand::SetPreviewEnabled(true));
        self.engine.send(EngineCommand::SetPreviewSize(
            self.preview_size.0,
            self.preview_size.1,
        ));
        self.settle();
    }

    /// Put the slots back at the group's own width, and answer whether that
    /// was a change the caller has to wait out.
    pub(crate) fn restore_resolution(&self) -> bool {
        if self
            .texture_resolution
            .swap(self.default_resolution, Ordering::SeqCst)
            == self.default_resolution
        {
            return false;
        }
        self.engine
            .send(EngineCommand::SetTextureResolution(self.default_resolution));
        true
    }

    /// Reload the slots at `width`, remembering it so `reset` puts it back.
    pub(crate) fn set_texture_resolution(&self, width: u32) {
        self.texture_resolution.store(width, Ordering::SeqCst);
        self.engine.send(EngineCommand::SetTextureResolution(width));
    }

    /// Set the scene and hand back the picture it makes, rendered now.
    ///
    /// Synchronous, through the export path: the reply cannot arrive before the
    /// parameters have been applied, so there is no frame from the case before
    /// this one to mistake for this one's.
    pub(crate) fn picture(&self, params: &SceneParams, (width, height): (u32, u32)) -> Vec<u8> {
        self.engine
            .send(EngineCommand::UpdateParams(Box::new(*params)));
        self.export(width, height)
    }

    /// The picture at the current scene, rendered now.
    pub(crate) fn export(&self, width: u32, height: u32) -> Vec<u8> {
        self.engine
            .export_pixels(width, height)
            .expect("the engine should be able to export")
    }

    /// Apply the scene and wait until the engine has finished with it.
    pub(crate) fn settle_at(&self, params: &SceneParams) {
        self.engine
            .send(EngineCommand::UpdateParams(Box::new(*params)));
        self.settle();
    }

    /// Set the scene and block until the frame the change itself produces.
    ///
    /// For the cases that are about whether a change produces a frame at all,
    /// which means the caller has to have left the engine on another scene. A
    /// case that only wants to look at pixels asks for a `picture` instead,
    /// which renders synchronously and needs no change to have happened.
    pub(crate) fn frame_after_change(&self, params: &SceneParams) -> (Vec<u8>, u32, u32) {
        self.engine
            .send(EngineCommand::UpdateParams(Box::new(*params)));
        self.next_frame()
    }

    /// Block until the next preview frame, or panic on timeout.
    pub(crate) fn next_frame(&self) -> (Vec<u8>, u32, u32) {
        let deadline = std::time::Instant::now() + TIMEOUT;
        while let Ok(event) = self.events.recv_deadline(deadline) {
            if let EngineEvent::PreviewFrame {
                rgba,
                width,
                height,
                ..
            } = event
            {
                return (rgba, width, height);
            }
        }
        panic!("no preview frame within {TIMEOUT:?}");
    }

    /// Block until the next preview frame and say how it was framed, or panic
    /// on timeout.
    pub(crate) fn next_framed(&self) -> Framed {
        let deadline = std::time::Instant::now() + TIMEOUT;
        while let Ok(event) = self.events.recv_deadline(deadline) {
            if let EngineEvent::PreviewFrame {
                rgba,
                width,
                height,
                short_edge,
                ..
            } = event
            {
                return Framed {
                    rgba,
                    width,
                    height,
                    short_edge,
                };
            }
        }
        panic!("no preview frame within {TIMEOUT:?}");
    }

    /// Block until the textures the current mode needs are loaded, or panic on
    /// timeout. Preview frames arriving in the meantime are discarded.
    pub(crate) fn wait_for_textures(&self, what: &str) {
        self.wait_for_textures_within(TIMEOUT, what);
    }

    /// The same, with a limit of the case's own.
    pub(crate) fn wait_for_textures_within(&self, limit: Duration, what: &str) {
        let deadline = std::time::Instant::now() + limit;
        while let Ok(event) = self.events.recv_deadline(deadline) {
            if matches!(event, EngineEvent::TexturesReady) {
                return;
            }
        }
        panic!("{what}: no TexturesReady within {limit:?}");
    }

    /// Block until an overlay's texture has reached the GPU, by its GPU label.
    ///
    /// `TexturesReady` deliberately excludes the overlays, because nothing in
    /// the engine waits for one. So a test that wants the Moon or the Milky Way
    /// in a frame asks the memory report whether the renderer owns the texture
    /// yet, which is the only thing that answers it.
    pub(crate) fn wait_for_slot_texture(&self, label: &str) {
        self.wait_for_slot_texture_within(TIMEOUT, label);
    }

    /// The same, with a limit of the case's own.
    pub(crate) fn wait_for_slot_texture_within(&self, limit: Duration, label: &str) {
        let deadline = std::time::Instant::now() + limit;
        while std::time::Instant::now() < deadline {
            let report = self
                .engine
                .memory_report()
                .expect("the engine should answer with a report");
            if report.expected.iter().any(|texture| texture.label == label) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("the {label} did not arrive within {limit:?}");
    }

    /// The size of the last frame among the events of the next few iterations
    /// and those already queued.
    pub(crate) fn drained_frame(&self) -> Option<(u32, u32)> {
        self.events_after_ticks()
            .into_iter()
            .rev()
            .find_map(|event| match event {
                EngineEvent::PreviewFrame { width, height, .. } => Some((width, height)),
                _ => None,
            })
    }

    /// Ask for a wallpaper and block until the engine has finished trying.
    pub(crate) fn publish(&self) -> Result<String, String> {
        self.engine.send(EngineCommand::RenderWallpaperNow);
        self.wait_for_publish()
    }

    /// Block until the engine has finished a publish attempt.
    pub(crate) fn wait_for_publish(&self) -> Result<String, String> {
        self.wait_for_publish_within(TIMEOUT)
    }

    /// The same, with a limit of the case's own.
    pub(crate) fn wait_for_publish_within(&self, limit: Duration) -> Result<String, String> {
        let deadline = std::time::Instant::now() + limit;
        while let Ok(event) = self.events.recv_deadline(deadline) {
            if let EngineEvent::WallpaperSet(result) = event {
                return result;
            }
        }
        panic!("no publish finished within {limit:?}");
    }

    /// Send a display-change hint and wait until the engine has taken it.
    ///
    /// The round trip matters rather than the report: commands are handled in
    /// the order they were sent, so an answer to a later one is proof that the
    /// hint was read at the clock reading the case meant it to be read at.
    pub(crate) fn hint(&self) {
        self.engine.send(EngineCommand::DisplaysChanged);
        let _ = self.engine.memory_report();
    }

    /// Move the clock and ask the engine to look at its schedule now.
    pub(crate) fn advance(&self, clock: &MockClock, by: Duration) {
        clock.advance(by);
        self.engine.send(EngineCommand::Poke);
    }

    /// Block until the engine announces a layout, or panic on timeout.
    pub(crate) fn next_layout(&self) -> Vec<Monitor> {
        let deadline = std::time::Instant::now() + TIMEOUT;
        while let Ok(event) = self.events.recv_deadline(deadline) {
            if let EngineEvent::MonitorsChanged(monitors) = event {
                return monitors;
            }
        }
        panic!("no layout announced within {TIMEOUT:?}");
    }

    /// Whether the engine has announced a layout nobody has taken yet, or does
    /// in its next few iterations.
    pub(crate) fn announces_a_layout(&self) -> bool {
        self.events_after_ticks()
            .iter()
            .any(|event| matches!(event, EngineEvent::MonitorsChanged(_)))
    }
}

/// A frame is "lit" when at least one pixel is clearly brighter than the
/// clear color (which is near-black).
pub(crate) fn has_lit_pixels(rgba: &[u8]) -> bool {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .any(|px| px[0] > 40 || px[1] > 40 || px[2] > 40)
}
