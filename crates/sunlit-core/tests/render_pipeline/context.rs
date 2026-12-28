//! The device every case shares, the bindings and targets they draw with, and
//! the helpers that read a frame.

use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use wgpu::util::DeviceExt;

use sunlit_core::geometry::sphere::{Vertex, generate_uv_sphere};
use sunlit_core::renderer::uniforms::Uniforms;

use crate::common;

/// Build a perspective MVP matrix looking at the origin from distance 3.5.
fn test_mvp(width: u32, height: u32) -> [f32; 16] {
    test_mvp_with_eye(width, height, glam::Vec3::new(0.0, 0.0, 3.5))
}

/// Build a perspective MVP matrix looking at the origin from a custom eye position.
pub(crate) fn test_mvp_with_eye(width: u32, height: u32, eye: glam::Vec3) -> [f32; 16] {
    let center = glam::Vec3::ZERO;
    let up = glam::Vec3::Y;
    let view = glam::camera::rh::view::look_at_mat4(eye, center, up);
    #[allow(clippy::cast_precision_loss)]
    let aspect = width as f32 / height as f32;
    let proj =
        glam::camera::rh::proj::directx::perspective(20.0_f32.to_radians(), aspect, 0.1, 100.0);
    (proj * view).to_cols_array()
}

/// The two shader files the renderer concatenates, with a probe appended.
///
/// Every entry point a test compiles reads production's own declarations, so a
/// field or a function it names is the one `sphere.wgsl` declares.
pub(crate) fn production_shaders(probe: &str) -> String {
    format!(
        "{}\n{}\n{probe}",
        include_str!("../../shaders/blend.wgsl"),
        include_str!("../../shaders/sphere.wgsl"),
    )
}

pub(crate) struct RenderContext {
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
    pub(crate) shader: wgpu::ShaderModule,
    pub(crate) pipeline: wgpu::RenderPipeline,
    pub(crate) bind_group_layout: wgpu::BindGroupLayout,
    pub(crate) vertex_buffer: wgpu::Buffer,
    pub(crate) index_buffer: wgpu::Buffer,
    pub(crate) index_count: u32,
    pub(crate) uniform_buffer: wgpu::Buffer,
    pub(crate) sampler: wgpu::Sampler,
    /// The renderer's own surface sampler, which the cube path reads through.
    pub(crate) surface_sampler: wgpu::Sampler,
    /// A 1x1 black cube for every cube place a case leaves empty.
    pub(crate) dummy_cube: wgpu::TextureView,
    /// A one-layer black tile array and a page table of one cell per face that
    /// draws the floor, for every case that draws no tile.
    pub(crate) dummy_tiles: [wgpu::TextureView; 2],
    /// A 1x1 black texture at binding 3, which reads as no clear-sky
    /// background.
    pub(crate) dummy_background: wgpu::TextureView,
}

#[allow(clippy::too_many_lines)]
fn create_render_context() -> RenderContext {
    let ctx = common::create_gpu_context(false);
    let device = ctx.device;
    let queue = ctx.queue;

    let mesh = generate_uv_sphere(32, 32);

    let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("test_vertices"),
        contents: bytemuck::cast_slice(&mesh.vertices),
        usage: wgpu::BufferUsages::VERTEX,
    });

    let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("test_indices"),
        contents: bytemuck::cast_slice(&mesh.indices),
        usage: wgpu::BufferUsages::INDEX,
    });

    let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("test_uniforms"),
        size: std::mem::size_of::<Uniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("test_sampler"),
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        ..Default::default()
    });

    let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("test_bind_group_layout"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            cube_entry(4),
            cube_entry(5),
            cube_entry(6),
            wgpu::BindGroupLayoutEntry {
                binding: 7,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2Array,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 8,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Uint,
                    view_dimension: wgpu::TextureViewDimension::D2Array,
                    multisampled: false,
                },
                count: None,
            },
        ],
    });
    let dummy_cube = create_solid_cube(&device, &queue, [[0, 0, 0, 255]; 6]);
    let dummy_background = create_solid_texture(&device, &queue, [0, 0, 0, 255]);
    let dummy_tiles = create_dummy_tiles(&device, &queue);
    let surface_sampler = device.create_sampler(
        &sunlit_core::renderer::surface_sampler_descriptor(ctx.cpu_adapter),
    );

    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("test_pipeline_layout"),
        bind_group_layouts: &[Some(&bind_group_layout)],
        immediate_size: 0,
    });

    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("test_sphere_shader"),
        source: wgpu::ShaderSource::Wgsl(production_shaders("").into()),
    });

    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("test_pipeline"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            buffers: &[Some(Vertex::buffer_layout())],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba8Unorm,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: 1,
            mask: !0,
            alpha_to_coverage_enabled: false,
        },
        multiview_mask: None,
        cache: None,
    });

    #[allow(clippy::cast_possible_truncation)]
    let index_count = mesh.indices.len() as u32;

    RenderContext {
        device,
        queue,
        shader,
        pipeline,
        bind_group_layout,
        vertex_buffer,
        index_buffer,
        index_count,
        uniform_buffer,
        sampler,
        surface_sampler,
        dummy_cube,
        dummy_tiles,
        dummy_background,
    }
}

/// A one-layer black tile array and a page table of one floor cell per face.
fn create_dummy_tiles(device: &wgpu::Device, queue: &wgpu::Queue) -> [wgpu::TextureView; 2] {
    let texture = |label, format, layers, data: &[u8]| {
        device
            .create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: 1,
                        height: 1,
                        depth_or_array_layers: layers,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                data,
            )
            .create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            })
    };
    [
        texture(
            "dummy_tile_array",
            wgpu::TextureFormat::Rgba8Unorm,
            1,
            &[0, 0, 0, 255],
        ),
        texture(
            "dummy_page_table",
            wgpu::TextureFormat::R32Uint,
            6,
            &[0; 24],
        ),
    ]
}

static RENDER_CTX: LazyLock<Mutex<RenderContext>> =
    LazyLock::new(|| Mutex::new(create_render_context()));

pub(crate) fn render_ctx() -> MutexGuard<'static, RenderContext> {
    RENDER_CTX.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Clear color: dark navy (matches production)
pub(crate) const CLEAR_COLOR: wgpu::Color = wgpu::Color {
    r: 0.02,
    g: 0.02,
    b: 0.05,
    a: 1.0,
};

/// Create a 1x1 solid-color texture.
pub(crate) fn create_solid_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    rgba: [u8; 4],
) -> wgpu::TextureView {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("solid_texture"),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4),
            rows_per_image: Some(1),
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    tex.create_view(&wgpu::TextureViewDescriptor::default())
}

/// A cube texture binding of the production layout.
fn cube_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::Cube,
            multisampled: false,
        },
        count: None,
    }
}

/// An RGBA8 cube `size` texels wide with one level, face `f` from
/// `texels(f)`, in cube layer order.
pub(crate) fn create_cube(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    size: u32,
    texels: impl Fn(usize) -> Vec<u8>,
) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("test_cube"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 6,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for face in 0..6_u32 {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: face,
                },
                aspect: wgpu::TextureAspect::All,
            },
            &texels(face as usize),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * size),
                rows_per_image: Some(size),
            },
            wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
        );
    }
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::Cube),
        ..Default::default()
    })
}

/// A 1x1 cube with one solid color per face.
pub(crate) fn create_solid_cube(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    faces: [[u8; 4]; 6],
) -> wgpu::TextureView {
    create_cube(device, queue, 1, |face| faces[face].to_vec())
}

/// A bind group of the production layout, with no tiles.
pub(crate) fn test_bind_group(
    ctx: &RenderContext,
    flat: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
    cubes: [&wgpu::TextureView; 3],
) -> wgpu::BindGroup {
    let [tiles, pages] = &ctx.dummy_tiles;
    bind_group_with(ctx, flat, sampler, cubes, [tiles, pages])
}

/// A bind group of the production layout, with the tile array and the page
/// table `tiles`.
pub(crate) fn bind_group_with(
    ctx: &RenderContext,
    flat: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
    cubes: [&wgpu::TextureView; 3],
    tiles: [&wgpu::TextureView; 2],
) -> wgpu::BindGroup {
    bind_group_of(ctx, [flat, &ctx.dummy_background], sampler, cubes, tiles)
}

/// The cloud draw's group: the map and its clear-sky background, the water
/// mask in the third cube place.
pub(crate) fn cloud_bind_group(
    ctx: &RenderContext,
    map: &wgpu::TextureView,
    background: &wgpu::TextureView,
    mask: &wgpu::TextureView,
) -> wgpu::BindGroup {
    let [tiles, pages] = &ctx.dummy_tiles;
    let dummy = &ctx.dummy_cube;
    bind_group_of(
        ctx,
        [map, background],
        &ctx.sampler,
        [dummy, dummy, mask],
        [tiles, pages],
    )
}

/// A bind group of the production layout: `flat` at bindings 1 and 3.
fn bind_group_of(
    ctx: &RenderContext,
    flat: [&wgpu::TextureView; 2],
    sampler: &wgpu::Sampler,
    cubes: [&wgpu::TextureView; 3],
    tiles: [&wgpu::TextureView; 2],
) -> wgpu::BindGroup {
    let view = wgpu::BindingResource::TextureView;
    let [flat, background] = flat;
    ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("test_bind_group"),
        layout: &ctx.bind_group_layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: ctx.uniform_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: view(flat),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: view(background),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: view(cubes[0]),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: view(cubes[1]),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: view(cubes[2]),
            },
            wgpu::BindGroupEntry {
                binding: 7,
                resource: view(tiles[0]),
            },
            wgpu::BindGroupEntry {
                binding: 8,
                resource: view(tiles[1]),
            },
        ],
    })
}

/// Render a frame from a solid day color and a solid night color and return
/// the RGBA8 pixel data.
///
/// The day color's alpha is the water: 255 is land and 128 open water, as the
/// shader reads a water cube of 254, so a case states a surface in one color
/// apiece.
pub(crate) fn render_frame(
    ctx: &RenderContext,
    uniforms: &Uniforms,
    day: [u8; 4],
    night: [u8; 4],
    width: u32,
    height: u32,
) -> Vec<u8> {
    let water = u8::try_from((255 - u16::from(day[3])) * 2).unwrap_or(u8::MAX);
    let day_cube = create_solid_cube(&ctx.device, &ctx.queue, [[day[0], day[1], day[2], 255]; 6]);
    let night_cube = create_solid_cube(&ctx.device, &ctx.queue, [night; 6]);
    let water_cube = create_solid_cube(&ctx.device, &ctx.queue, [[water, 0, 0, 255]; 6]);
    render_cube_frame(
        ctx,
        uniforms,
        [&day_cube, &night_cube, &water_cube],
        width,
        height,
    )
}

/// Render a frame from the day, night and water cubes through the surface
/// sampler and return the RGBA8 pixel data.
pub(crate) fn render_cube_frame(
    ctx: &RenderContext,
    uniforms: &Uniforms,
    cubes: [&wgpu::TextureView; 3],
    width: u32,
    height: u32,
) -> Vec<u8> {
    let flat = create_solid_texture(&ctx.device, &ctx.queue, [0, 0, 0, 255]);
    let bind_group = test_bind_group(ctx, &flat, &ctx.surface_sampler, cubes);
    render_with(ctx, uniforms, &bind_group, width, height)
}

/// Render the globe with `bind_group` and return the RGBA8 pixel data.
pub(crate) fn render_with(
    ctx: &RenderContext,
    uniforms: &Uniforms,
    bind_group: &wgpu::BindGroup,
    width: u32,
    height: u32,
) -> Vec<u8> {
    ctx.queue
        .write_buffer(&ctx.uniform_buffer, 0, bytemuck::cast_slice(&[*uniforms]));

    let render_texture = ctx.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("test_render_target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });

    let depth_texture = ctx.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("test_depth"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });

    let color_view = render_texture.create_view(&wgpu::TextureViewDescriptor::default());
    let depth_view = depth_texture.create_view(&wgpu::TextureViewDescriptor::default());

    let mut encoder = ctx
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());

    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("test_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &color_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(CLEAR_COLOR),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });

        pass.set_pipeline(&ctx.pipeline);
        pass.set_bind_group(0, bind_group, &[]);
        pass.set_vertex_buffer(0, ctx.vertex_buffer.slice(..));
        pass.set_index_buffer(ctx.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..ctx.index_count, 0, 0..1);
    }

    ctx.queue.submit(std::iter::once(encoder.finish()));

    common::read_texture_rgba8(&ctx.device, &ctx.queue, &render_texture, width, height)
        .expect("reading the render target back")
}

/// Count pixels that are NOT the clear color.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(crate) fn count_non_clear_pixels(pixels: &[u8]) -> usize {
    let clear_r = (CLEAR_COLOR.r * 255.0) as u8;
    let clear_g = (CLEAR_COLOR.g * 255.0) as u8;
    let clear_b = (CLEAR_COLOR.b * 255.0) as u8;

    pixels
        .chunks(4)
        .filter(|px| {
            let dr = px[0].abs_diff(clear_r);
            let dg = px[1].abs_diff(clear_g);
            let db = px[2].abs_diff(clear_b);
            dr > 1 || dg > 1 || db > 1
        })
        .count()
}

/// Average luminance of pixels in a rectangular region.
pub(crate) fn avg_luminance_region(
    pixels: &[u8],
    width: u32,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
) -> f64 {
    let mut sum = 0.0_f64;
    let mut count = 0u64;
    for y in y0..y1 {
        for x in x0..x1 {
            let idx = ((y * width + x) * 4) as usize;
            let r = f64::from(pixels[idx]);
            let g = f64::from(pixels[idx + 1]);
            let b = f64::from(pixels[idx + 2]);
            sum += 0.2126 * r + 0.7152 * g + 0.0722 * b;
            count += 1;
        }
    }
    #[allow(clippy::cast_precision_loss)]
    {
        sum / count as f64
    }
}

/// Helper: default uniforms with identity color correction and no clouds.
#[expect(
    clippy::cast_precision_loss,
    reason = "test viewport dimensions are small integers"
)]
#[expect(clippy::too_many_lines, reason = "one line per field of the block")]
pub(crate) fn default_test_uniforms(size: u32) -> Uniforms {
    Uniforms {
        mvp: test_mvp(size, size),
        sun_dir: [0.0, 0.0, 1.0],
        terminator_width: -1.0,
        flags: 0,
        diffuse_floor: 0.1,
        diffuse_ramp: 0.6,
        _pad: 0.0,
        eye_pos: [0.0, 0.0, 3.5],
        _pad2: 0.0,
        spec_shininess: 150.0,
        spec_intensity: 0.0,
        fresnel_mix: 0.0,
        fresnel_exp: 5.0,
        day_gamma: 1.0,
        day_saturation: 1.0,
        night_gamma: 1.0,
        night_saturation: 1.0,
        cloud_sphere_radius: 1.0015,
        cloud_opacity: 0.0,
        cloud_floor_land: 0.0,
        cloud_gamma_land: 1.0,
        rayleigh_intensity: 0.0,
        rayleigh_sharpness: 50.0,
        nightglow_intensity: 0.0,
        nightglow_falloff: 15.0,
        nightglow_balance: 0.37,
        rayleigh_radius: 1.003,
        nightglow_orange_radius: 1.014,
        nightglow_green_radius: 1.015,
        rayleigh_haze: 0.55,
        cloud_night: 0.35,
        cloud_terminator: sunlit_core::params::CLOUD_TERMINATOR_WIDTH,
        cloud_haze_equator: 0.0,
        sky_view: glam::Mat4::IDENTITY.to_cols_array(),
        world_from_eqj: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
        viewport_size: [size as f32, size as f32],
        screen_offset: [0.0, 0.0],
        star_intensity: 2.0,
        star_mag_limit: 6.5,
        star_size: 1.0,
        star_glow_strength: 0.5,
        star_glow_radius: 8.0,
        star_contrast: 0.3,
        sky_fov: 140.0,
        // These GPU cases render the Earth and its shells; the Sun's own two
        // draws are covered by the engine and golden suites, and leaving the
        // glare out here keeps a shading assertion measuring shading.
        sun_glow: 0.0,
        sun_rays: 0.0,
        sun_flare: 0.0,
        sun_visible: 1.0,
        sun_size: 1.0,
        sun_view_dir: [0.0, 0.0, -1.0],
        sun_disk_radius: 2.0,
        moon_model: MOON_MODEL_IDENTITY,
        moon_brightness: 0.0,
        moon_earthshine: 0.0,
        // These cases bind the Earth's own texture rather than a panorama, and
        // the layer's draw is not among the ones they encode.
        milky_way_intensity: 0.0,
        cloud_opacity_night: 0.55,
        sun_glare_tint: [1.0, 1.0, 1.0],
        sun_horizon_gain: 1.0,
        // A globe of a hundred pixels with a ten pixel band around it, so the
        // shell's own forward lobe has a height to read even where these cases
        // draw no Sun.
        sun_globe_center: [size as f32 * 0.5, size as f32 * 0.5],
        sun_globe_radius: 100.0,
        sun_zone_width: 10.0,
        sun_squash: 1.0,
        sun_halo_radius: 3.0,
        sun_reddening: 1.0,
        atmo_sunrise_glow: 0.0,
        atmo_sunrise_g: 0.5,
        sun_flux: 1.0,
        day_ocean: 0,
        night_ocean: 0,
        tile_texels: 0.0,
        tile_gutter: 0.0,
        cloud_floor_ocean: 0.0,
        cloud_gamma_ocean: 1.0,
        cloud_haze_pole: 0.0,
        cloud_haze_latitude: 60.0,
        cloud_haze_band: 20.0,
        _pad11: 0.0,
        day_ocean_shift: [0.0; 3],
        _pad12: 0.0,
        night_ocean_shift: [0.0; 3],
        _pad13: 0.0,
        eclipse_moon: [0.0; 3],
        eclipse_moon_to_sun: 0.0,
        eclipse_axis: [0.0; 3],
        eclipse_strength: 0.0,
        eclipse_moon_radius: sunlit_core::scene::eclipse::MOON_RADIUS,
        eclipse_sun_radius: sunlit_core::scene::eclipse::SUN_RADIUS,
        eclipse_earth_radius: sunlit_core::scene::eclipse::EQUATORIAL_RADIUS,
        eclipse_earth_e2: sunlit_core::scene::eclipse::ECCENTRICITY_SQUARED,
        eclipse_umbra: 0.0,
        eclipse_reach: 1.0,
        eclipse_falloff: 0.5,
        eclipse_darkest: 0.0,
        eclipse_ring_radii: sunlit_core::scene::eclipse::limb_rings().radii,
        eclipse_ring_weights: sunlit_core::scene::eclipse::limb_rings().weights,
    }
}

/// A model matrix that puts a unit Moon at the world origin. These cases draw
/// no Moon (`moon_brightness` is zero), so what it has to be is valid rather
/// than meaningful.
const MOON_MODEL_IDENTITY: [f32; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

/// Average luminance of non-clear pixels in the frame.
pub(crate) fn avg_luminance_non_clear(pixels: &[u8]) -> f64 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let clear_r = (CLEAR_COLOR.r * 255.0) as u8;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let clear_g = (CLEAR_COLOR.g * 255.0) as u8;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let clear_b = (CLEAR_COLOR.b * 255.0) as u8;

    let mut sum = 0.0_f64;
    let mut count = 0u64;
    for px in pixels.chunks(4) {
        let dr = px[0].abs_diff(clear_r);
        let dg = px[1].abs_diff(clear_g);
        let db = px[2].abs_diff(clear_b);
        if dr > 1 || dg > 1 || db > 1 {
            let r = f64::from(px[0]);
            let g = f64::from(px[1]);
            let b = f64::from(px[2]);
            sum += 0.2126 * r + 0.7152 * g + 0.0722 * b;
            count += 1;
        }
    }
    if count == 0 {
        return 0.0;
    }
    #[allow(clippy::cast_precision_loss)]
    {
        sum / count as f64
    }
}

/// Uniforms for a square frame looking at the globe's center from along
/// `axis`, the day surface alone.
pub(crate) fn looking_along(size: u32, axis: glam::Vec3) -> Uniforms {
    looking_along_from(size, axis, 3.5)
}

/// [`looking_along`] from `distance` radii away.
pub(crate) fn looking_along_from(size: u32, axis: glam::Vec3, distance: f32) -> Uniforms {
    let eye = axis * distance;
    let up = if axis.y.abs() > 0.5 {
        glam::Vec3::Z
    } else {
        glam::Vec3::Y
    };
    let view = glam::camera::rh::view::look_at_mat4(eye, glam::Vec3::ZERO, up);
    let proj = glam::camera::rh::proj::directx::perspective(20.0_f32.to_radians(), 1.0, 0.1, 100.0);
    Uniforms {
        mvp: (proj * view).to_cols_array(),
        eye_pos: eye.into(),
        ..default_test_uniforms(size)
    }
}

/// The RGB of the pixel at the middle of a square frame.
pub(crate) fn middle_pixel(pixels: &[u8], size: u32) -> [u8; 3] {
    let at = (((size / 2) * size + size / 2) * 4) as usize;
    [pixels[at], pixels[at + 1], pixels[at + 2]]
}

/// Whether two colors agree within `tolerance` on every channel.
pub(crate) fn close(a: [u8; 3], b: [u8; 3], tolerance: u8) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tolerance)
}

/// The unit normal of the sphere where the ray through the middle of pixel
/// `(x, y)` of a square frame `size` wide first meets it, for a frame drawn
/// with the inverse of `inverse`.
pub(crate) fn normal_under_pixel(
    inverse: glam::DMat4,
    size: u32,
    x: u32,
    y: u32,
) -> Option<glam::DVec3> {
    let ndc_x = (f64::from(x) + 0.5) / f64::from(size) * 2.0 - 1.0;
    let ndc_y = 1.0 - (f64::from(y) + 0.5) / f64::from(size) * 2.0;
    let near = inverse.project_point3(glam::DVec3::new(ndc_x, ndc_y, 0.0));
    let far = inverse.project_point3(glam::DVec3::new(ndc_x, ndc_y, 1.0));
    let ray = (far - near).normalize();
    let half_b = near.dot(ray);
    let discriminant = half_b * half_b - (near.length_squared() - 1.0);
    (discriminant >= 0.0).then(|| (near + ray * (-half_b - discriminant.sqrt())).normalize())
}

/// Bit 2 of `Uniforms::flags`: the cube drawn alone is the night floor.
pub(crate) const FLAG_NIGHT_ALONE: u32 = 4;
