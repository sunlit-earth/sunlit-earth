// What the other sections share: the uniform block, the bindings, the mesh's
// vertices, and the helpers more than one of them calls.

struct Uniforms {
    mvp: mat4x4<f32>,              // 64 bytes, offset 0
    sun_dir: vec3<f32>,            // 12 bytes, offset 64
    terminator_width: f32,         // 4 bytes, offset 76
    flags: u32,                    // 4 bytes, offset 80 (bit 0: diffuse shading, bit 2: night alone, bits 3 and 4: uniform day and night, bit 5: eclipse)
    diffuse_floor: f32,            // 4 bytes, offset 84
    diffuse_ramp: f32,             // 4 bytes, offset 88
    _pad: f32,                     // 4 bytes, offset 92
    eye_pos: vec3<f32>,            // 12 bytes, offset 96
    _pad2: f32,                    // 4 bytes, offset 108
    spec_shininess: f32,           // 4 bytes, offset 112
    spec_intensity: f32,           // 4 bytes, offset 116
    fresnel_mix: f32,              // 4 bytes, offset 120
    fresnel_exp: f32,              // 4 bytes, offset 124
    day_gamma: f32,                // 4 bytes, offset 128
    day_saturation: f32,           // 4 bytes, offset 132
    night_gamma: f32,              // 4 bytes, offset 136
    night_saturation: f32,         // 4 bytes, offset 140
    cloud_sphere_radius: f32,      // 4 bytes, offset 144
    cloud_opacity: f32,            // 4 bytes, offset 148
    cloud_floor_land: f32,         // 4 bytes, offset 152
    cloud_gamma_land: f32,         // 4 bytes, offset 156
    rayleigh_intensity: f32,       // 4 bytes, offset 160
    rayleigh_sharpness: f32,         // 4 bytes, offset 164
    nightglow_intensity: f32,      // 4 bytes, offset 168
    nightglow_falloff: f32,        // 4 bytes, offset 172
    nightglow_balance: f32,        // 4 bytes, offset 176
    rayleigh_radius: f32,          // 4 bytes, offset 180
    nightglow_orange_radius: f32,  // 4 bytes, offset 184
    nightglow_green_radius: f32,   // 4 bytes, offset 188
    rayleigh_haze: f32,            // 4 bytes, offset 192
    cloud_night: f32,              // 4 bytes, offset 196
    cloud_terminator: f32,         // 4 bytes, offset 200
    cloud_haze_equator: f32,       // 4 bytes, offset 204
    sky_view: mat4x4<f32>,            // 64 bytes, offset 208
    world_from_eqj: mat3x3<f32>,      // 48 bytes, offset 272
    viewport_size: vec2<f32>,         // 8 bytes, offset 320
    screen_offset: vec2<f32>,         // 8 bytes, offset 328
    star_intensity: f32,              // 4 bytes, offset 336
    star_mag_limit: f32,              // 4 bytes, offset 340
    star_size: f32,                   // 4 bytes, offset 344
    star_glow_strength: f32,          // 4 bytes, offset 348
    star_glow_radius: f32,            // 4 bytes, offset 352
    star_contrast: f32,               // 4 bytes, offset 356
    sky_fov: f32,                     // 4 bytes, offset 360
    sun_glow: f32,                    // 4 bytes, offset 364
    sun_rays: f32,                    // 4 bytes, offset 368
    sun_flare: f32,                   // 4 bytes, offset 372
    sun_visible: f32,                 // 4 bytes, offset 376
    sun_size: f32,                    // 4 bytes, offset 380
    sun_view_dir: vec3<f32>,          // 12 bytes, offset 384
    sun_disk_radius: f32,             // 4 bytes, offset 396
    moon_model: mat4x4<f32>,          // 64 bytes, offset 400
    moon_brightness: f32,             // 4 bytes, offset 464
    moon_earthshine: f32,             // 4 bytes, offset 468
    milky_way_intensity: f32,         // 4 bytes, offset 472
    cloud_opacity_night: f32,         // 4 bytes, offset 476
    sun_glare_tint: vec3<f32>,        // 12 bytes, offset 480
    sun_horizon_gain: f32,            // 4 bytes, offset 492
    sun_globe_center: vec2<f32>,      // 8 bytes, offset 496
    sun_globe_radius: f32,            // 4 bytes, offset 504
    sun_zone_width: f32,              // 4 bytes, offset 508
    sun_squash: f32,                  // 4 bytes, offset 512
    sun_halo_radius: f32,             // 4 bytes, offset 516
    sun_reddening: f32,               // 4 bytes, offset 520
    atmo_sunrise_glow: f32,           // 4 bytes, offset 524
    atmo_sunrise_g: f32,              // 4 bytes, offset 528
    sun_flux: f32,                    // 4 bytes, offset 532
    day_ocean: u32,                   // 4 bytes, offset 536
    night_ocean: u32,                 // 4 bytes, offset 540
    tile_texels: f32,                 // 4 bytes, offset 544
    tile_gutter: f32,                 // 4 bytes, offset 548
    cloud_floor_ocean: f32,           // 4 bytes, offset 552
    cloud_gamma_ocean: f32,           // 4 bytes, offset 556
    cloud_haze_pole: f32,             // 4 bytes, offset 560
    cloud_haze_latitude: f32,         // 4 bytes, offset 564
    cloud_haze_band: f32,             // 4 bytes, offset 568
    _pad11: f32,                      // 4 bytes, offset 572
    day_ocean_shift: vec3<f32>,       // 12 bytes, offset 576
    _pad12: f32,                      // 4 bytes, offset 588
    night_ocean_shift: vec3<f32>,     // 12 bytes, offset 592
    _pad13: f32,                      // 4 bytes, offset 604
    eclipse_moon: vec3<f32>,          // 12 bytes, offset 608
    eclipse_moon_to_sun: f32,         // 4 bytes, offset 620
    eclipse_axis: vec3<f32>,          // 12 bytes, offset 624
    eclipse_strength: f32,            // 4 bytes, offset 636
    eclipse_moon_radius: f32,         // 4 bytes, offset 640
    eclipse_sun_radius: f32,          // 4 bytes, offset 644
    eclipse_earth_radius: f32,        // 4 bytes, offset 648
    eclipse_earth_e2: f32,            // 4 bytes, offset 652
    eclipse_umbra: f32,               // 4 bytes, offset 656
    eclipse_reach: f32,               // 4 bytes, offset 660
    eclipse_falloff: f32,             // 4 bytes, offset 664
    eclipse_darkest: f32,             // 4 bytes, offset 668
    eclipse_ring_radii: vec4<f32>,    // 16 bytes, offset 672
    eclipse_ring_weights: vec4<f32>,  // 16 bytes, offset 688
};

@group(0) @binding(0)
var<uniform> uniforms: Uniforms;

@group(0) @binding(1)
var sphere_texture: texture_2d<f32>;

@group(0) @binding(2)
var sphere_sampler: sampler;

// The cloud map's clear-sky background in the cloud draw's group, the level
// of its cold clear ground; a 1x1 texture that reads zero everywhere else.
@group(0) @binding(3)
var cloud_background: texture_2d<f32>;

// The globe's surface on the equi-angular cube: the day floor or the grid, the
// night floor, and the water mask, 255 over open water. Read through
// `sphere_sampler` like everything else, which in a group that binds them is
// the surface sampler.
@group(0) @binding(4)
var day_cube: texture_cube<f32>;

@group(0) @binding(5)
var night_cube: texture_cube<f32>;

@group(0) @binding(6)
var water_cube: texture_cube<f32>;

// The tiles above the floor, the day's and the night's in one array of layers
// with their gutters, and the page table that says what refines the floor at
// each cell of each face: one layer per face, one texel per tile of the finest
// level, the day in the low 16 bits and the night in the high 16.
@group(0) @binding(7)
var tile_array: texture_2d_array<f32>;

@group(0) @binding(8)
var page_table: texture_2d_array<u32>;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) world_normal: vec3<f32>,
};

const PI: f32 = 3.141592653589793;

/// Output-density ramp: 1.0 at 1080p and below, 2.0 at 4K and above.
///
/// Everything drawn at a size in pixels reads this, so a sprite does not
/// shrink to a quarter of its physical size as output density rises.
fn output_pixel_scale() -> f32 {
    return clamp(uniforms.viewport_size.y / 1080.0, 1.0, 2.0);
}

// Screen-space dither to break up 8-bit color banding in faint gradients.
// Returns a value in [-0.5/255, +0.5/255] based on pixel position.
fn dither(pos: vec4<f32>) -> f32 {
    let p = pos.xy;
    return (fract(sin(dot(p, vec2<f32>(12.9898, 78.233))) * 43758.5453) - 0.5) / 255.0;
}
