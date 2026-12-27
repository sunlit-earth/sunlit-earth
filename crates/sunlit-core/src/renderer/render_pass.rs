use std::sync::mpsc;

use crate::color::Rgb8;
use crate::params::{
    CLOUD_SPHERE_RADIUS, CLOUD_TERMINATOR_WIDTH, NIGHTGLOW_GREEN_RADIUS, NIGHTGLOW_ORANGE_RADIUS,
    OutputParams, RAYLEIGH_RADIUS, SceneParams,
};
use crate::scene::camera::OrbitalCamera;
use crate::scene::eclipse;
use crate::scene::moon;
use crate::scene::sky::SkyState;
use crate::scene::sun_occlusion;

use super::Renderer;
use super::slots::TextureMode;
use super::uniforms::Uniforms;

/// The per-frame values that are not part of `SceneParams`: astronomy derived
/// from the clock, whether the resolved bind group carries both a day and a
/// night texture, and what the cube's tiles need beyond their bindings.
#[derive(Clone)]
pub(super) struct FrameInputs {
    pub sky: SkyState,
    pub use_blend: bool,
    /// The cube drawn alone is the night floor, so the night half of the page
    /// table refines it.
    pub night_alone: bool,
    pub tiles: TileUniforms,
    /// The ocean colors of the packs the floors drawn came from, RGBA8, the
    /// day's and the night's, `None` for a floor the frame does not draw.
    pub fills: [Option<[u8; 4]>; 2],
}

/// The constant ocean colors of the day and the night, RGBA8, and a tile's
/// width and gutter in texels. Zero where the globe has no tiles.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct TileUniforms {
    pub ocean: [[u8; 4]; 2],
    pub tile: u32,
    pub gutter: u32,
}

/// What the open water's share of a texel moves by for `chosen` to replace
/// `fill`, the ocean color of the pack its floor came from: the difference per
/// channel over 255.
///
/// Exactly zero when there is no floor, when the fill's alpha says its pack
/// has none, and when the chosen color is the fill, which is what the shader
/// takes as the branch that leaves the texel as it is.
pub(super) fn ocean_shift(chosen: Rgb8, fill: Option<[u8; 4]>) -> [f32; 3] {
    match fill {
        Some([r, g, b, alpha]) if alpha != 0 && chosen != Rgb8::new(r, g, b) => {
            let fill = [r, g, b];
            std::array::from_fn(|channel| {
                (f32::from(chosen.channels()[channel]) - f32::from(fill[channel])) / 255.0
            })
        }
        _ => [0.0; 3],
    }
}

/// Bit 0 of `Uniforms::flags`: diffuse shading.
const FLAG_DIFFUSE: u32 = 1;
/// Bit 2 of `Uniforms::flags`: the cube drawn alone is the night floor.
const FLAG_NIGHT_ALONE: u32 = 4;
/// Bit 3 of `Uniforms::flags`: the shells are lit as day everywhere.
const FLAG_UNIFORM_DAY: u32 = 8;
/// Bit 4 of `Uniforms::flags`: the shells are lit as night everywhere.
const FLAG_UNIFORM_NIGHT: u32 = 16;
/// Bit 5 of `Uniforms::flags`: the Moon's penumbra reaches the shells, and
/// the eclipse fields are filled.
const FLAG_ECLIPSE: u32 = 32;

/// Whether the frame draws the Moon's shadow: in the blend mode, with the
/// shadow switched on, and only while the penumbra reaches the outermost
/// shell. The sphere of that shell encloses the ellipsoid and every shell, so
/// the gate never closes on a fragment the shadow reaches, and every other
/// frame runs the code it ran before the shadow existed.
fn draws_eclipse(params: &SceneParams, sky: &SkyState) -> bool {
    TextureMode::from_index(params.texture_index) == TextureMode::Blend
        && params.moon_shadow > 0.0
        && eclipse::penumbra_reaches(&sky.shadow, RAYLEIGH_RADIUS)
}

/// The flag bits that light the shells over the globe for the surface mode
/// the user selected.
///
/// Day and Night show one map lit evenly, so the clouds, the Rayleigh shell
/// and the nightglow are lit the same way everywhere. The grid keeps the
/// shells under the real Sun, which is what makes it a check of where the Sun
/// is, and the blend has a real terminator.
///
/// This reads the selection rather than the bind group the routing resolved,
/// which can fall back to another surface while cubes load: a mode switch
/// reaches the shells at once and the surface catches up when it arrives.
fn shell_lighting_flags(mode: TextureMode) -> u32 {
    match mode {
        TextureMode::Day => FLAG_UNIFORM_DAY,
        TextureMode::Night => FLAG_UNIFORM_NIGHT,
        TextureMode::Grid | TextureMode::Blend => 0,
    }
}

/// Texture views to render into. Decouples render pass encoding from
/// which textures are used (preview vs export).
pub(super) struct RenderTarget<'a> {
    color_view: &'a wgpu::TextureView,
    resolve_target: Option<&'a wgpu::TextureView>,
    depth_view: &'a wgpu::TextureView,
}

impl<'a> RenderTarget<'a> {
    /// Build a render target, resolving MSAA if present.
    ///
    /// `resolve_view` is the 1x sample-count texture that receives the
    /// resolved output. When MSAA views are provided, they become the
    /// primary color/depth attachments with `resolve_view` as the resolve
    /// target.
    pub fn new(
        resolve_view: &'a wgpu::TextureView,
        msaa_color_view: Option<&'a wgpu::TextureView>,
        depth_view: &'a wgpu::TextureView,
        msaa_depth_view: Option<&'a wgpu::TextureView>,
    ) -> Self {
        let (color_view, resolve_target) = match msaa_color_view {
            Some(msaa) => (msaa, Some(resolve_view)),
            None => (resolve_view, None),
        };
        Self {
            color_view,
            resolve_target,
            depth_view: msaa_depth_view.unwrap_or(depth_view),
        }
    }
}

/// Build a `Uniforms` struct and write it to the GPU buffer, and say whether
/// the Moon the caller selected is one the frame can draw.
///
/// This is one of the two translation points for `SceneParams` (the other is
/// the Slint bridge in the app): everything the shader reads is derived here
/// and nowhere else. It takes `OutputParams`, so the fields of view and the pan
/// it reads are already the output's own, derived by `display::layout`. The
/// Moon's placement is part of that derivation, and the
/// placement is what decides whether there is a silhouette to draw at all, so
/// this is also the one place that can narrow the selection: a Moon with no
/// disc is returned as `None` and never reaches the pass.
#[expect(
    clippy::cast_precision_loss,
    clippy::too_many_lines,
    reason = "a viewport extent is far inside the f32 mantissa, and the length is one uniform per line"
)]
#[must_use]
pub(super) fn write_uniforms<'a>(
    queue: &wgpu::Queue,
    uniform_buffer: &wgpu::Buffer,
    params: &OutputParams,
    viewport_width: u32,
    viewport_height: u32,
    inputs: &FrameInputs,
    moon_selected: Option<Moon<'a>>,
) -> Option<Moon<'a>> {
    let aspect = viewport_width as f32 / viewport_height as f32;
    let cam = params.camera_at(&inputs.sky);
    let camera = OrbitalCamera::from_params(&cam);
    let mvp = camera.mvp_matrix(aspect);
    let sky_view = camera.view_matrix();
    let eye_pos = camera.eye_position();
    let sky_rotation = inputs.sky.world_from_eqj;
    let viewport = glam::Vec2::new(viewport_width as f32, viewport_height as f32);
    let screen_offset = glam::Vec2::new(-cam.offset_x, -cam.offset_y);
    let moon = moon::place_moon(&moon::MoonPlacementInputs {
        position: inputs.sky.moon_position,
        rotation: inputs.sky.moon_rotation,
        eye: eye_pos,
        view: sky_view,
        size: params.moon_size,
        sky_fov_deg: params.sky_fov,
        screen_offset,
        viewport,
    });
    // A Moon with no disc has no image on screen to draw: the cone `place_moon`
    // measured either reaches the view antipode, where the stereographic lens
    // has no finite circle, or contains the eye. Every mesh vertex is inside
    // that same tangent cone, so a disc is exactly the condition under which
    // the projection has a finite answer for all of them, and without one the
    // mesh's triangles sweep the whole frame.
    let moon_drawn = moon_selected.filter(|_| moon.disc.is_some());
    let sun = sun_occlusion::place_sun(&sun_occlusion::SunPlacementInputs {
        sun_world_direction: inputs.sky.sun_direction,
        view: sky_view,
        mvp,
        eye_distance: camera.distance,
        sky_fov_deg: params.sky_fov,
        camera_fov_deg: camera.fov_deg,
        atmosphere_radius: RAYLEIGH_RADIUS,
        screen_offset,
        viewport,
        // Only a Moon that is actually drawn hides anything; the field's own
        // doc in `scene::sun_occlusion` says why.
        moon_disc: moon_drawn.and(moon.disc),
        horizon: sun_occlusion::SunHorizonParams {
            size: params.sun_size,
            depth: params.sun_horizon_depth,
            reddening: params.sun_reddening,
            refraction: params.sun_refraction,
            boost: params.sun_horizon_boost,
            reach: params.sun_horizon_reach,
        },
    });
    let shadow = draws_eclipse(params, &inputs.sky).then_some(inputs.sky.shadow);
    let look = shadow.map(|shadow| {
        eclipse::ShadowLook {
            strength: params.moon_shadow,
            umbra: params.moon_shadow_umbra,
            reach: params.moon_shadow_reach,
            falloff: params.moon_shadow_falloff,
            darkest: 0.0,
        }
        .adapted_to(eclipse::darkest_light(&shadow))
    });
    let rings = eclipse::limb_rings();
    let uniforms = Uniforms {
        mvp: mvp.to_cols_array(),
        sun_dir: inputs.sky.sun_direction.into(),
        terminator_width: if inputs.use_blend {
            params.terminator_width
        } else {
            -1.0
        },
        flags: if inputs.use_blend && params.diffuse_shading {
            FLAG_DIFFUSE
        } else {
            0
        } | if inputs.night_alone {
            FLAG_NIGHT_ALONE
        } else {
            0
        } | shell_lighting_flags(TextureMode::from_index(params.texture_index))
            | if shadow.is_some() { FLAG_ECLIPSE } else { 0 },
        diffuse_floor: params.diffuse_floor,
        diffuse_ramp: params.diffuse_ramp,
        _pad: 0.0,
        eye_pos: eye_pos.into(),
        _pad2: 0.0,
        spec_shininess: params.spec_shininess,
        spec_intensity: params.spec_intensity,
        fresnel_mix: params.fresnel_mix,
        fresnel_exp: params.fresnel_exp,
        day_gamma: params.day_gamma,
        day_saturation: params.day_saturation,
        night_gamma: params.night_gamma,
        night_saturation: params.night_saturation,
        cloud_sphere_radius: CLOUD_SPHERE_RADIUS,
        cloud_opacity: params.cloud_opacity,
        cloud_opacity_night: params.cloud_opacity_night,
        cloud_floor_land: params.cloud_floor_land,
        cloud_gamma_land: params.cloud_gamma_land,
        cloud_haze_equator: params.cloud_haze_equator,
        cloud_floor_ocean: params.cloud_floor_ocean,
        cloud_gamma_ocean: params.cloud_gamma_ocean,
        cloud_haze_pole: params.cloud_haze_pole,
        cloud_haze_latitude: params.cloud_haze_latitude,
        cloud_haze_band: params.cloud_haze_band,
        rayleigh_intensity: params.effective_rayleigh_intensity(),
        rayleigh_sharpness: params.rayleigh_sharpness,
        nightglow_intensity: params.effective_nightglow_intensity(),
        nightglow_falloff: params.nightglow_falloff,
        nightglow_balance: params.nightglow_balance,
        rayleigh_radius: RAYLEIGH_RADIUS,
        nightglow_orange_radius: NIGHTGLOW_ORANGE_RADIUS,
        nightglow_green_radius: NIGHTGLOW_GREEN_RADIUS,
        rayleigh_haze: params.rayleigh_haze,
        cloud_night: params.cloud_night,
        cloud_terminator: CLOUD_TERMINATOR_WIDTH,
        sky_view: sky_view.to_cols_array(),
        world_from_eqj: [
            sky_rotation.x_axis.extend(0.0).into(),
            sky_rotation.y_axis.extend(0.0).into(),
            sky_rotation.z_axis.extend(0.0).into(),
        ],
        viewport_size: viewport.into(),
        screen_offset: screen_offset.into(),
        star_intensity: params.star_intensity,
        star_mag_limit: params.star_mag_limit,
        star_size: params.star_size,
        star_glow_strength: params.star_glow_strength,
        star_glow_radius: params.star_glow_radius,
        star_contrast: params.star_contrast,
        sky_fov: params.sky_fov,
        sun_glow: params.sun_glow,
        sun_rays: params.sun_rays,
        sun_flare: params.sun_flare,
        sun_visible: sun.visibility.visible_fraction,
        sun_size: params.sun_size,
        sun_view_dir: sun.view_direction.into(),
        sun_disk_radius: sun.disk_radius_pixels,
        moon_model: moon.model.to_cols_array(),
        moon_brightness: params.moon_brightness,
        moon_earthshine: params.moon_earthshine,
        milky_way_intensity: params.milky_way_intensity,
        sun_glare_tint: sun.glare_tint.into(),
        sun_horizon_gain: sun.horizon_gain,
        sun_globe_center: sun.globe.center.into(),
        sun_globe_radius: sun.globe.radius,
        sun_zone_width: sun.zone_width_pixels,
        sun_squash: sun.squash,
        sun_halo_radius: params.sun_halo_radius,
        sun_reddening: params.sun_reddening,
        atmo_sunrise_glow: params.atmo_sunrise_glow,
        atmo_sunrise_g: sun_occlusion::henyey_greenstein_asymmetry(params.atmo_sunrise_width),
        sun_flux: sun.flux,
        day_ocean: u32::from_le_bytes(inputs.tiles.ocean[0]),
        night_ocean: u32::from_le_bytes(inputs.tiles.ocean[1]),
        tile_texels: inputs.tiles.tile as f32,
        tile_gutter: inputs.tiles.gutter as f32,
        _pad11: 0.0,
        day_ocean_shift: ocean_shift(params.day_ocean_color, inputs.fills[0]),
        _pad12: 0.0,
        night_ocean_shift: ocean_shift(params.night_ocean_color, inputs.fills[1]),
        _pad13: 0.0,
        eclipse_moon: shadow.map_or([0.0; 3], |shadow| shadow.moon.into()),
        eclipse_moon_to_sun: shadow.map_or(0.0, |shadow| shadow.moon_to_sun),
        eclipse_axis: shadow.map_or([0.0; 3], |shadow| shadow.axis.into()),
        eclipse_strength: look.map_or(0.0, |look| look.strength),
        eclipse_moon_radius: eclipse::MOON_RADIUS,
        eclipse_sun_radius: eclipse::SUN_RADIUS,
        eclipse_earth_radius: eclipse::EQUATORIAL_RADIUS,
        eclipse_earth_e2: eclipse::ECCENTRICITY_SQUARED,
        eclipse_umbra: look.map_or(0.0, |look| look.umbra),
        eclipse_reach: look.map_or(0.0, |look| look.reach),
        eclipse_falloff: look.map_or(0.0, |look| look.falloff),
        eclipse_darkest: look.map_or(0.0, |look| look.darkest),
        eclipse_ring_radii: rings.radii,
        eclipse_ring_weights: rings.weights,
    };
    queue.write_buffer(uniform_buffer, 0, bytemuck::cast_slice(&[uniforms]));
    moon_drawn
}

/// Encode and submit a render pass with the given target and bind group.
///
/// Draw order: the Milky Way, stars and planets, the Sun's disk, the Moon, the
/// Earth sphere, the cloud overlay (alpha blended), Rayleigh scattering
/// (premultiplied alpha), nightglow orange and green (additive), and the Sun's
/// glare. The Milky Way is first because it is the background every other
/// celestial draw sits on. The Moon
/// is after the disk so a Moon crossing the Sun covers its body, and before the
/// Earth so the painted globe covers the Moon. Clouds draw
/// before the atmosphere because they are in the troposphere, well below the
/// scattering and airglow layers; the glare draws after all of it because it
/// forms in the observer rather than in the scene. The shell overlays reuse
/// the already-bound vertex and index buffers from the Earth draw, and the two
/// sun quads bind nothing at all.
#[expect(
    clippy::too_many_arguments,
    reason = "one parameter per draw the pass can make"
)]
pub(super) fn encode_and_submit(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    target: &RenderTarget,
    milky_way: Option<MilkyWay<'_>>,
    stars: Option<Stars<'_>>,
    sun: Option<Sun<'_>>,
    moon: Option<Moon<'_>>,
    earth: &Earth<'_>,
    overlays: &Overlays<'_>,
) {
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("sphere_encoder"),
    });

    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sphere_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target.color_view,
                depth_slice: None,
                resolve_target: target.resolve_target,
                ops: wgpu::Operations {
                    // Near black, and unconditionally so: a checkout without the
                    // panorama's Git LFS object does not change color the day
                    // it arrives.
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.005,
                        g: 0.005,
                        b: 0.01,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: target.depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });

        // The background the rest of the sky is drawn on, and the one draw here
        // that always covers the whole frame: the sky lens has an image of
        // every pixel of it.
        if let Some(milky_way) = milky_way {
            pass.set_pipeline(milky_way.pipeline);
            pass.set_bind_group(0, milky_way.bind_group, &[]);
            pass.draw(0..4, 0..1);
        }

        if let Some(stars) = stars {
            pass.set_pipeline(stars.pipeline);
            pass.set_bind_group(0, stars.bind_group, &[]);
            pass.set_vertex_buffer(0, stars.catalog_buffer.slice(..));
            pass.draw(0..4, 0..stars.catalog_count);
            pass.set_vertex_buffer(0, stars.planet_buffer.slice(..));
            pass.draw(0..4, 0..5);
        }

        // The Sun's body belongs to the sky: drawn here, the opaque Earth
        // covers whatever falls inside its painted disc, and so does a Moon
        // crossing it, which is the next draw.
        if let Some(sun) = sun {
            pass.set_pipeline(sun.disk_pipeline);
            pass.set_bind_group(0, sun.bind_group, &[]);
            pass.draw(0..4, 0..1);
        }

        // The Moon has its own texture and so its own bind group, but the same
        // mesh as the Earth, which the Earth draw below binds and the overlay
        // shells then reuse.
        if let Some(moon) = moon {
            pass.set_pipeline(moon.pipeline);
            pass.set_bind_group(0, moon.bind_group, &[]);
            pass.set_vertex_buffer(0, earth.vertex_buffer.slice(..));
            pass.set_index_buffer(earth.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..earth.index_count, 0, 0..1);
        }

        pass.set_pipeline(earth.pipeline);
        pass.set_bind_group(0, earth.bind_group, &[]);
        pass.set_vertex_buffer(0, earth.vertex_buffer.slice(..));
        pass.set_index_buffer(earth.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..earth.index_count, 0, 0..1);

        // The shells reuse the vertex and index buffers the Earth draw bound.
        for shell in [
            overlays.cloud,
            overlays.rayleigh,
            overlays.nightglow_orange,
            overlays.nightglow_green,
        ]
        .into_iter()
        .flatten()
        {
            pass.set_pipeline(shell.pipeline);
            pass.set_bind_group(0, shell.bind_group, &[]);
            pass.draw_indexed(0..earth.index_count, 0, 0..1);
        }

        // The glare forms in the observer, so it goes over the scene rather
        // than into it, faded by how much of the disk the globe left visible.
        if let Some(sun) = sun {
            pass.set_pipeline(sun.glare_pipeline);
            pass.set_bind_group(0, sun.bind_group, &[]);
            pass.draw(0..4, 0..1);
        }
    }

    queue.submit(std::iter::once(encoder.finish()));
}

/// Write this frame's uniforms, select every optional draw, and submit the
/// pass into `target`.
///
/// The preview and the wallpaper export differ only in where they draw and at
/// what size, so everything between the two is here and a draw added to one
/// cannot be missing from the other.
pub(super) fn draw_scene(
    res: &Renderer,
    params: &OutputParams,
    bind_group: &wgpu::BindGroup,
    inputs: &FrameInputs,
    width: u32,
    height: u32,
    target: &RenderTarget,
) {
    let moon = write_uniforms(
        &res.queue,
        &res.uniform_buffer,
        params,
        width,
        height,
        inputs,
        Moon::select(res, params),
    );

    let overlays = Overlays::select(res, params, bind_group);
    let milky_way = MilkyWay::select(res, params);
    let stars = Stars::select(res, params, bind_group);
    let sun = Sun::select(res, params, bind_group);
    encode_and_submit(
        &res.device,
        &res.queue,
        target,
        milky_way,
        stars,
        sun,
        moon,
        &Earth::new(res, bind_group),
        &overlays,
    );
}

/// Encode and submit the preview render pass into the renderer's own texture.
#[tracing::instrument(level = "trace", skip_all, fields(width = res.render_width, height = res.render_height))]
pub(super) fn execute_render_pass(
    res: &Renderer,
    params: &OutputParams,
    bind_group: &wgpu::BindGroup,
    inputs: &FrameInputs,
) {
    let resolve_view = res
        .render_texture
        .create_view(&wgpu::TextureViewDescriptor::default());
    let target = RenderTarget::new(
        &resolve_view,
        res.msaa_texture_view.as_ref(),
        &res.depth_texture,
        res.msaa_depth_view.as_ref(),
    );

    draw_scene(
        res,
        params,
        bind_group,
        inputs,
        res.render_width,
        res.render_height,
        &target,
    );
}

/// The Milky Way's draw, with the bind group holding the panorama.
#[derive(Clone, Copy)]
pub(super) struct MilkyWay<'a> {
    pipeline: &'a wgpu::RenderPipeline,
    bind_group: &'a wgpu::BindGroup,
}

impl<'a> MilkyWay<'a> {
    /// Zero intensity is the switch, and a panorama whose texture has not
    /// arrived is not drawn either: it is an overlay, like the clouds and the
    /// Moon, so its absence is a sky without a band rather than something to
    /// wait for.
    pub fn select(res: &'a Renderer, params: &SceneParams) -> Option<Self> {
        if params.milky_way_intensity <= 0.0 {
            return None;
        }
        Some(Self {
            pipeline: &res.pipelines.milky_way,
            bind_group: res.milky_way_bind_group()?,
        })
    }
}

/// The star and planet resources selected for a visible celestial background.
pub(super) struct Stars<'a> {
    pipeline: &'a wgpu::RenderPipeline,
    bind_group: &'a wgpu::BindGroup,
    catalog_buffer: &'a wgpu::Buffer,
    catalog_count: u32,
    planet_buffer: &'a wgpu::Buffer,
}

impl<'a> Stars<'a> {
    pub fn select(
        res: &'a Renderer,
        params: &SceneParams,
        bind_group: &'a wgpu::BindGroup,
    ) -> Option<Self> {
        (params.star_intensity > 0.0).then_some(Self {
            pipeline: &res.pipelines.star,
            bind_group,
            catalog_buffer: &res.star_buffer,
            catalog_count: crate::assets::stars::embedded_catalog()
                .visible_count(params.star_mag_limit),
            planet_buffer: &res.planet_buffer,
        })
    }
}

/// The two sun draws, selected together because one switch governs both.
#[derive(Clone, Copy)]
pub(super) struct Sun<'a> {
    disk_pipeline: &'a wgpu::RenderPipeline,
    glare_pipeline: &'a wgpu::RenderPipeline,
    bind_group: &'a wgpu::BindGroup,
}

impl<'a> Sun<'a> {
    /// Zero glare takes the Sun out of the scene entirely, body included: the
    /// slider is the switch as well as the strength.
    pub fn select(
        res: &'a Renderer,
        params: &SceneParams,
        bind_group: &'a wgpu::BindGroup,
    ) -> Option<Self> {
        (params.sun_glow > 0.0).then_some(Self {
            disk_pipeline: &res.pipelines.sun_disk,
            glare_pipeline: &res.pipelines.sun_glare,
            bind_group,
        })
    }
}

/// The Moon's draw, with the bind group holding its own surface texture.
#[derive(Clone, Copy)]
pub(super) struct Moon<'a> {
    pipeline: &'a wgpu::RenderPipeline,
    bind_group: &'a wgpu::BindGroup,
}

impl<'a> Moon<'a> {
    /// Zero brightness is the switch, and a Moon whose texture has not arrived
    /// is not drawn either: it is an overlay, like the clouds, so its absence
    /// is a picture without a Moon rather than something to wait for.
    ///
    /// The third condition, whether this frame's geometry puts a silhouette on
    /// screen at all, is applied by [`write_uniforms`], which hands back what
    /// is left.
    pub fn select(res: &'a Renderer, params: &SceneParams) -> Option<Self> {
        if params.moon_brightness <= 0.0 {
            return None;
        }
        Some(Self {
            pipeline: &res.pipelines.moon,
            bind_group: res.moon_bind_group()?,
        })
    }
}

/// The globe's own draw, and the mesh every shell after it reuses.
pub(super) struct Earth<'a> {
    pipeline: &'a wgpu::RenderPipeline,
    bind_group: &'a wgpu::BindGroup,
    vertex_buffer: &'a wgpu::Buffer,
    index_buffer: &'a wgpu::Buffer,
    index_count: u32,
}

impl<'a> Earth<'a> {
    /// The one draw of the pass that is never optional: whatever else a frame
    /// leaves out, the globe is in it.
    pub fn new(res: &'a Renderer, bind_group: &'a wgpu::BindGroup) -> Self {
        Self {
            pipeline: &res.pipelines.sphere,
            bind_group,
            vertex_buffer: &res.vertex_buffer,
            index_buffer: &res.index_buffer,
            index_count: res.index_count,
        }
    }
}

/// One overlay shell's draw, over the mesh the Earth left bound.
#[derive(Clone, Copy)]
pub(super) struct Overlay<'a> {
    pipeline: &'a wgpu::RenderPipeline,
    bind_group: &'a wgpu::BindGroup,
}

/// Which optional overlay shells to draw for a frame, and with which bind
/// group. Shared by the preview pass and the wallpaper export so the two
/// cannot drift apart.
pub(super) struct Overlays<'a> {
    pub rayleigh: Option<Overlay<'a>>,
    pub nightglow_orange: Option<Overlay<'a>>,
    pub nightglow_green: Option<Overlay<'a>>,
    pub cloud: Option<Overlay<'a>>,
}

impl<'a> Overlays<'a> {
    /// Atmosphere shells reuse the Earth's bind group (their fragment shaders
    /// ignore the texture bindings). Clouds need their own, and only exist once
    /// the cloud texture has been uploaded.
    pub fn select(
        res: &'a Renderer,
        params: &SceneParams,
        bind_group: &'a wgpu::BindGroup,
    ) -> Self {
        let atmo = |on: bool, pipeline: &'a wgpu::RenderPipeline| {
            on.then_some(Overlay {
                pipeline,
                bind_group,
            })
        };
        let rayleigh_on = params.effective_rayleigh_intensity() > 0.0;
        let nightglow_on = params.effective_nightglow_intensity() > 0.0;
        Self {
            rayleigh: atmo(rayleigh_on, &res.pipelines.rayleigh),
            nightglow_orange: atmo(nightglow_on, &res.pipelines.nightglow_orange),
            nightglow_green: atmo(nightglow_on, &res.pipelines.nightglow_green),
            cloud: res
                .cloud_bind_group
                .as_ref()
                .filter(|_| params.draws_clouds())
                .map(|bind_group| Overlay {
                    pipeline: &res.pipelines.cloud,
                    bind_group,
                }),
        }
    }
}

/// Read back a 2D `Rgba8Unorm` texture as raw RGBA8 pixel data, through a
/// staging buffer made for this one read.
pub fn read_texture_rgba8(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, String> {
    let readback = readback_buffer(device, width, height);
    read_texture_rgba8_into(device, queue, texture, width, height, &readback)
}

/// Bytes a row of a `width` wide RGBA8 texture takes in a staging buffer,
/// which a buffer-texture copy aligns to 256.
fn padded_row_bytes(width: u32) -> u32 {
    (width * 4).next_multiple_of(256)
}

/// A staging buffer [`read_texture_rgba8_into`] can read a `width` by `height`
/// RGBA8 texture into, as many times as it likes.
pub(super) fn readback_buffer(device: &wgpu::Device, width: u32, height: u32) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: u64::from(padded_row_bytes(width)) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    })
}

/// Read back a 2D `Rgba8Unorm` texture through `readback`, a buffer from
/// [`readback_buffer`] for the same size: copy the texture into it, map it
/// synchronously, strip the row padding, and unmap it again.
///
/// Losing the device mid-readback is an ordinary event on Windows, where a
/// driver update or a reset takes it out from under a running process. This is
/// the wallpaper export and the preview readback, so it fails one frame rather
/// than the engine thread. A buffer whose read failed may be left mapped or
/// waiting on a map, so a caller that keeps one lets it go on an error.
pub(super) fn read_texture_rgba8_into(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    width: u32,
    height: u32,
    readback: &wgpu::Buffer,
) -> Result<Vec<u8>, String> {
    let bytes_per_row = padded_row_bytes(width);

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(std::iter::once(encoder.finish()));

    let slice = readback.slice(..);
    let (tx, rx) = mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        // A lost device returns below with the receiver dropped, and this
        // callback can still run afterwards; failing to send is that case.
        let _ = tx.send(result);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| format!("the GPU device was lost while reading pixels back: {e}"))?;
    rx.recv()
        .map_err(|_| "the readback never reported whether it was mapped".to_owned())?
        .map_err(|e| format!("the readback buffer could not be mapped: {e}"))?;

    let mapped = slice
        .get_mapped_range()
        .map_err(|e| format!("the readback buffer could not be read: {e}"))?;
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for row in 0..height {
        let start = (row * bytes_per_row) as usize;
        let end = start + (width * 4) as usize;
        pixels.extend_from_slice(&mapped[start..end]);
    }
    drop(mapped);
    readback.unmap();

    Ok(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shift is zero, bit for bit, wherever nothing is to move.
    #[test]
    fn the_ocean_shift_is_exactly_zero_where_nothing_moves() {
        let fill = [10, 30, 60, 255];
        let zero = |shift: [f32; 3]| shift.iter().all(|&c| c.to_bits() == 0);
        assert!(zero(ocean_shift(Rgb8::new(10, 30, 60), Some(fill))));
        assert!(zero(ocean_shift(Rgb8::new(200, 0, 255), None)), "no floor");
        assert!(
            zero(ocean_shift(Rgb8::new(200, 0, 255), Some([10, 30, 60, 0]))),
            "a pack without an ocean color"
        );
    }

    #[test]
    fn the_ocean_shift_is_the_signed_difference_over_255() {
        let shift = ocean_shift(Rgb8::new(255, 30, 0), Some([10, 30, 60, 255]));
        approx::assert_relative_eq!(shift[0], 245.0 / 255.0);
        assert_eq!(shift[1].to_bits(), 0, "an equal channel is exactly zero");
        approx::assert_relative_eq!(shift[2], -60.0 / 255.0);
    }

    /// Added to the fill's own value as the sampler returns it, the shift lands
    /// within half a level of the chosen color for every channel value, so an
    /// open water texel of the fill is stored as the chosen color.
    #[test]
    fn the_fill_plus_its_shift_rounds_to_the_chosen_color() {
        for chosen in 0..=u8::MAX {
            for fill in [0_u8, 5, 10, 30, 60, 128, 255] {
                let shift = ocean_shift(Rgb8::new(chosen, 0, 0), Some([fill, 0, 0, 255]))[0];
                let drawn = (f32::from(fill) / 255.0 + shift).clamp(0.0, 1.0) * 255.0;
                assert!(
                    (drawn - f32::from(chosen)).abs() < 0.01,
                    "fill {fill}, chosen {chosen}, drawn {drawn}"
                );
            }
        }
    }

    #[test]
    fn only_day_and_night_take_the_shells_off_the_sun() {
        assert_eq!(shell_lighting_flags(TextureMode::Grid), 0);
        assert_eq!(shell_lighting_flags(TextureMode::Blend), 0);

        let day = shell_lighting_flags(TextureMode::Day);
        let night = shell_lighting_flags(TextureMode::Night);
        assert_ne!(day, 0, "Day lights the shells evenly");
        assert_ne!(night, 0, "Night lights the shells evenly");
        assert_eq!(day & night, 0, "Day and Night are told apart");
        assert_eq!(
            (day | night) & (FLAG_DIFFUSE | FLAG_NIGHT_ALONE),
            0,
            "the shells' lighting shares no bit with the surface's flags"
        );
    }

    #[test]
    fn a_mode_index_nothing_names_keeps_the_shells_under_the_sun() {
        for index in [-1, 4, i32::MAX] {
            assert_eq!(shell_lighting_flags(TextureMode::from_index(index)), 0);
        }
    }
}
