// ---------------------------------------------------------------------------
// The Moon's shadow
//
// Mirrored by `surface_point`, `light_left` and `ShadowLook::shade` in
// `scene::eclipse`, which the CPU tests and gates the frame with.
// Everything is measured in the frame of the shadow's axis, from
// differences of numbers the size of the Moon's distance, which is what
// holds in f32 where the angle between the two directions would not.
// ---------------------------------------------------------------------------

/// Bit 5 of `uniforms.flags`: the Moon's penumbra reaches the shells this
/// frame, in the blend mode, so the eclipse fields are filled.
const FLAG_ECLIPSE: u32 = 32u;

/// `scene::eclipse::SOFT_START`.
const ECLIPSE_SOFT_START: f32 = 0.03;

/// The place on the WGS84 ellipsoid whose normal is `n`, raised `height`
/// along it: the true point a fragment of the sphere at `n` stands for.
fn eclipse_surface_point(n: vec3<f32>, height: f32) -> vec3<f32> {
    let e2 = uniforms.eclipse_earth_e2;
    let normal_radius = uniforms.eclipse_earth_radius / sqrt(1.0 - e2 * n.y * n.y);
    return normal_radius * vec3<f32>(n.x, (1.0 - e2) * n.y, n.z) + height * n;
}

/// Area shared by two circles whose centers are `d` apart, as
/// `scene::disk_occlusion::overlap_area` has it.
fn disk_overlap(r0: f32, r1: f32, d: f32) -> f32 {
    if r0 <= 0.0 || r1 <= 0.0 || d >= r0 + r1 {
        return 0.0;
    }
    if d <= abs(r0 - r1) {
        let contained = min(r0, r1);
        return PI * contained * contained;
    }
    let a0 = acos(clamp((d * d + r0 * r0 - r1 * r1) / (2.0 * d * r0), -1.0, 1.0));
    let a1 = acos(clamp((d * d + r1 * r1 - r0 * r0) / (2.0 * d * r1), -1.0, 1.0));
    let kite = 0.5 * sqrt(max((-d + r0 + r1) * (d + r0 - r1) * (d - r0 + r1) * (d + r0 + r1), 0.0));
    return r0 * r0 * a0 + r1 * r1 * a1 - kite;
}

/// `atan` and `asin` for the eclipse's angles, all under 0.02, where the two
/// terms are exact to f32. The built-ins may be off by 7e-5, which is over a
/// hundredth of the Sun's radius.
fn small_atan(x: f32) -> f32 {
    return x - x * x * x / 3.0;
}

fn small_asin(x: f32) -> f32 {
    return x + x * x * x / 6.0;
}

/// The share of sunlight that reaches the place drawn at `n`, `height` above
/// the ground: the share of the Sun's light the Moon's disk leaves uncovered,
/// the Sun taken as the block's rings of uniform brightness.
fn eclipse_light(n: vec3<f32>, height: f32) -> f32 {
    let axis = uniforms.eclipse_axis;
    let q = eclipse_surface_point(n, height) - uniforms.eclipse_moon;
    let z = dot(q, axis);
    if z <= 0.0 {
        return 1.0;
    }
    let r = length(q - z * axis);
    let separation = small_atan(r / z) - small_atan(r / (z + uniforms.eclipse_moon_to_sun));
    let moon_radius = small_asin(uniforms.eclipse_moon_radius / length(q));
    let sun_radius = small_asin(uniforms.eclipse_sun_radius / length(q + uniforms.eclipse_moon_to_sun * axis));
    let moon = moon_radius / sun_radius;
    let d = separation / sun_radius;
    if d >= 1.0 + moon {
        return 1.0;
    }
    var inner_radius = 0.0;
    var inner_overlap = 0.0;
    var covered = 0.0;
    for (var i = 0; i < 4; i = i + 1) {
        let radius = uniforms.eclipse_ring_radii[i];
        let overlap = disk_overlap(radius, moon, d);
        covered += uniforms.eclipse_ring_weights[i] * (overlap - inner_overlap)
            / (PI * (radius * radius - inner_radius * inner_radius));
        inner_radius = radius;
        inner_overlap = overlap;
    }
    return clamp(1.0 - covered, 0.0, 1.0);
}

/// What the eclipse leaves of every term that is sunlight at `n`, `height`
/// above the ground: the darkest place's own brightness there, rising on a
/// power curve to full light where the light left is the reach above it,
/// scaled by the strength setting. Exactly one outside the gate.
fn eclipse_shade(n: vec3<f32>, height: f32) -> f32 {
    if (uniforms.flags & FLAG_ECLIPSE) == 0u {
        return 1.0;
    }
    let x = clamp((eclipse_light(n, height) - uniforms.eclipse_darkest) / uniforms.eclipse_reach, 0.0, 1.0);
    let curve = x * pow((x + ECLIPSE_SOFT_START) / (1.0 + ECLIPSE_SOFT_START), uniforms.eclipse_falloff - 1.0);
    let drawn = uniforms.eclipse_umbra + (1.0 - uniforms.eclipse_umbra) * curve;
    return mix(1.0, drawn, uniforms.eclipse_strength);
}
