//! The rules both sides of the boundary spell out, in WGSL and on the CPU.

use wgpu::util::DeviceExt;

use sunlit_core::renderer::uniforms::Uniforms;

use crate::common;
use crate::context::{RenderContext, default_test_uniforms, production_shaders, render_ctx};

/// A compute entry point appended to the production shaders, so what it
/// evaluates is the source the renderer compiles rather than a copy of it.
const SHARED_RULE_PROBE: &str = "
@group(1) @binding(0) var<storage, read_write> rule_out: array<f32>;
@group(1) @binding(1) var<storage, read> rule_heights: array<f32>;

@compute @workgroup_size(1)
fn shared_rule_probe() {
    rule_out[0] = output_pixel_scale();
    rule_out[1] = sky_lens_edge_radius();
    for (var i = 0u; i < arrayLength(&rule_heights); i = i + 1u) {
        let transmitted = limb_transmission_km(rule_heights[i]);
        rule_out[2u + i * 4u] = transmitted.r;
        rule_out[3u + i * 4u] = transmitted.g;
        rule_out[4u + i * 4u] = transmitted.b;
        rule_out[5u + i * 4u] = limb_disk_amplitude(transmitted.g);
    }
}
";

/// A second entry point beside it for the fourth rule, the light the Moon's
/// shadow leaves and the shade it is drawn with, which takes points rather
/// than one value per uniform.
const ECLIPSE_RULE_PROBE: &str = "
@group(1) @binding(2) var<storage, read> eclipse_points: array<vec4<f32>>;
@group(1) @binding(3) var<storage, read_write> eclipse_out: array<f32>;

@compute @workgroup_size(1)
fn eclipse_rule_probe() {
    for (var i = 0u; i < arrayLength(&eclipse_points); i = i + 1u) {
        let point = eclipse_points[i];
        eclipse_out[2u * i] = eclipse_light(point.xyz, point.w);
        eclipse_out[2u * i + 1u] = eclipse_shade(point.xyz, point.w);
    }
}
";

/// The heights the fourth rule is compared at: the globe, the cloud shell's
/// and the Rayleigh shell's.
const ECLIPSE_HEIGHTS: [f32; 3] = [0.0, 0.0015, 0.015];

/// Directions along a great circle through the shadow's center: across the
/// whole penumbra and out past it, and finely through the umbra.
fn directions_across(shadow: &sunlit_core::scene::eclipse::ShadowAxis) -> Vec<glam::Vec3> {
    let (latitude, longitude) = sunlit_core::scene::eclipse::shadow_center(shadow);
    let (lat, lon) = (latitude.to_radians(), longitude.to_radians());
    let center = glam::Vec3::new(lat.cos() * lon.sin(), lat.sin(), lat.cos() * lon.cos());
    let along = center.cross(glam::Vec3::Y).normalize();
    let coarse = (-80..=80).map(|step| f32::from(i8::try_from(step).unwrap()) * 0.5);
    let fine = (-40..=40).map(|step| f32::from(i8::try_from(step).unwrap()) * 0.05);
    coarse
        .chain(fine)
        .map(|degrees| {
            let angle = degrees.to_radians();
            center * angle.cos() + along * angle.sin()
        })
        .collect()
}

/// Heights through the band the third rule is compared at: the surface, the
/// few kilometers where the disk fades out, the rows the research table names,
/// and the top of the band where the path takes nothing.
const RULE_HEIGHTS_KM: [f32; 9] = [0.0, 2.0, 5.0, 8.0, 13.0, 20.0, 27.0, 50.0, 95.565];

/// Below the density ramp's knee, on it, three points up it, and past the
/// ceiling.
const RULE_VIEWPORT_HEIGHTS: [f32; 6] = [540.0, 1080.0, 1350.0, 1620.0, 2160.0, 3240.0];

/// Under the lens's lower clamp, the narrowest a 1:4 preview derives from the
/// slider, both ends of the slider's range, the widths a 16:9 screen derives
/// from those, two only a spanned canvas derives, and over the upper clamp.
const RULE_SKY_FOVS: [f32; 11] = [
    0.5, 7.5, 30.0, 60.0, 95.0, 120.0, 180.0, 220.0, 300.0, 330.0, 400.0,
];

/// Both ends of the reddening slider and the measured atmosphere in between;
/// zero is the white Sun and has to stay exactly white.
const RULE_REDDENINGS: [f32; 3] = [0.0, 1.0, 2.0];

/// Four rules exist once in WGSL and once on the CPU, in `scene::sky_lens`,
/// `scene::limb_extinction` and `scene::eclipse`, and every
/// pairing matters at the pixel. The CPU sizes the Sun's disk with the density
/// ramp and the shader draws that disk's antialiased edge with it; the CPU
/// measures occlusion at a screen position the shader has to draw the Sun at;
/// the CPU integrates the light path over the visible disk to decide what
/// color and how bright the glare is while the shader draws the disk that glare
/// is supposed to have come from; and the CPU decides from the light the
/// Moon's shadow leaves whether a frame draws it at all, and says where the
/// shadow is, while the shader draws it.
///
/// The viewport heights avoid 1080 and below, where the ramp clamps to 1.0 and
/// any two knees agree: every golden and every engine frame renders there, so
/// nothing else in the suite can see a divergence at all.
#[test]
#[allow(clippy::too_many_lines)]
fn the_shader_and_the_cpu_agree_on_the_four_shared_rules() {
    let ctx = render_ctx();

    let shader = ctx
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shared_rule_probe_shader"),
            source: wgpu::ShaderSource::Wgsl(
                production_shaders(&format!("{SHARED_RULE_PROBE}{ECLIPSE_RULE_PROBE}")).into(),
            ),
        });
    let pipeline = ctx
        .device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("shared_rule_probe_pipeline"),
            layout: None,
            module: &shader,
            entry_point: Some("shared_rule_probe"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });

    let output_size = ((2 + RULE_HEIGHTS_KM.len() * 4) * std::mem::size_of::<f32>()) as u64;
    let output_buf = ctx.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("shared_rule_probe_output"),
        size: output_size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let heights_buf = ctx
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("shared_rule_probe_heights"),
            contents: bytemuck::cast_slice(&RULE_HEIGHTS_KM),
            usage: wgpu::BufferUsages::STORAGE,
        });
    let uniform_buf = ctx.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("shared_rule_probe_uniforms"),
        size: std::mem::size_of::<Uniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let uniform_group = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: uniform_buf.as_entire_binding(),
        }],
    });
    let output_group = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(1),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: output_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: heights_buf.as_entire_binding(),
            },
        ],
    });

    let probe = |height: f32, sky_fov: f32, reddening: f32| {
        let uniforms = Uniforms {
            viewport_size: [height * 16.0 / 9.0, height],
            sky_fov,
            sun_reddening: reddening,
            ..default_test_uniforms(64)
        };
        ctx.queue
            .write_buffer(&uniform_buf, 0, bytemuck::cast_slice(&[uniforms]));
        let mut encoder = ctx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: None,
                timestamp_writes: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &uniform_group, &[]);
            pass.set_bind_group(1, &output_group, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        ctx.queue.submit(std::iter::once(encoder.finish()));
        let data = common::read_buffer(&ctx.device, &ctx.queue, &output_buf, output_size);
        bytemuck::cast_slice::<u8, f32>(&data).to_vec()
    };

    // Each of the three rules reads one uniform and nothing else, so walking
    // the three axes together covers every value a cross product would.
    for step in 0..RULE_SKY_FOVS.len() {
        let height = RULE_VIEWPORT_HEIGHTS[step % RULE_VIEWPORT_HEIGHTS.len()];
        let sky_fov = RULE_SKY_FOVS[step];
        let reddening = RULE_REDDENINGS[step % RULE_REDDENINGS.len()];

        let values = probe(height, sky_fov, reddening);
        let cpu_scale = sunlit_core::scene::sky_lens::pixel_scale(height);
        let cpu_edge = sunlit_core::scene::sky_lens::sky_lens_edge_radius(sky_fov);
        assert!(
            (values[0] - cpu_scale).abs() < 1e-6,
            "the density ramp at {height} pixels: the shader says {}, \
             scene::sky_lens::pixel_scale says {cpu_scale}",
            values[0]
        );
        assert!(
            (values[1] - cpu_edge).abs() < 2e-5 * cpu_edge,
            "the sky lens edge radius at {sky_fov} degrees: the shader says {}, \
             scene::sky_lens::sky_lens_edge_radius says {cpu_edge}",
            values[1]
        );
        for (index, km) in RULE_HEIGHTS_KM.iter().enumerate() {
            let cpu = sunlit_core::scene::limb_extinction::limb_transmission(*km, reddening);
            let shader = glam::Vec3::new(
                values[2 + index * 4],
                values[3 + index * 4],
                values[4 + index * 4],
            );
            // Relative, because the band runs over ten decades and an
            // absolute bound would say nothing at the bottom of it.
            let apart = (shader - cpu).abs() / cpu.abs().max(glam::Vec3::splat(1e-30));
            assert!(
                apart.max_element() < 2e-3,
                "the light path at {km} km and reddening {reddening}: the shader says \
                 {shader}, scene::limb_extinction::limb_transmission says {cpu}"
            );
            let cpu_fade = sunlit_core::scene::limb_extinction::limb_disk_amplitude(cpu.y);
            assert!(
                (values[5 + index * 4] - cpu_fade).abs() < 1e-3,
                "the disk's fade at {km} km: the shader says {}, \
                 scene::limb_extinction::limb_disk_amplitude says {cpu_fade}",
                values[5 + index * 4]
            );
        }
    }

    check_the_eclipse_rule(&ctx, &shader);
}

/// The fourth rule: `eclipse_light` against `scene::eclipse::light_left` at
/// the points `surface_point` puts the same directions at, on the globe and at
/// both shells' heights, at the peaks of a total and an annular eclipse, and
/// `eclipse_shade` against `ShadowLook::shade` of the light the shader found,
/// with every setting of the look away from where tuning starts.
#[allow(clippy::cast_possible_truncation, clippy::too_many_lines)]
fn check_the_eclipse_rule(ctx: &RenderContext, shader: &wgpu::ShaderModule) {
    use sunlit_core::scene::eclipse;

    let look = eclipse::ShadowLook {
        strength: 0.8,
        umbra: 0.15,
        reach: 0.6,
        falloff: 1.7,
        darkest: 0.0,
    };
    let pipeline = ctx
        .device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("eclipse_rule_probe_pipeline"),
            layout: None,
            module: shader,
            entry_point: Some("eclipse_rule_probe"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });
    for (at, kind) in [
        (
            time::macros::datetime!(2024-04-08 12:00 UTC),
            eclipse::EclipseKind::Total,
        ),
        (
            time::macros::datetime!(2023-10-14 12:00 UTC),
            eclipse::EclipseKind::Annular,
        ),
    ] {
        let found = eclipse::nearest(at).expect("an eclipse");
        assert_eq!(found.kind, kind);
        let shadow = sunlit_core::scene::sky::shadow_at(found.peak);
        let look = look.adapted_to(eclipse::darkest_light(&shadow));
        let points: Vec<[f32; 4]> = ECLIPSE_HEIGHTS
            .iter()
            .flat_map(|height| {
                directions_across(&shadow)
                    .into_iter()
                    .map(move |n| [n.x, n.y, n.z, *height])
            })
            .collect();
        let uniforms = Uniforms {
            flags: 32,
            eclipse_moon: shadow.moon.into(),
            eclipse_moon_to_sun: shadow.moon_to_sun,
            eclipse_axis: shadow.axis.into(),
            eclipse_strength: look.strength,
            eclipse_umbra: look.umbra,
            eclipse_reach: look.reach,
            eclipse_falloff: look.falloff,
            eclipse_darkest: look.darkest,
            ..default_test_uniforms(64)
        };
        let uniform_buf = ctx
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("eclipse_rule_uniforms"),
                contents: bytemuck::cast_slice(&[uniforms]),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let points_buf = ctx
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("eclipse_rule_points"),
                contents: bytemuck::cast_slice(&points),
                usage: wgpu::BufferUsages::STORAGE,
            });
        let output_size = (2 * points.len() * std::mem::size_of::<f32>()) as u64;
        let output_buf = ctx.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("eclipse_rule_output"),
            size: output_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let uniform_group = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buf.as_entire_binding(),
            }],
        });
        let point_group = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(1),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: points_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: output_buf.as_entire_binding(),
                },
            ],
        });
        let mut encoder = ctx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: None,
                timestamp_writes: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &uniform_group, &[]);
            pass.set_bind_group(1, &point_group, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        ctx.queue.submit(std::iter::once(encoder.finish()));
        let data = common::read_buffer(&ctx.device, &ctx.queue, &output_buf, output_size);
        let shader_out: &[f32] = bytemuck::cast_slice(&data);

        let mut darkest = 1.0_f32;
        let mut brightest = 0.0_f32;
        for (point, shader) in points.iter().zip(shader_out.chunks(2)) {
            let n = glam::Vec3::new(point[0], point[1], point[2]);
            let cpu = eclipse::light_left(&shadow, eclipse::surface_point(n, point[3]));
            assert!(
                (shader[0] - cpu).abs() < 2e-3,
                "the light the shadow leaves at {n} and height {}, {kind:?}: the shader \
                 says {}, scene::eclipse::light_left says {cpu}",
                point[3],
                shader[0]
            );
            let shade = look.shade(shader[0]);
            assert!(
                (shader[1] - shade).abs() < 1e-4,
                "the shade of a light left of {} at {n}, {kind:?}: the shader says {}, \
                 ShadowLook::shade says {shade}",
                shader[0],
                shader[1]
            );
            darkest = darkest.min(cpu);
            brightest = brightest.max(cpu);
        }
        assert!(
            darkest < 0.2 && brightest > 0.999_999,
            "the line did not cross the shadow: {darkest} to {brightest}"
        );
    }
}
