//! The engine: one thread that owns the GPU device, the renderer, the asset
//! mailbox, and the schedule.
//!
//! Clients (the Slint shell, the `render` subcommand, tests) send commands and
//! receive events. Nothing the engine does depends on a window existing, which
//! is the whole point: hiding the main window removes a client, it does not
//! half-suspend the machinery.

mod automatic;
mod cloud_worker;
mod cover;
mod drag;
pub mod excursion;
mod handle;
mod loading;
mod memory_budget;
mod preview;
mod protocol;
mod publish;
mod schedule;
mod setup;
mod surface;
mod tile_loader;
pub mod wallpaper_sink;
mod wanted;

use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, TryRecvError};
use tracing::{debug, info};

use crate::config::QualityTier;
use crate::params::SceneParams;
use crate::renderer::{RenderOutcome, Renderer};
use crate::scene::sky::{self, SkyState};

pub use crate::clock;
use clock::Clock;
use cloud_worker::{CloudWorker, FirstAnswer};
use cover::Automatic;
pub use cover::COVER_RECHECK;
use excursion::{Excursion, ExcursionCommand};
pub use handle::{EngineConfig, EngineHandle, start};
pub use loading::TILES_NAMED_AFTER;
use preview::PreviewState;
pub use preview::preview_target_size;
pub use protocol::{EngineCommand, EngineEvent, ExportError, ExportLimit};
use schedule::Schedule;
use setup::resolve_and_warn;
use surface::SurfaceFeed;
pub use tile_loader::{TileGate, TileReport};
use wallpaper_sink::WallpaperSink;

/// How long the loop blocks on the command channel before re-checking the
/// schedule. Short enough that a real-clock deadline is never missed by more
/// than this, cheap enough to ignore: the wake does nothing when nothing is due.
const TICK: Duration = Duration::from_millis(50);

/// The longest the loop waits while an excursion runs and the preview is
/// shown: about 30 frames a second where the adapter keeps up. The time comes
/// from the clock, so a slower adapter drops frames and keeps the speed.
const EXCURSION_TICK: Duration = Duration::from_millis(33);

/// How often decoded textures are uploaded to the GPU. Unconditional: this is
/// what keeps cloud updates flowing while no window is visible.
const DRAIN_INTERVAL: Duration = Duration::from_secs(5);

/// How often a memory sample is appended to the metrics CSV.
const METRICS_INTERVAL: Duration = Duration::from_mins(10);

/// How long a burst of display-change hints is allowed to settle before the
/// monitors are asked for.
///
/// A layout change is a burst on both platforms: `RandR` sends one event per CRTC
/// and one per output, and Windows sends one `WM_DISPLAYCHANGE` per applied
/// step, with a docking station bringing its screens up one at a time. Waiting
/// costs nothing anybody can see, and settling too early costs a second full
/// render and a second visible swap when the late step lands. It is read off
/// the injected clock and checked on the tick the loop already makes, so it
/// adds no timer and no wakeup.
///
/// Public because the integration tests step over it. A test that spelled the
/// number itself would still pass when this one moved, having quietly stopped
/// stepping over anything.
pub const DISPLAY_SETTLE: Duration = Duration::from_secs(2);

/// How long an export waits for the tiles its frame wants, on the injected
/// clock, before it is made with what is resident in their place: their
/// resident ancestors, or the floor. A wallpaper made that way is made again
/// once the tiles are resident.
///
/// Public because the integration tests step over it.
pub const TILE_WAIT: Duration = Duration::from_secs(5);

/// How long a wallpaper waits for the cloud layer's first answer, on the
/// injected clock, before it is made without clouds. It is the figure the
/// one-shot commands wait for a slow 8192 px download and its decode, so a map
/// that is merely slow still makes it in.
///
/// Public because the integration tests step over it.
pub const CLOUD_WAIT: Duration = Duration::from_secs(60);

/// The engine's own state, private to its thread.
///
/// The bools are independent latches on a private struct rather than
/// parameters anyone passes, which is the confusion the lint is about.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent latches on a private struct, which is not the confusion the lint is about"
)]
struct Engine {
    rx: Receiver<EngineCommand>,
    clock: Arc<dyn Clock>,
    on_event: Arc<dyn Fn(EngineEvent) + Send + Sync>,
    wallpaper: Arc<dyn WallpaperSink>,
    renderer: Renderer,
    params: SceneParams,
    quality: QualityTier,
    /// The adapter slug the memory report names itself after.
    adapter_key: String,
    /// MSAA sample counts the adapter supports for the render format. Every
    /// requested count is resolved against this before it can reach wgpu.
    supported_sample_counts: Vec<u32>,
    /// The last count a client asked for, so the clamp is logged when the
    /// request changes rather than on every slider tick.
    requested_sample_count: u32,
    preview: PreviewState,
    /// A wallpaper update was asked for while a texture was still on its way,
    /// and happens as soon as it arrives.
    wallpaper_owed: bool,
    /// The renders the wallpaper owed, or to be made again, is made of, whose
    /// tiles join the wanted set until it is made from them.
    wallpaper_shots: Vec<publish::Shot>,
    /// When the wallpaper owed began to wait for its tiles alone, the cubes
    /// being resident, which is what [`TILE_WAIT`] counts from, and how many
    /// packs had been opened for their tiles then: one opened since starts
    /// the count over.
    tiles_awaited_since: Option<(Duration, u64)>,
    /// When the wallpaper owed began to wait for the cloud layer's first
    /// answer, the cubes being resident, which is what [`CLOUD_WAIT`] counts
    /// from.
    clouds_awaited_since: Option<Duration>,
    /// A wallpaper went out after [`TILE_WAIT`] with tiles missing, and is
    /// made again when they are resident.
    reexport: bool,
    /// `RenderToFile` and `ExportPixels` requests waiting for their tiles.
    exports: Vec<publish::WaitingExport>,
    /// Who waits for the tick to be over, each a caller blocked on its answer.
    tick_waiters: Vec<Sender<()>>,
    /// The sky the wanted set in force was computed under. The outputs an
    /// export waits on are resolved under it too: the set answers for the
    /// cameras it was computed for, and a Sun-fixed camera resolved at another
    /// instant is not one of them.
    wanted_sky: Option<SkyState>,
    /// A client asked for a wallpaper update. The publish happens in `tick`, so
    /// several requests drained together cost one native-resolution render
    /// rather than one each.
    publish_asked: bool,
    /// The automatic publishes that fell due while the scene was held, asked
    /// of the cover probe once it is released.
    parked: Vec<Automatic>,
    /// How this session's monitors relate to each other, and which one the plan
    /// is built around. Read only when a wallpaper is published.
    display_mode: sunlit_platform::display::layout::DisplayMode,
    anchor_monitor: Option<String>,
    /// When the monitors are next worth asking for, set by a display-change
    /// hint and pushed out again by every hint that follows it.
    display_recheck: Option<Duration>,
    /// The last monitor list the engine saw, from a publish or from a recheck.
    /// `None` until one of the two has happened, which is what makes the first
    /// hint an announcement rather than a comparison against nothing.
    known_monitors: Option<Vec<sunlit_platform::display::Monitor>>,
    /// The last monitor list the engine saw from any source, the startup
    /// enumeration included, which the preview's anchor screen is resolved
    /// against. Kept apart from `known_monitors`, so the display hint
    /// comparison and its republish rule do not depend on it.
    preview_monitors: Vec<sunlit_platform::display::Monitor>,
    /// The anchor screen's size, which the preview is framed for (plan
    /// decision 4), or `None` where no screen is known.
    preview_screen: Option<(u32, u32)>,
    /// Whether the desk is holding a picture this process made. Set when a sink
    /// accepted one and never on a refusal, so a layout change cannot produce a
    /// wallpaper nobody asked for or an error out of nowhere.
    published: bool,
    /// The preview's time while it is away from the setting, running or
    /// paused.
    excursion: Option<Excursion>,
    /// The instant the scene is held at, from `Hold(true)` to `Hold(false)`:
    /// the preview and every export draw at it, and wallpaper publishes wait.
    held: Option<time::OffsetDateTime>,
    /// The instant the last draw was drawn at, which the preview frame read
    /// back from it shows.
    drawn_instant: time::OffsetDateTime,
    /// The short edge the last draw was framed on, in frame pixels, which the
    /// preview frame carries.
    drawn_short_edge: f32,
    /// Set when something happened that the next render must pick up.
    dirty: bool,
    textures_ready: bool,
    /// Whether `CloudsSettled` has gone out, which it does once.
    clouds_settled: bool,
    /// Whether the one debug-level memory dump has already been written. It
    /// goes out the first time the textures are ready, which is the first
    /// moment the numbers describe a loaded scene rather than a half-built one.
    memory_dumped: bool,
    last_status: String,
    drain: Schedule,
    sky: Schedule,
    metrics: Option<Schedule>,
    auto_refresh: Option<Schedule>,
    /// Holds the automatic publishes while another application covers the
    /// desktop; `None` publishes them as they fall due.
    cover: Option<cover::CoverGate>,
    /// The cover clients were last told the auto-refresh waits for.
    last_paused_by: Option<sunlit_platform::cover::Cover>,
    cloud: Option<CloudWorker>,
    /// The transcoder and the month in force, when the globe is drawn from the
    /// cube surface.
    surface: Option<SurfaceFeed>,
}

impl Engine {
    fn run(&mut self) {
        info!("engine started");
        if self.metrics.is_some() {
            // Leave a startup baseline so a short run is still comparable.
            self.record_metrics();
        }
        loop {
            match self.rx.recv_timeout(self.wait()) {
                Ok(cmd) => {
                    if !self.handle(cmd) {
                        break;
                    }
                }
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
            }

            // Drain whatever else queued up so a backlog of parameter updates
            // collapses into one render.
            let mut stop = false;
            loop {
                match self.rx.try_recv() {
                    Ok(cmd) => {
                        if !self.handle(cmd) {
                            stop = true;
                            break;
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        stop = true;
                        break;
                    }
                }
            }
            if stop {
                break;
            }

            self.tick();
            for waiter in self.tick_waiters.drain(..) {
                let _ = waiter.send(());
            }
        }
        info!("engine stopped");
    }

    /// Apply one command. Returns `false` when the engine should stop.
    fn handle(&mut self, cmd: EngineCommand) -> bool {
        match cmd {
            EngineCommand::UpdateParams(params) => {
                if params.time != self.params.time {
                    self.set_excursion(None);
                }
                self.params = *params;
                self.resolve_requested_sample_count();
                self.dirty = true;
                self.retime_sky();
            }
            EngineCommand::SetPreviewSize(w, h) => {
                let (qw, qh) = preview_target_size((w, h), self.quality);
                if (qw, qh) != self.renderer.size() {
                    self.renderer.resize(qw, qh);
                    self.dirty = true;
                }
                self.retime_sky();
            }
            EngineCommand::SetPreviewEnabled(enabled) => {
                if enabled && !self.preview.enabled {
                    self.preview.owed = true;
                }
                if !enabled {
                    self.renderer.release_preview_readback();
                    if let Some(mut excursion) = self.excursion.filter(Excursion::is_running) {
                        excursion.pause(self.clock.elapsed());
                        self.set_excursion(Some(excursion));
                    }
                }
                self.preview.enabled = enabled;
                self.retime_sky();
            }
            EngineCommand::RenderWallpaperNow => self.publish_asked = true,
            EngineCommand::Excursion(command) => self.excursion_command(command),
            EngineCommand::Hold(hold) => self.hold(hold),
            EngineCommand::SetDisplayPlan { mode, anchor } => {
                self.display_mode = mode;
                self.anchor_monitor = anchor;
                self.update_preview_screen();
            }
            EngineCommand::RenderToFile {
                path,
                width,
                height,
                reply,
            } => self.export(width, height, publish::ExportReply::File { path, reply }),
            EngineCommand::ExportPixels {
                width,
                height,
                reply,
            } => self.export(width, height, publish::ExportReply::Pixels(reply)),
            EngineCommand::SetTextureResolution(width) => self.set_texture_resolution(width),
            EngineCommand::ReportMemory { reply, settled } => {
                if settled {
                    self.renderer.flush_and_wait();
                }
                let _ = reply.send(Box::new(self.renderer.memory_report(&self.adapter_key)));
            }
            EngineCommand::ReportTiles { reply } => {
                let report = self
                    .surface
                    .as_ref()
                    .map(|surface| surface.tile_report(&self.renderer));
                let _ = reply.send(report.map(Box::new));
            }
            EngineCommand::FinishTick { reply } => self.tick_waiters.push(reply),
            EngineCommand::SetAutoRefresh { enabled, interval } => {
                self.set_auto_refresh(enabled, interval);
            }
            EngineCommand::AutoRefreshNow => {
                if self.auto_refresh.is_some() {
                    self.park(Automatic::AutoRefresh);
                }
            }
            EngineCommand::WatchCover(watching) => {
                let now = self.clock.elapsed();
                if let Some(gate) = &mut self.cover {
                    gate.set_watching(now, watching);
                }
            }
            EngineCommand::DisplaysChanged => {
                // Trailing rather than leading: every hint pushes the deadline
                // out, so a burst is one query at the end of it.
                let due = self.clock.elapsed() + DISPLAY_SETTLE;
                self.display_recheck = Some(due);
                debug!(
                    settle_secs = DISPLAY_SETTLE.as_secs(),
                    "the display layout may have moved"
                );
            }
            EngineCommand::Poke => {
                // A poke means a producer has something waiting, so bring the
                // next drain forward instead of sitting out the interval.
                self.drain.next = Duration::ZERO;
            }
            EngineCommand::Shutdown => {
                self.shut_down();
                return false;
            }
        }
        true
    }

    /// Do what is still owed before the engine stops.
    fn shut_down(&mut self) {
        // A publish asked for in the same drain batch as the shutdown,
        // or one still waiting for its tiles, is still someone's
        // request, and there is no tick left to do it in or to wait
        // in. So is an automatic one parked behind the scene hold,
        // unless a cover holds it. The wallpaper shows the clock; an
        // export keeps the held instant.
        let parked = std::mem::take(&mut self.parked);
        if std::mem::take(&mut self.publish_asked)
            || self.wallpaper_owed
            || (!parked.is_empty()
                && self
                    .cover
                    .as_mut()
                    .is_none_or(|gate| gate.admit_at_exit(&parked)))
        {
            let held = self.held.take();
            self.publish_wallpaper_at_exit();
            self.held = held;
        }
        // A caller waiting on an export is answered with what is
        // resident rather than with a closed channel.
        if !self.exports.is_empty() {
            self.prepare_export();
            for export in std::mem::take(&mut self.exports) {
                self.answer(export);
            }
        }
    }

    /// How long the loop waits for a command: a frame's worth while an
    /// excursion runs and the preview is shown, [`TICK`] otherwise.
    fn wait(&self) -> Duration {
        if self.preview.enabled && self.excursion.as_ref().is_some_and(Excursion::is_running) {
            EXCURSION_TICK
        } else {
            TICK
        }
    }

    /// Apply a client's excursion command.
    fn excursion_command(&mut self, command: ExcursionCommand) {
        let now = self.clock.elapsed();
        let setting = self.params.time.instant(self.clock.now_utc());
        let next = excursion::apply(self.excursion, command, now, setting);
        self.set_excursion(next);
    }

    /// Replace the excursion, and when its state changed tell clients and
    /// draw the preview again.
    fn set_excursion(&mut self, next: Option<Excursion>) {
        let before = self.excursion.map(|excursion| excursion.state());
        let moved = self.excursion != next;
        self.excursion = next;
        let after = next.map(|excursion| excursion.state());
        if before != after {
            self.emit(EngineEvent::Excursion(after));
        }
        if moved {
            self.dirty = true;
            self.retime_sky();
        }
    }

    /// Take the hold or let it go (`EngineCommand::Hold`).
    ///
    /// Taking it pins the instant the preview shows now and pauses a running
    /// excursion, which stays paused after the release. The readiness latch
    /// reopens and the frame is drawn again at the pinned instant, so
    /// `TexturesReady` goes out afresh: on the next tick when everything is
    /// resident, else when it lands. Letting go draws the setting again, and a
    /// wallpaper asked for meanwhile goes out on the next tick.
    fn hold(&mut self, hold: bool) {
        if hold {
            if self.held.is_none() {
                if let Some(mut excursion) = self.excursion.filter(Excursion::is_running) {
                    excursion.pause(self.clock.elapsed());
                    self.set_excursion(Some(excursion));
                }
                self.held = Some(self.preview_instant());
                debug!("the scene is held");
            }
            self.textures_ready = false;
        } else if self.held.take().is_some() {
            debug!("the scene is released");
        }
        self.dirty = true;
        self.retime_sky();
    }

    /// The instant the preview shows now: the held one while the scene is
    /// held, else the excursion's while there is one, the time setting's
    /// otherwise.
    fn preview_instant(&self) -> time::OffsetDateTime {
        if let Some(held) = self.held {
            return held;
        }
        match &self.excursion {
            Some(excursion) => excursion.instant_at(self.clock.elapsed()),
            None => self.params.time.instant(self.clock.now_utc()),
        }
    }

    /// The instant of the time setting, which a wallpaper draws at.
    fn setting_instant(&self) -> time::OffsetDateTime {
        self.params.time.instant(self.clock.now_utc())
    }

    /// The instant every export draws at: the held one while the scene is
    /// held, the time setting's otherwise.
    fn export_instant(&self) -> time::OffsetDateTime {
        self.held.unwrap_or_else(|| self.setting_instant())
    }

    /// The instant the month in force follows in a draw at `at`: the exports'
    /// while a wallpaper or an export waits for its tiles, since they are of
    /// that instant's month and the set has one month, and `at` otherwise. An
    /// excursion in another month is drawn from the setting's month
    /// meanwhile, rather than the two months taking turns in force and each
    /// turn starting the tile wait over.
    fn month_instant(&self, at: time::OffsetDateTime) -> time::OffsetDateTime {
        if self.outputs_waiting() {
            self.export_instant()
        } else {
            at
        }
    }

    /// Whether a wallpaper or an export waits for its tiles.
    fn outputs_waiting(&self) -> bool {
        !self.wallpaper_shots.is_empty() || !self.exports.is_empty()
    }

    /// Point the renderer at another texture resolution's set of assets.
    fn set_texture_resolution(&mut self, width: u32) {
        if self.renderer.set_texture_resolution(width) {
            info!(texture_resolution = width, "surface texture resolution");
            // The tiles of the old cap go, the floors stay, and the next draw
            // asks for the tiles the new one allows.
            if let Some(surface) = &mut self.surface {
                surface.purge_tiles(&mut self.renderer);
                self.restart_export_waits();
            }
            // The textures the current mode needs are gone until the
            // reload lands, so the readiness latch has to reopen or
            // clients would never hear about the new ones.
            self.textures_ready = false;
            self.dirty = true;
            // The cloud variant follows the same setting, but its slot
            // is deliberately not purged: the switch must not depend on
            // the network, and a cloudless gap while a download runs
            // would be a worse picture than a cloud layer at the
            // previous variant. Asking for a poll now is the whole of
            // the change; the existing update path replaces texture,
            // view, and bind group together when it lands.
            if let Some(cloud) = &mut self.cloud
                && cloud.retarget(width)
            {
                cloud.owed = true;
            }
        }
    }

    /// Run everything the schedule says is due, then render if anything changed.
    fn tick(&mut self) {
        let now = self.clock.elapsed();

        if self.drain.due(now) && self.renderer.drain_texture_updates() {
            self.dirty = true;
        }
        self.note_clouds();

        // Every tick rather than on the drain's schedule: a pack that landed is
        // one cheap check away, and the first frame of a first run waits on it.
        // A pack opened for its tiles that changes nothing drawn, the month
        // ahead's, has its tiles asked for without a frame.
        let mut opened = false;
        if let Some(surface) = &mut self.surface {
            let before = surface.packs_opened();
            if surface.drain(&mut self.renderer) {
                self.dirty = true;
            }
            opened = surface.packs_opened() != before;
        }
        if opened && !self.dirty {
            self.want_now();
        }
        // A pack that fails changes nothing drawn but can complete what the
        // latch waits for, and the latch is judged after a draw.
        if !self.textures_ready && !self.dirty && self.textures_ready() {
            self.dirty = true;
        }

        if let Some(cloud) = &mut self.cloud {
            cloud.tick(now, self.params.clouds_enabled);
        }

        // Live time keeps moving even when nothing else changes, so the
        // terminator and the sky have to be recomputed on a schedule of their
        // own.
        if self.sky.due(now)
            && self.params.time.is_live()
            && self.excursion.is_none()
            && self.held.is_none()
        {
            self.dirty = true;
        }

        // A running excursion moves the preview on every tick it is shown,
        // and stops at the edge of the range.
        if let Some(mut excursion) = self.excursion.filter(Excursion::is_running) {
            if excursion.stop_at_the_edge(now) {
                self.set_excursion(Some(excursion));
            }
            if self.preview.enabled {
                self.dirty = true;
            }
        }

        if let Some(metrics) = &mut self.metrics
            && metrics.due(now)
        {
            self.record_metrics();
        }

        if self.surface.is_some() {
            let camera = self.watched_camera();
            if let Some(surface) = &mut self.surface
                && surface.settle_drag(&camera, now)
            {
                self.dirty = true;
            }
        }

        self.refresh(now);

        // After the auto-refresh, so a recheck that lands on the same tick
        // compares against the list that refresh planned with rather than
        // publishing twice for one layout.
        if self.display_recheck.is_some_and(|due| now >= due) {
            self.display_recheck = None;
            self.recheck_displays();
        }

        // A frame just drawn goes out, and so does a debt from the preview
        // being turned back on: nothing changed while it was off, so the frame
        // already in the texture is the answer. Either way the readback happens
        // once per tick, and a debt no readback could pay stands until one can,
        // including the case where no frame exists yet.
        let rendered = self.render_if_dirty();
        if self.preview.enabled
            && (rendered || self.preview.owed)
            && self.renderer.has_frame()
            && self.emit_preview()
        {
            self.preview.owed = false;
        }

        // After the render, so that a publish held back by a reload goes out on
        // the tick the reload lands and in the order the events describe: the
        // textures became ready, and then the wallpaper was set from them.
        self.publish_requested(now);
        self.settle_exports();

        // Last, so that the gate opens only when nothing in this tick drew,
        // and so that a drag's pause counts from the end of the frame's work,
        // its readback included, which on a software adapter is most of it.
        if let Some(surface) = &mut self.surface {
            surface.relax(now);
            surface.end_tick(self.clock.elapsed());
        }
        self.note_status();
        self.note_paused(now);
    }

    /// Replace the requested MSAA count with one [`resolve_and_warn`] allows,
    /// remembering the request so the same one is reported only once.
    fn resolve_requested_sample_count(&mut self) {
        let requested = self.params.sample_count;
        let resolved = resolve_and_warn(
            requested,
            &self.supported_sample_counts,
            self.quality.max_sample_count(),
            Some(self.requested_sample_count),
        );
        self.requested_sample_count = requested;
        self.params.sample_count = resolved;
    }

    /// The astronomy state the preview is drawn under now.
    fn sky_state(&self) -> SkyState {
        sky::compute_sky_state_for(self.preview_instant())
    }

    /// Whether everything the frame needs is resident: the cubes the mode
    /// needs, and every tile it wants in view at the 1 px threshold, a failed
    /// one counting as there (plan decision 10).
    fn textures_ready(&self) -> bool {
        self.renderer.textures_ready(&self.params)
            && self
                .surface
                .as_ref()
                .is_none_or(|surface| surface.tiles_complete(&self.renderer))
    }

    /// The engine is about to draw, or has just drawn: the transcoder's pause
    /// gate closes now and stays closed for a while.
    fn mark_busy(&mut self) {
        let now = self.clock.elapsed();
        if let Some(surface) = &mut self.surface {
            surface.mark_busy(now);
        }
    }

    /// Draw the scene as it stands, for the preview or for an export, and hand
    /// back the sky it was drawn under.
    ///
    /// Every path that draws comes through here first, the preview's and each
    /// export's, so that the pause gate closes before any of them draws: a
    /// build of the rest of the year gives way at its next check rather than
    /// running through the frame.
    ///
    /// The wanted set is computed under the preview's sky whichever is drawn,
    /// so an export during an excursion neither moves the preview's output
    /// in it nor shows the motion observer the setting's camera and Sun
    /// between two of the excursion's. Its month and Blend mode's Sun are the
    /// setting's while outputs wait, which `month_instant` and `want_tiles`
    /// decide.
    fn draw(&mut self, at: time::OffsetDateTime, preview: bool) -> (RenderOutcome, SkyState) {
        self.sync_month(self.month_instant(at));
        self.mark_busy();
        let sky = sky::compute_sky_state_for(at);
        if preview || self.excursion.is_none() {
            self.want_tiles(&sky);
        } else {
            self.want_tiles(&self.sky_state());
        }
        let (output, short_edge) = self.preview_output();
        let outcome = self.renderer.render(&output, &sky);
        self.drawn_instant = at;
        self.drawn_short_edge = short_edge;
        self.note_readiness();
        (outcome, sky)
    }

    /// Tell clients what is loading, and when everything the frame needs has
    /// become resident.
    ///
    /// After every draw, the preview's and an export's alike, so that
    /// `TexturesReady` goes out before a wallpaper drawn from what it
    /// announces. The latch follows readiness both ways, so new tiles wanted,
    /// a drag, a month or a resolution switch each reopen it, and clients hear
    /// it again when what they want is there.
    fn note_readiness(&mut self) {
        self.note_status();
        let ready = self.textures_ready();
        if ready && !self.textures_ready {
            debug!("textures ready");
            self.dump_memory_report();
            self.emit(EngineEvent::TexturesReady);
        }
        self.textures_ready = ready;
    }

    /// Tell clients what the loading line says now, when it changed: the pack
    /// the transcoder is preparing, and otherwise the surfaces the frame
    /// waits for, a cube the mode needs or, once they have been on their way
    /// for a moment, the tiles in view.
    ///
    /// After every draw and at the end of every tick, since the transcoder
    /// prepares the rest of the year while nothing is drawn.
    fn note_status(&mut self) {
        let (mut day, mut night) = self.renderer.cubes_waiting(&self.params);
        let mut preparing = None;
        if let Some(surface) = &mut self.surface {
            preparing = surface.preparing();
            let tiles = surface.tiles_waiting(&self.renderer, self.clock.elapsed());
            day |= tiles.0;
            night |= tiles.1;
        }
        let status = loading::text(preparing, day, night);
        if status != self.last_status {
            self.last_status.clone_from(&status);
            self.emit(EngineEvent::Status(status));
        }
    }

    /// Write the memory report to the log once, the first time the scene is
    /// fully loaded.
    ///
    /// Behind the level check because assembling the report walks the
    /// allocator's live allocations behind its own lock, and a release build
    /// compiles `debug!` out without compiling out what feeds it.
    fn dump_memory_report(&mut self) {
        if self.memory_dumped || !tracing::enabled!(tracing::Level::DEBUG) {
            return;
        }
        self.memory_dumped = true;
        debug!("\n{}", self.renderer.memory_report(&self.adapter_key));
    }

    /// Make sure a frame exists to replay, with a current sun direction.
    ///
    /// Nothing may have been rendered yet when the window started hidden, and
    /// the stored sun direction is as old as the last frame, which for a hidden
    /// window can be hours.
    fn prepare_export(&mut self) {
        self.renderer.drain_texture_updates();
        self.note_clouds();
        if let Some(surface) = &mut self.surface {
            surface.drain(&mut self.renderer);
        }
        let (outcome, sky) = self.draw(self.export_instant(), false);
        if self.excursion.is_some() && self.held.is_none() {
            // The preview target now holds the setting's frame, and the
            // preview has to go back to the excursion's.
            self.dirty = true;
        }
        if matches!(outcome, RenderOutcome::Skipped) {
            // A skipped frame kept the sky the last render was drawn with, and
            // for a hidden window that can be hours old. A rendered one is
            // already holding this one.
            self.renderer.set_sky_state(sky);
        }
    }

    /// Tell clients, once, what the cloud layer's first answer was: drawn when
    /// the map and its background are uploaded, not when the worker's first
    /// attempt had nothing to show.
    ///
    /// After every drain, and on every tick, since an answer of nothing posts
    /// nothing and so wakes nobody.
    fn note_clouds(&mut self) {
        if self.clouds_settled {
            return;
        }
        let Some(cloud) = &self.cloud else {
            return;
        };
        let drawn = if self.renderer.clouds_resident() {
            true
        } else if cloud.first_answer() == FirstAnswer::Unavailable {
            false
        } else {
            return;
        };
        self.clouds_settled = true;
        if drawn {
            debug!("the cloud layer is resident");
        } else {
            debug!("the cloud layer has nothing to show yet");
        }
        self.emit(EngineEvent::CloudsSettled { drawn });
    }

    /// Append a memory sample to the metrics file, held against the budget of
    /// the width the textures load at, which is what most of it is spent on.
    fn record_metrics(&self) {
        let width = self.renderer.texture_resolution();
        crate::memory::record_metrics_sample(width, memory_budget::private_bytes_budget(width));
    }

    fn emit(&self, event: EngineEvent) {
        (self.on_event)(event);
    }
}

/// Two sentences for the status line, where either may be empty.
fn join_notes(first: String, second: String) -> String {
    match (first.is_empty(), second.is_empty()) {
        (true, _) => second,
        (_, true) => first,
        _ => format!("{first}; {second}"),
    }
}
