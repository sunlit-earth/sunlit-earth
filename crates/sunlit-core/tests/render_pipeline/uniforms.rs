//! The uniform block as the shader reads it, against the Rust struct.

use wgpu::util::DeviceExt;

use sunlit_core::renderer::uniforms::Uniforms;

use crate::common;
use crate::context::{production_shaders, render_ctx};

/// A compute entry point appended to the production shaders, so the offsets it
/// reads back are the ones `sphere.wgsl` declares rather than a copy of them.
const UNIFORM_READBACK_PROBE: &str = r"
@group(1) @binding(0) var<storage, read_write> output: array<f32>;

@compute @workgroup_size(1)
fn uniform_readback() {
    // Read MVP diagonal
    output[0] = uniforms.mvp[0][0];
    output[1] = uniforms.mvp[1][1];
    output[2] = uniforms.mvp[2][2];
    output[3] = uniforms.mvp[3][3];
    // sun_dir
    output[4] = uniforms.sun_dir.x;
    output[5] = uniforms.sun_dir.y;
    output[6] = uniforms.sun_dir.z;
    // terminator_width
    output[7] = uniforms.terminator_width;
    // flags (cast to f32)
    output[8] = f32(uniforms.flags);
    // diffuse_floor
    output[9] = uniforms.diffuse_floor;
    // diffuse_ramp
    output[10] = uniforms.diffuse_ramp;
    // eye_pos
    output[11] = uniforms.eye_pos.x;
    output[12] = uniforms.eye_pos.y;
    output[13] = uniforms.eye_pos.z;
    // spec params
    output[14] = uniforms.spec_shininess;
    output[15] = uniforms.spec_intensity;
    // fresnel params
    output[16] = uniforms.fresnel_mix;
    output[17] = uniforms.fresnel_exp;
    // color correction params
    output[18] = uniforms.day_gamma;
    output[19] = uniforms.day_saturation;
    output[20] = uniforms.night_gamma;
    output[21] = uniforms.night_saturation;
    // cloud params
    output[22] = uniforms.cloud_sphere_radius;
    output[23] = uniforms.cloud_opacity;
    output[24] = uniforms.cloud_floor_land;
    output[25] = uniforms.cloud_gamma_land;
    // atmosphere params
    output[26] = uniforms.rayleigh_intensity;
    output[27] = uniforms.rayleigh_sharpness;
    output[28] = uniforms.nightglow_intensity;
    output[29] = uniforms.nightglow_falloff;
    output[30] = uniforms.nightglow_balance;
    output[31] = uniforms.rayleigh_radius;
    output[32] = uniforms.nightglow_orange_radius;
    output[33] = uniforms.nightglow_green_radius;
    output[34] = uniforms.rayleigh_haze;
    // star params
    output[35] = uniforms.star_intensity;
    output[36] = uniforms.star_mag_limit;
    output[37] = uniforms.star_size;
    output[38] = uniforms.star_glow_strength;
    output[39] = uniforms.star_glow_radius;
    output[40] = uniforms.star_contrast;
    output[41] = uniforms.sky_fov;
    // sun params
    output[42] = uniforms.sun_glow;
    output[43] = uniforms.sun_rays;
    output[44] = uniforms.sun_flare;
    output[45] = uniforms.sun_visible;
    output[46] = uniforms.sun_size;
    output[47] = uniforms.sun_view_dir.x;
    output[48] = uniforms.sun_view_dir.y;
    output[49] = uniforms.sun_view_dir.z;
    output[50] = uniforms.sun_disk_radius;
    // moon params
    output[51] = uniforms.moon_model[0][0];
    output[52] = uniforms.moon_model[1][1];
    output[53] = uniforms.moon_model[2][2];
    output[54] = uniforms.moon_model[3][0];
    output[55] = uniforms.moon_brightness;
    output[56] = uniforms.moon_earthshine;
    // the Milky Way
    output[57] = uniforms.milky_way_intensity;
    // the cloud layer's own three
    output[58] = uniforms.cloud_night;
    output[59] = uniforms.cloud_terminator;
    output[60] = uniforms.cloud_opacity_night;
    // the horizon block
    output[61] = uniforms.sun_glare_tint.r;
    output[62] = uniforms.sun_glare_tint.g;
    output[63] = uniforms.sun_glare_tint.b;
    output[64] = uniforms.sun_horizon_gain;
    output[65] = uniforms.sun_globe_center.x;
    output[66] = uniforms.sun_globe_center.y;
    output[67] = uniforms.sun_globe_radius;
    output[68] = uniforms.sun_zone_width;
    output[69] = uniforms.sun_squash;
    output[70] = uniforms.sun_halo_radius;
    output[71] = uniforms.sun_reddening;
    output[72] = uniforms.atmo_sunrise_glow;
    output[73] = uniforms.atmo_sunrise_g;
    output[74] = uniforms.sun_flux;
    // the tiles
    output[75] = f32(uniforms.day_ocean);
    output[76] = f32(uniforms.night_ocean);
    output[77] = uniforms.tile_texels;
    output[78] = uniforms.tile_gutter;
    // the cloud settings by latitude and by surface
    output[79] = uniforms.cloud_haze_equator;
    output[80] = uniforms.cloud_floor_ocean;
    output[81] = uniforms.cloud_gamma_ocean;
    output[82] = uniforms.cloud_haze_pole;
    output[83] = uniforms.cloud_haze_latitude;
    output[84] = uniforms.cloud_haze_band;
    // the ocean colors
    output[85] = uniforms.day_ocean_shift.r;
    output[86] = uniforms.day_ocean_shift.g;
    output[87] = uniforms.day_ocean_shift.b;
    output[88] = uniforms.night_ocean_shift.r;
    output[89] = uniforms.night_ocean_shift.g;
    output[90] = uniforms.night_ocean_shift.b;
    output[91] = uniforms.eclipse_moon.x;
    output[92] = uniforms.eclipse_moon.y;
    output[93] = uniforms.eclipse_moon.z;
    output[94] = uniforms.eclipse_moon_to_sun;
    output[95] = uniforms.eclipse_axis.x;
    output[96] = uniforms.eclipse_axis.y;
    output[97] = uniforms.eclipse_axis.z;
    output[98] = uniforms.eclipse_strength;
    output[99] = uniforms.eclipse_moon_radius;
    output[100] = uniforms.eclipse_sun_radius;
    output[101] = uniforms.eclipse_earth_radius;
    output[102] = uniforms.eclipse_earth_e2;
    output[103] = uniforms.eclipse_umbra;
    output[104] = uniforms.eclipse_reach;
    output[105] = uniforms.eclipse_falloff;
    for (var i = 0; i < 4; i = i + 1) {
        output[106 + i] = uniforms.eclipse_ring_radii[i];
        output[110 + i] = uniforms.eclipse_ring_weights[i];
    }
    output[114] = uniforms.eclipse_darkest;
}
";

/// What the probe writes into each slot, in the order it writes them: the
/// value the Rust struct below carries in that field, and the field's name.
///
/// One row per value rather than one per field, so a field that moves is named
/// by the row that fails instead of hiding inside a wider assertion.
const PROBED_FIELDS: [(f32, &str); 115] = [
    (1.0, "mvp[0][0]"),
    (2.0, "mvp[1][1]"),
    (3.0, "mvp[2][2]"),
    (4.0, "mvp[3][3]"),
    (0.0, "sun_dir.x"),
    (1.0, "sun_dir.y"),
    (0.0, "sun_dir.z"),
    (0.15, "terminator_width"),
    (1.0, "flags"),
    (0.5, "diffuse_floor"),
    (0.25, "diffuse_ramp"),
    (1.0, "eye_pos.x"),
    (2.0, "eye_pos.y"),
    (3.0, "eye_pos.z"),
    (150.0, "spec_shininess"),
    (0.75, "spec_intensity"),
    (0.5, "fresnel_mix"),
    (3.0, "fresnel_exp"),
    (1.5, "day_gamma"),
    (0.8, "day_saturation"),
    (2.0, "night_gamma"),
    (0.6, "night_saturation"),
    (1.0015, "cloud_sphere_radius"),
    (0.9, "cloud_opacity"),
    (0.25, "cloud_floor_land"),
    (0.65, "cloud_gamma_land"),
    (0.5, "rayleigh_intensity"),
    (50.0, "rayleigh_sharpness"),
    (0.25, "nightglow_intensity"),
    (15.0, "nightglow_falloff"),
    (0.37, "nightglow_balance"),
    (1.003, "rayleigh_radius"),
    (1.014, "nightglow_orange_radius"),
    (1.015, "nightglow_green_radius"),
    (0.55, "rayleigh_haze"),
    (1.0, "star_intensity"),
    (6.5, "star_mag_limit"),
    (1.25, "star_size"),
    (0.35, "star_glow_strength"),
    (6.0, "star_glow_radius"),
    (0.4, "star_contrast"),
    (123.0, "sky_fov"),
    (1.75, "sun_glow"),
    (0.45, "sun_rays"),
    (0.8, "sun_flare"),
    (0.6, "sun_visible"),
    (2.75, "sun_size"),
    (0.0, "sun_view_dir.x"),
    (0.6, "sun_view_dir.y"),
    (-0.8, "sun_view_dir.z"),
    (7.5, "sun_disk_radius"),
    (0.25, "moon_model[0][0]"),
    (0.5, "moon_model[1][1]"),
    (0.75, "moon_model[2][2]"),
    (12.5, "moon_model[3][0]"),
    (1.25, "moon_brightness"),
    (0.35, "moon_earthshine"),
    (0.65, "milky_way_intensity"),
    (0.31, "cloud_night"),
    (0.19, "cloud_terminator"),
    (0.61, "cloud_opacity_night"),
    (0.95, "sun_glare_tint.r"),
    (0.55, "sun_glare_tint.g"),
    (0.15, "sun_glare_tint.b"),
    (2.25, "sun_horizon_gain"),
    (64.5, "sun_globe_center.x"),
    (33.25, "sun_globe_center.y"),
    (41.5, "sun_globe_radius"),
    (6.25, "sun_zone_width"),
    (0.45, "sun_squash"),
    (4.25, "sun_halo_radius"),
    (1.35, "sun_reddening"),
    (1.85, "atmo_sunrise_glow"),
    (0.62, "atmo_sunrise_g"),
    (0.72, "sun_flux"),
    (3_939_850.0, "day_ocean"),
    (984_325.0, "night_ocean"),
    (128.0, "tile_texels"),
    (8.0, "tile_gutter"),
    (0.85, "cloud_haze_equator"),
    (0.12, "cloud_floor_ocean"),
    (1.3, "cloud_gamma_ocean"),
    (0.2, "cloud_haze_pole"),
    (47.0, "cloud_haze_latitude"),
    (33.0, "cloud_haze_band"),
    (0.25, "day_ocean_shift.r"),
    (-0.5, "day_ocean_shift.g"),
    (0.125, "day_ocean_shift.b"),
    (-0.75, "night_ocean_shift.r"),
    (0.375, "night_ocean_shift.g"),
    (1.0, "night_ocean_shift.b"),
    (11.0, "eclipse_moon.x"),
    (-12.0, "eclipse_moon.y"),
    (58.5, "eclipse_moon.z"),
    (23_456.0, "eclipse_moon_to_sun"),
    (0.6, "eclipse_axis.x"),
    (0.0, "eclipse_axis.y"),
    (-0.8, "eclipse_axis.z"),
    (0.65, "eclipse_strength"),
    (0.27, "eclipse_moon_radius"),
    (109.1, "eclipse_sun_radius"),
    (0.95, "eclipse_earth_radius"),
    (0.0067, "eclipse_earth_e2"),
    (0.21, "eclipse_umbra"),
    (0.37, "eclipse_reach"),
    (1.9, "eclipse_falloff"),
    (0.11, "eclipse_ring_radii.x"),
    (0.22, "eclipse_ring_radii.y"),
    (0.33, "eclipse_ring_radii.z"),
    (0.44, "eclipse_ring_radii.w"),
    (0.55, "eclipse_ring_weights.x"),
    (0.66, "eclipse_ring_weights.y"),
    (0.77, "eclipse_ring_weights.z"),
    (0.88, "eclipse_ring_weights.w"),
    (0.043, "eclipse_darkest"),
];

#[allow(clippy::too_many_lines)]
#[test]
fn uniform_buffer_field_offsets_match_wgsl() {
    let ctx = render_ctx();

    let shader = ctx
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("uniform_readback_shader"),
            source: wgpu::ShaderSource::Wgsl(production_shaders(UNIFORM_READBACK_PROBE).into()),
        });

    let pipeline = ctx
        .device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("uniform_readback_pipeline"),
            layout: None,
            module: &shader,
            entry_point: Some("uniform_readback"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });

    let mut mvp = [0.0f32; 16];
    mvp[0] = 1.0;
    mvp[5] = 2.0;
    mvp[10] = 3.0;
    mvp[15] = 4.0;

    let uniforms = Uniforms {
        mvp,
        sun_dir: [0.0, 1.0, 0.0],
        terminator_width: 0.15,
        flags: 1,
        diffuse_floor: 0.5,
        diffuse_ramp: 0.25,
        _pad: 0.0,
        eye_pos: [1.0, 2.0, 3.0],
        _pad2: 0.0,
        spec_shininess: 150.0,
        spec_intensity: 0.75,
        fresnel_mix: 0.5,
        fresnel_exp: 3.0,
        day_gamma: 1.5,
        day_saturation: 0.8,
        night_gamma: 2.0,
        night_saturation: 0.6,
        cloud_sphere_radius: 1.0015,
        cloud_opacity: 0.9,
        cloud_floor_land: 0.25,
        cloud_gamma_land: 0.65,
        rayleigh_intensity: 0.5,
        rayleigh_sharpness: 50.0,
        nightglow_intensity: 0.25,
        nightglow_falloff: 15.0,
        nightglow_balance: 0.37,
        rayleigh_radius: 1.003,
        nightglow_orange_radius: 1.014,
        nightglow_green_radius: 1.015,
        rayleigh_haze: 0.55,
        cloud_night: 0.31,
        cloud_terminator: 0.19,
        cloud_haze_equator: 0.85,
        sky_view: mvp,
        world_from_eqj: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
        viewport_size: [128.0, 128.0],
        screen_offset: [0.0, 0.0],
        star_intensity: 1.0,
        star_mag_limit: 6.5,
        star_size: 1.25,
        star_glow_strength: 0.35,
        star_glow_radius: 6.0,
        star_contrast: 0.4,
        sky_fov: 123.0,
        sun_glow: 1.75,
        sun_rays: 0.45,
        sun_flare: 0.8,
        sun_visible: 0.6,
        sun_size: 2.75,
        sun_view_dir: [0.0, 0.6, -0.8],
        sun_disk_radius: 7.5,
        // Column major, so the last column's first component is the Moon's x
        // position and the diagonal is its scale.
        moon_model: [
            0.25, 0.0, 0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.75, 0.0, 12.5, 0.0, 0.0, 1.0,
        ],
        moon_brightness: 1.25,
        moon_earthshine: 0.35,
        milky_way_intensity: 0.65,
        cloud_opacity_night: 0.61,
        sun_glare_tint: [0.95, 0.55, 0.15],
        sun_horizon_gain: 2.25,
        sun_globe_center: [64.5, 33.25],
        sun_globe_radius: 41.5,
        sun_zone_width: 6.25,
        sun_squash: 0.45,
        sun_halo_radius: 4.25,
        sun_reddening: 1.35,
        atmo_sunrise_glow: 1.85,
        atmo_sunrise_g: 0.62,
        sun_flux: 0.72,
        day_ocean: 0x003C_1E0A,
        night_ocean: 0x000F_0505,
        tile_texels: 128.0,
        tile_gutter: 8.0,
        cloud_floor_ocean: 0.12,
        cloud_gamma_ocean: 1.3,
        cloud_haze_pole: 0.2,
        cloud_haze_latitude: 47.0,
        cloud_haze_band: 33.0,
        _pad11: 0.0,
        day_ocean_shift: [0.25, -0.5, 0.125],
        _pad12: 0.0,
        night_ocean_shift: [-0.75, 0.375, 1.0],
        _pad13: 0.0,
        eclipse_moon: [11.0, -12.0, 58.5],
        eclipse_moon_to_sun: 23_456.0,
        eclipse_axis: [0.6, 0.0, -0.8],
        eclipse_strength: 0.65,
        eclipse_moon_radius: 0.27,
        eclipse_sun_radius: 109.1,
        eclipse_earth_radius: 0.95,
        eclipse_earth_e2: 0.0067,
        eclipse_umbra: 0.21,
        eclipse_reach: 0.37,
        eclipse_falloff: 1.9,
        eclipse_darkest: 0.043,
        eclipse_ring_radii: [0.11, 0.22, 0.33, 0.44],
        eclipse_ring_weights: [0.55, 0.66, 0.77, 0.88],
    };

    let uniform_buf = ctx
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("test_uniform_buf"),
            contents: bytemuck::cast_slice(&[uniforms]),
            usage: wgpu::BufferUsages::UNIFORM,
        });

    let output_size = (PROBED_FIELDS.len() * std::mem::size_of::<f32>()) as u64;
    let output_buf = ctx.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("uniform_test_output"),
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
    let output_group = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(1),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: output_buf.as_entire_binding(),
        }],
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
        pass.set_bind_group(1, &output_group, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }
    ctx.queue.submit(std::iter::once(encoder.finish()));

    let data = common::read_buffer(&ctx.device, &ctx.queue, &output_buf, output_size);
    let values: &[f32] = bytemuck::cast_slice(&data);

    for (index, (expected, name)) in PROBED_FIELDS.iter().enumerate() {
        assert!(
            (values[index] - expected).abs() < 1e-6,
            "{name}: got {}, expected {expected}",
            values[index]
        );
    }
}
