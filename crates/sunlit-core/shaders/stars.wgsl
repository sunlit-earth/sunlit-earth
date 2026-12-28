// ---------------------------------------------------------------------------
// The stars and the planets, one sprite each
// ---------------------------------------------------------------------------

struct StarInput {
    @location(2) direction: vec3<f32>,
    @location(3) color_magnitude: vec4<f32>,
};

struct StarOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) local_position: vec2<f32>,
    @location(1) color: vec3<f32>,
    @location(2) magnitude: f32,
};

const STAR_FAINT_CORE_RADIUS_PIXELS: f32 = 0.5;
const STAR_BRIGHT_CORE_RADIUS_PIXELS: f32 = 1.0;
const STAR_CORE_EDGE_PIXELS: f32 = 0.55;
const STAR_HALO_PEAK_AT_FULL_STRENGTH: f32 = 0.2;
/// Gaussian sigmas the halo spans before `star_glow_radius` ends it. The
/// truncation is subtracted rather than clipped (see `star_halo_profile`), so
/// this is the whole halo and not the part of it the sprite quad had room for.
const STAR_HALO_SIGMAS: f32 = 2.5;

fn star_prominence(magnitude: f32) -> f32 {
    return 1.0 - smoothstep(0.0, 4.0, magnitude);
}

fn star_core_radius_pixels(magnitude: f32, pixel_scale: f32) -> f32 {
    let radius = mix(
        STAR_FAINT_CORE_RADIUS_PIXELS,
        STAR_BRIGHT_CORE_RADIUS_PIXELS,
        star_prominence(magnitude),
    );
    return radius * max(uniforms.star_size, 0.1) * pixel_scale;
}

fn star_sprite_radius_pixels(magnitude: f32, pixel_scale: f32) -> f32 {
    let core_extent = star_core_radius_pixels(magnitude, pixel_scale)
        + STAR_CORE_EDGE_PIXELS * pixel_scale;
    let has_halo = uniforms.star_glow_strength > 0.0
        && star_prominence(magnitude) > 0.0;
    let halo_extent = select(
        0.0,
        max(uniforms.star_glow_radius, 0.5) * pixel_scale,
        has_halo,
    );
    return max(core_extent, halo_extent);
}

/// Halo falloff, zero at `star_glow_radius` and normalized to peak at one.
///
/// A bare Gaussian still carries `exp(-STAR_HALO_SIGMAS^2 / 2)` of its peak
/// where the sprite quad ends, and at the top of the brightness, strength and
/// radius sliders together that residual is well above the visible threshold:
/// the quad's own edge then draws as a straight line and bright stars sit in
/// squares. Subtracting the value at the boundary is what makes the halo reach
/// zero there instead of being cut off, and dividing by what is left keeps the
/// center at full strength.
fn star_halo_profile(radius_squared: f32, pixel_scale: f32) -> f32 {
    let halo_extent = max(uniforms.star_glow_radius, 0.5) * pixel_scale;
    let halo_sigma = halo_extent / STAR_HALO_SIGMAS;
    let boundary = exp(-0.5 * STAR_HALO_SIGMAS * STAR_HALO_SIGMAS);
    let falloff = exp(-0.5 * radius_squared / (halo_sigma * halo_sigma));
    return max(falloff - boundary, 0.0) / (1.0 - boundary);
}

@vertex
fn vs_star(in: StarInput, @builtin(vertex_index) vertex_index: u32) -> StarOutput {
    let corners = array<vec2<f32>, 4>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>(-1.0,  1.0),
        vec2<f32>( 1.0,  1.0),
    );
    let corner = corners[vertex_index];
    let magnitude = in.color_magnitude.a * 10.0 - 2.0;
    let point = sky_lens_project(view_from_eqj(in.direction));
    let visible = point.theta < PI - 0.001 && magnitude <= uniforms.star_mag_limit;
    let pixel_scale = output_pixel_scale();
    let sprite_radius = star_sprite_radius_pixels(magnitude, pixel_scale);
    let sprite_offset = corner * (2.0 * sprite_radius / uniforms.viewport_size);
    let clip = vec4<f32>(point.ndc + sprite_offset, 1.0, 1.0);

    var out: StarOutput;
    out.clip_position = select(vec4<f32>(2.0, 2.0, 1.0, 1.0), clip, visible);
    out.local_position = corner;
    out.color = in.color_magnitude.rgb;
    out.magnitude = magnitude;
    return out;
}

@fragment
fn fs_star(in: StarOutput) -> @location(0) vec4<f32> {
    let pixel_scale = output_pixel_scale();
    let sprite_radius = star_sprite_radius_pixels(in.magnitude, pixel_scale);
    let position_pixels = in.local_position * sprite_radius;
    let radius = length(position_pixels);
    let radius_squared = dot(position_pixels, position_pixels);
    let prominence = star_prominence(in.magnitude);
    let core_radius = star_core_radius_pixels(in.magnitude, pixel_scale);
    let core_edge = STAR_CORE_EDGE_PIXELS * pixel_scale;
    let core = 1.0 - smoothstep(core_radius, core_radius + core_edge, radius);
    let halo = STAR_HALO_PEAK_AT_FULL_STRENGTH
        * clamp(uniforms.star_glow_strength, 0.0, 3.0)
        * prominence
        * star_halo_profile(radius_squared, pixel_scale);
    let contrast_exponent = 0.1 + 0.1 * clamp(uniforms.star_contrast, -1.0, 1.0);
    let compressed_flux = pow(10.0, -contrast_exponent * in.magnitude);
    let amplitude = uniforms.star_intensity * compressed_flux * (core + halo);
    return vec4<f32>(in.color * amplitude, amplitude);
}
