//! Building the engine: the GPU, the renderer, the background workers and the
//! schedules, from an [`EngineConfig`].

use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};
use tracing::{info, warn};

use super::cloud_worker::spawn_cloud_worker;
use super::cover;
use super::handle::{AdapterReport, EngineConfig};
use super::preview::{PreviewState, preview_screen_of, preview_target_size, sky_interval};
use super::schedule::Schedule;
use super::surface::SurfaceFeed;
use super::tile_loader::LoaderConfig;
use super::{DRAIN_INTERVAL, Engine, EngineCommand, METRICS_INTERVAL};
use crate::assets::cloud_fetcher::CloudSlots;
use crate::assets::mailbox::TextureMailbox;
use crate::assets::tiles::TranscoderConfig;
use crate::renderer::{
    Renderer, RendererConfig, SlotLayout, SurfaceFormats, surface_sampler_descriptor,
};
use crate::sample_count::resolve_sample_count;
use crate::scene::framing;

impl Engine {
    #[expect(
        clippy::too_many_lines,
        reason = "one linear setup sequence, most of it the state's fields one per line"
    )]
    pub(super) fn new(
        config: EngineConfig,
        rx: Receiver<EngineCommand>,
        command_tx: &Sender<EngineCommand>,
        ready: &Sender<Result<AdapterReport, String>>,
    ) -> Result<Self, String> {
        let EngineConfig {
            force_software,
            texture_paths,
            preview_size,
            preview_enabled,
            mut params,
            quality,
            texture_resolution,
            clock,
            cloud,
            cloud_poll_interval,
            cache_dir,
            auto_refresh,
            cover,
            wallpaper,
            display_mode,
            anchor_monitor,
            monitors,
            on_event,
            record_metrics,
            mailbox,
            cube_textures,
            tile_geometry,
            tile_layers,
            tile_gate,
            build_gate,
            every_floor,
        } = config;

        let slots = SlotLayout::new(texture_paths.len());
        let mailbox = checked_mailbox(mailbox, slots, texture_paths.len());
        let gpu = open_gpu(force_software, ready)?;
        if let Some(dir) = &cache_dir {
            crate::assets::texture_loader::remove_retired_downscales(dir);
        }

        // Every background producer wakes the engine loop through the same
        // command channel, so there is exactly one place that decides what to
        // do about new work. The channel is unbounded, so the send never
        // blocks, which the transcoder's notify callback relies on: it runs on
        // a thread that dropping the transcoder joins.
        let poke_tx = command_tx.clone();
        let notify: sunlit_platform::notify::NotifyFn = Arc::new(move || {
            let _ = poke_tx.send(EngineCommand::Poke);
        });

        let now = clock.elapsed();
        let month = crate::scene::month::month_in_force(&params.time, clock.now_utc());
        let drawn_instant = params.time.instant(clock.now_utc());
        let cpu_adapter = gpu.device_type == wgpu::DeviceType::Cpu;
        let formats = SurfaceFormats::for_adapter(
            gpu.device
                .features()
                .contains(wgpu::Features::TEXTURE_COMPRESSION_BC),
            cpu_adapter,
        );
        let mut surface = start_surface(
            cache_dir.as_ref(),
            TranscoderConfig {
                geometry: tile_geometry,
                gate: build_gate,
                ..TranscoderConfig::new(std::path::PathBuf::new(), cube_textures, month)
            },
            now,
            &notify,
            &LoaderConfig {
                decode: formats.color == wgpu::TextureFormat::Rgba8Unorm,
                anisotropy: surface_sampler_descriptor(cpu_adapter).anisotropy_clamp,
                workers: crate::assets::tiles::default_threads(),
                gate: tile_gate,
            },
        );
        if let Some(surface) = &mut surface {
            surface.keep_every_floor(every_floor.unwrap_or(!cpu_adapter));
        }

        let requested_sample_count = params.sample_count;
        params.sample_count = resolve_and_warn(
            requested_sample_count,
            &gpu.supported_sample_counts,
            quality.max_sample_count(),
            None,
        );
        info!(texture_resolution, "surface texture resolution");
        let (width, height) = preview_target_size(preview_size, quality);
        let renderer = Renderer::new(
            gpu.device,
            gpu.queue,
            RendererConfig {
                sample_count: params.sample_count,
                width,
                height,
                texture_paths,
                texture_resolution,
                mailbox: mailbox.clone(),
                notify: Arc::clone(&notify),
                cube_month: surface.as_ref().map(|_| month),
                cpu_adapter,
                tile_geometry,
                tile_layers,
            },
        );

        let cloud = cloud.map(|source| {
            spawn_cloud_worker(
                source,
                mailbox,
                notify,
                cache_dir,
                cloud_poll_interval,
                now,
                texture_resolution,
                CloudSlots {
                    map: slots.clouds(),
                    background: slots.cloud_background(),
                },
                params.clouds_enabled,
            )
        });

        let preview_screen = preview_screen_of(&monitors, anchor_monitor.as_deref());
        Ok(Self {
            rx,
            clock,
            on_event,
            wallpaper,
            renderer,
            params,
            quality,
            adapter_key: gpu.adapter_key,
            supported_sample_counts: gpu.supported_sample_counts,
            requested_sample_count,
            preview: PreviewState {
                enabled: preview_enabled,
                owed: false,
                readback_failed: false,
            },
            wallpaper_owed: false,
            wallpaper_shots: Vec::new(),
            tiles_awaited_since: None,
            clouds_awaited_since: None,
            reexport: false,
            exports: Vec::new(),
            tick_waiters: Vec::new(),
            wanted_sky: None,
            publish_asked: false,
            parked: Vec::new(),
            display_mode,
            anchor_monitor,
            display_recheck: None,
            known_monitors: None,
            preview_monitors: monitors,
            preview_screen,
            published: false,
            excursion: None,
            held: None,
            drawn_instant,
            drawn_short_edge: 0.0,
            dirty: true,
            textures_ready: false,
            clouds_settled: false,
            memory_dumped: false,
            last_status: String::new(),
            drain: Schedule::new(DRAIN_INTERVAL, now),
            sky: Schedule::new(
                sky_interval(
                    &params,
                    false,
                    framing::preview_short_edge(height, preview_screen),
                    preview_enabled,
                ),
                now,
            ),
            metrics: record_metrics.then(|| Schedule::new(METRICS_INTERVAL, now)),
            auto_refresh: auto_refresh.map(|i| Schedule::new(i, now)),
            cover: cover.map(cover::CoverGate::new),
            last_paused_by: None,
            cloud,
            surface,
        })
    }
}

/// The mailbox the engine will use, with its slot count checked against the
/// textures this engine was configured with.
///
/// Checked rather than trusted, and before the device exists, because neither
/// way of getting it wrong is visible where it happens. Too few slots drops the
/// posts for the high ones, leaving those slots waiting for a load that was
/// thrown away; too many hands the consumer a slot index its own array does not
/// have, which is a panic in the middle of a session. Failing here means failing
/// before `ready` is sent, so `start` reports a thread that never got as far as
/// its adapter rather than handing back a handle to a thread that quietly died.
fn checked_mailbox(
    mailbox: Option<TextureMailbox>,
    slots: SlotLayout,
    paths: usize,
) -> TextureMailbox {
    if let Some(mailbox) = &mailbox {
        assert_eq!(
            mailbox.slot_count(),
            slots.count(),
            "the texture mailbox must have one slot per texture: the grid, \
             {paths} file-backed, the cloud overlay and its background"
        );
    }
    mailbox.unwrap_or_else(|| TextureMailbox::new(slots.count()))
}

/// Start feeding the cube surface, when every face is there and there is a
/// cache directory to build its packs in.
fn start_surface(
    cache_dir: Option<&std::path::PathBuf>,
    mut transcoder: TranscoderConfig,
    now: Duration,
    wake: &sunlit_platform::notify::NotifyFn,
    tiles: &LoaderConfig,
) -> Option<SurfaceFeed> {
    if !transcoder.textures.is_complete() {
        return None;
    }
    let Some(dir) = cache_dir else {
        warn!(
            "the cube faces are there but no cache directory is, so the tile packs cannot be built"
        );
        return None;
    };
    transcoder.cache_dir.clone_from(dir);
    Some(SurfaceFeed::start(transcoder, now, Arc::clone(wake), tiles))
}

/// Open the GPU and tell `start` what was opened, or why nothing was.
///
/// One report either way, before anything else can fail: a caller blocked on
/// `ready` gets an adapter it can name or an error it can put in front of the
/// user, and never silence.
fn open_gpu(
    force_software: bool,
    ready: &Sender<Result<AdapterReport, String>>,
) -> Result<crate::wgpu_init::WgpuContext, String> {
    let gpu = match crate::wgpu_init::init(force_software) {
        Ok(gpu) => gpu,
        Err(reason) => {
            let _ = ready.send(Err(reason.clone()));
            return Err(reason);
        }
    };
    let _ = ready.send(Ok(AdapterReport {
        info: gpu.adapter_info.clone(),
        key: gpu.adapter_key.clone(),
        supported_sample_counts: gpu.supported_sample_counts.clone(),
    }));
    crate::memory::log_memory_usage("engine: after wgpu init");
    Ok(gpu)
}

/// Resolve a requested MSAA count against the adapter and the tier, saying so
/// when the answer is not what was asked for.
///
/// The single place a sample count becomes real: a config file, a combo box
/// built against a different adapter, or a stale saved setting all funnel
/// through here rather than into `create_render_textures`, where an unsupported
/// count is a wgpu validation error that kills the engine thread.
///
/// `announced` is the request that has already been reported, so a setting the
/// user pushes again is logged once rather than on every arrival. `None` where
/// nothing has been reported yet, which is the engine's own construction.
pub(super) fn resolve_and_warn(
    requested: u32,
    supported: &[u32],
    max: u32,
    announced: Option<u32>,
) -> u32 {
    let resolved = resolve_sample_count(requested, supported, max);
    if resolved != requested && announced != Some(requested) {
        warn!(
            requested,
            using = resolved,
            supported = ?supported,
            "MSAA sample count is not available, falling back"
        );
    }
    resolved
}
