// The lens everything behind the globe is drawn through: from a direction to
// the frame and back.

/// The horizontal half-extent of the sky lens in projected-plane units. A
/// direction `theta` from the view axis lands at `tan(theta / 2)`, and this is
/// what puts the frame's horizontal edge at NDC 1. Mirrored by
/// `sky_lens_edge_radius` in `scene::sky_lens`.
///
/// Neither end of the clamp is the slider's. The slider spans the short edge and
/// this is the horizontal lens an output derives from it: a wide output or a
/// span derives a wider one, up to where the lens goes singular at 360, and a
/// narrow one a narrower one, down to the tangent's zero.
/// `scene::sky_lens::SKY_FOV_MIN` and `SKY_FOV_MAX` are the same numbers and
/// say where they come from.
fn sky_lens_edge_radius() -> f32 {
    return tan(clamp(uniforms.sky_fov, 1.0, 330.0) * PI / 720.0);
}

struct SkyLensPoint {
    /// Where the direction lands, in NDC, pan included.
    ndc: vec2<f32>,
    /// Its angle from the view axis, which is what says whether it is in front
    /// of the lens at all.
    theta: f32,
};

/// The sky lens's forward projection: where a view-space direction lands.
///
/// Stereographic, so a direction `theta` off the view axis lands at
/// `tan(theta / 2)` along its own radial direction, and one uniform scale takes
/// that to NDC. The inverse is `sky_lens_direction`, and the image of a cone
/// about a direction is `sun_disc`; this is the point mapping the star sprites
/// and the Moon's vertices both go through.
fn sky_lens_project(view_direction: vec3<f32>) -> SkyLensPoint {
    let theta = acos(clamp(-view_direction.z, -1.0, 1.0));
    let transverse_length = length(view_direction.xy);
    var radial_direction = vec2<f32>(0.0);
    if transverse_length > 0.000001 {
        radial_direction = view_direction.xy / transverse_length;
    }
    let projected_radius = tan(min(theta, PI - 0.001) * 0.5);
    let aspect = uniforms.viewport_size.x / uniforms.viewport_size.y;
    var out: SkyLensPoint;
    out.ndc = radial_direction * projected_radius / sky_lens_edge_radius()
        * vec2<f32>(1.0, aspect)
        + uniforms.screen_offset;
    out.theta = theta;
    return out;
}

/// The view-space direction a catalog direction points along.
///
/// Two rotations: the equatorial J2000 frame into the world, then the world
/// into the eye. Everything drawn from a celestial direction goes through this
/// one composition, and `milky_way_direction` is its inverse.
fn view_from_eqj(eqj_direction: vec3<f32>) -> vec3<f32> {
    let world_direction = uniforms.world_from_eqj * eqj_direction;
    return normalize((uniforms.sky_view * vec4<f32>(world_direction, 0.0)).xyz);
}

fn ndc_to_pixels(ndc: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(
        (ndc.x + 1.0) * 0.5 * uniforms.viewport_size.x,
        (1.0 - ndc.y) * 0.5 * uniforms.viewport_size.y,
    );
}

/// The angle the frame's furthest corner sits at, allowing for the pan.
fn sky_corner_angle() -> f32 {
    let aspect = uniforms.viewport_size.x / uniforms.viewport_size.y;
    let corner = vec2<f32>(1.0, 1.0) + abs(uniforms.screen_offset);
    let projected = length(vec2<f32>(corner.x, corner.y / aspect)) * sky_lens_edge_radius();
    return 2.0 * atan(projected);
}

/// The view-space direction a framebuffer position looks along, by inverting
/// the sky lens analytically.
fn sky_lens_direction(position: vec2<f32>) -> vec3<f32> {
    let ndc = vec2<f32>(
        position.x / uniforms.viewport_size.x * 2.0 - 1.0,
        1.0 - position.y / uniforms.viewport_size.y * 2.0,
    );
    let aspect = uniforms.viewport_size.x / uniforms.viewport_size.y;
    let projected = (ndc - uniforms.screen_offset) / vec2<f32>(1.0, aspect);
    let length_projected = length(projected);
    var radial = vec2<f32>(1.0, 0.0);
    if length_projected > 0.000001 {
        radial = projected / length_projected;
    }
    let theta = 2.0 * atan(length_projected * sky_lens_edge_radius());
    return vec3<f32>(radial * sin(theta), -cos(theta));
}

/// The four corners of a screen-aligned quad, generated from the vertex index
/// so the three draws that use one need no vertex buffer.
fn sky_quad_corner(vertex_index: u32) -> vec2<f32> {
    let corners = array<vec2<f32>, 4>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>(-1.0,  1.0),
        vec2<f32>( 1.0,  1.0),
    );
    return corners[vertex_index];
}
