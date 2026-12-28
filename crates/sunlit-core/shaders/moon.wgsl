// ---------------------------------------------------------------------------
// The Moon
//
// A textured sphere at its true position, distance and orientation, drawn with
// the sky. Its vertices reach the screen as directions from the eye through the
// same sky lens the stars use, which is what makes parallax and apparent size
// exact at every camera distance. Draw order and culling are in
// `docs/rendering.md`.
// ---------------------------------------------------------------------------

/// Width of the terminator, in units of n dot l.
///
/// The Moon has no atmosphere to scatter light past the shadow line, so this is
/// as narrow as it can be without aliasing rather than a lit-side gradient.
const MOON_TERMINATOR_WIDTH: f32 = 0.03;

struct MoonOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) world_normal: vec3<f32>,
};

@vertex
fn vs_moon(in: VertexInput) -> MoonOutput {
    let world_position = (uniforms.moon_model * vec4<f32>(in.position, 1.0)).xyz;
    let view_direction = normalize(
        (uniforms.sky_view * vec4<f32>(world_position - uniforms.eye_pos, 0.0)).xyz
    );
    var out: MoonOutput;
    // No offscreen guard here, unlike `vs_star`: the whole mesh is inside one
    // cone, and `scene::moon::place_moon` measures that cone before the draw is
    // submitted at all.
    out.clip_position = vec4<f32>(sky_lens_project(view_direction).ndc, 1.0, 1.0);
    out.uv = in.uv;
    // The model matrix carries a uniform scale and a rotation, so the position
    // is the normal here too, once it is normalized.
    out.world_normal = normalize((uniforms.moon_model * vec4<f32>(in.position, 0.0)).xyz);
    return out;
}

@fragment
fn fs_moon(in: MoonOutput) -> @location(0) vec4<f32> {
    let albedo = textureSample(sphere_texture, sphere_sampler, in.uv).rgb;
    let n_dot_l = dot(normalize(in.world_normal), normalize(uniforms.sun_dir));
    let sunlit = smoothstep(-MOON_TERMINATOR_WIDTH, MOON_TERMINATOR_WIDTH, n_dot_l);
    let shade = max(sunlit, clamp(uniforms.moon_earthshine, 0.0, 1.0));
    return vec4<f32>(albedo * shade * uniforms.moon_brightness, 1.0);
}
