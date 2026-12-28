// ---------------------------------------------------------------------------
// The Milky Way
//
// The diffuse band as a panorama of the whole celestial sphere, sampled per
// pixel through the inverse of the lens the sprites are projected with. It is
// the first draw of the pass; its source position here is after the Sun only
// because `sky_lens_direction` has to be declared before it is called.
// ---------------------------------------------------------------------------

/// Where the loader's own orientation pass leaves right ascension zero.
///
/// The panorama in `textures/` is a standard astronomical all-sky map, centered
/// on right ascension zero with right ascension increasing to the left, and
/// `assets::texture_loader::orient` mirrors every equirectangular source it
/// loads and then shifts it a quarter width. The mirror is what turns right
/// ascension the right way round for this map and the shift is what moves its
/// zero to here. `textures/PROVENANCE.md` records the measurement that the
/// source's layout is the one this inverts.
const PANORAMA_RIGHT_ASCENSION_ZERO: f32 = 0.25;

/// The panorama's UV for a unit direction in equatorial J2000 coordinates.
fn milky_way_uv(direction: vec3<f32>) -> vec2<f32> {
    let u = atan2(direction.y, direction.x) / (2.0 * PI) + PANORAMA_RIGHT_ASCENSION_ZERO;
    let v = 0.5 - asin(clamp(direction.z, -1.0, 1.0)) / PI;
    return vec2<f32>(u, v);
}

/// The equatorial J2000 direction a framebuffer position looks along.
///
/// The inverse of `sky_lens_project` after `view_from_eqj`, which is what puts
/// the panorama at the same scale and orientation as the sprites drawn on top
/// of it.
fn milky_way_direction(position: vec2<f32>) -> vec3<f32> {
    let view_direction = sky_lens_direction(position);
    let world_direction = (transpose(uniforms.sky_view) * vec4<f32>(view_direction, 0.0)).xyz;
    return transpose(uniforms.world_from_eqj) * world_direction;
}

/// One screen-space derivative of `milky_way_uv`, taken from the direction's own
/// derivative rather than from the coordinate's.
///
/// `atan2` jumps a full turn across its branch cut, so a hardware derivative of
/// `u` there is a whole texture width wide and the sampler answers that one
/// pixel column with the coarsest mip: the average of the entire panorama,
/// drawn as a line from pole to pole. The direction is continuous across the
/// cut, so carrying its derivative through the map by the chain rule is what
/// keeps the gradient continuous too. Both denominators vanish at the celestial
/// poles, where the derivative really is unbounded and the coarse mip a pole
/// then selects is the right answer rather than an artifact; the floors are
/// there so it is a large number rather than a division by zero.
fn milky_way_uv_gradient(direction: vec3<f32>, derivative: vec3<f32>) -> vec2<f32> {
    let horizontal = max(dot(direction.xy, direction.xy), 1.0e-12);
    let du = (direction.x * derivative.y - direction.y * derivative.x)
        / (2.0 * PI * horizontal);
    let dv = -derivative.z / (PI * max(sqrt(1.0 - direction.z * direction.z), 1.0e-6));
    return vec2<f32>(du, dv);
}

/// The whole frame, always: there is no region the sky lens leaves undrawn and
/// nothing here to cull. Whether the layer is drawn at all is `MilkyWay::select`.
@vertex
fn vs_milky_way(@builtin(vertex_index) vertex_index: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(sky_quad_corner(vertex_index), 1.0, 1.0);
}

@fragment
fn fs_milky_way(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let direction = normalize(milky_way_direction(position.xy));
    let uv = milky_way_uv(direction);
    let sky = textureSampleGrad(
        sphere_texture,
        sphere_sampler,
        uv,
        milky_way_uv_gradient(direction, dpdx(direction)),
        milky_way_uv_gradient(direction, dpdy(direction)),
    ).rgb;
    let color = sky * uniforms.milky_way_intensity;
    return vec4<f32>(color + dither(position), 0.0);
}
