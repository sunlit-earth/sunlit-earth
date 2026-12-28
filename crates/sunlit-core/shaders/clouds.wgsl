// ---------------------------------------------------------------------------
// The cloud shell
// ---------------------------------------------------------------------------

@vertex
fn vs_cloud(in: VertexInput) -> VertexOutput {
    return shell_vertex(in, uniforms.cloud_sphere_radius);
}

// Smallest transmittance the night opacity slider can ask for, which is what
// its top end means: one over this is the largest optical depth, and at 32 a
// cloud the source gives a coverage of 0.1 still hides what is under it.
const NIGHT_OPACITY_MIN_TRANSMITTANCE: f32 = 0.03125;

// The highest clear-sky level a haze removal of 1 or less takes off. Above it
// the estimate can no longer tell cold ground from a deck wider than its
// window, so only a haze above 1 reaches it.
const CLOUD_HAZE_CAP: f32 = 0.85;

/// What a haze removal of `haze` takes off a clear-sky level of `background`.
/// Up to 1 that share of the level up to the cap; beyond 1 the cap is lifted
/// instead, so it never takes off more than the estimate, only more of it
/// where cold ground reads above the cap.
fn haze_removed(haze: f32, background: f32) -> f32 {
    let cap = CLOUD_HAZE_CAP + max(haze - 1.0, 0.0) * (1.0 - CLOUD_HAZE_CAP);
    return min(haze, 1.0) * min(background, cap);
}

// Face width of the water mask level the land weight reads, about 80 km a
// texel, which is how soft a coastline the cloud settings change across.
const LAND_WEIGHT_FACE: f32 = 128.0;

/// The ocean's value of a cloud setting moved toward the land's by `land`.
/// The same blend as `mix`, written so that two equal values come back as
/// that value exactly.
fn by_land(ocean: f32, land_value: f32, land: f32) -> f32 {
    return ocean + (land_value - ocean) * land;
}

@fragment
fn fs_cloud(in: VertexOutput) -> @location(0) vec4<f32> {
    let raw = textureSample(sphere_texture, sphere_sampler, in.uv).r;
    let background = textureSample(cloud_background, sphere_sampler, in.uv).r;
    let n = normalize(in.world_normal);
    // An explicit level, not an explicit gradient, so Metal takes it from a
    // cube. The level follows the mask's own size, and a 1x1 dummy, which
    // makes every point land, is read at its only level.
    let mask_level = max(log2(f32(textureDimensions(water_cube).x) / LAND_WEIGHT_FACE), 0.0);
    let land = 1.0 - textureSampleLevel(water_cube, sphere_sampler, equi_angular(n), mask_level).r;
    let cloud_floor = by_land(uniforms.cloud_floor_ocean, uniforms.cloud_floor_land, land);
    let cloud_gamma = by_land(uniforms.cloud_gamma_ocean, uniforms.cloud_gamma_land, land);
    let latitude = degrees(asin(min(abs(n.y), 1.0)));
    let half_band = max(0.5 * uniforms.cloud_haze_band, 0.01);
    let poleward = smoothstep(
        uniforms.cloud_haze_latitude - half_band,
        uniforms.cloud_haze_latitude + half_band,
        latitude,
    );
    // The two amounts are blended rather than the two strengths: above 1 an
    // amount stops growing once the cap passes the level, so a blended
    // strength would finish its change early in the band.
    let removed = mix(
        haze_removed(uniforms.cloud_haze_equator, background),
        haze_removed(uniforms.cloud_haze_pole, background),
        poleward,
    );
    // Taking the background off and then the floor is one subtraction of
    // 1 - (1 - removed) * (1 - floor), written so that no haze leaves the
    // floor exactly as it is.
    let local_floor = cloud_floor + removed * (1.0 - cloud_floor);
    let floored = saturate((raw - local_floor) / max(1.0 - local_floor, 0.001));
    let cloud_density = pow(floored, 1.0 / max(cloud_gamma, 0.01));
    let n_dot_l = shell_n_dot_l(n);
    // A cloud top at the shell's radius keeps the direct beam until the Sun is
    // sqrt(1 - 1/r^2) below its local horizontal, which is the same tangent
    // condition fs_rayleigh calls earth_limb_ndotv. So the ramp is centered
    // there rather than on the ground's terminator.
    let shell_shift = sqrt(1.0 - 1.0 / (uniforms.cloud_sphere_radius * uniforms.cloud_sphere_radius));
    let w = uniforms.cloud_terminator;
    let sunlit = smoothstep(-shell_shift - w, -shell_shift + w, n_dot_l);
    let sunlight = eclipse_shade(n, uniforms.cloud_sphere_radius - 1.0);
    // cloud_night is a fraction of display white, not an irradiance: see the
    // field's doc comment in uniforms.rs.
    let brightness = mix(vec3<f32>(uniforms.cloud_night), vec3<f32>(sunlight), sunlit);
    // The two hemispheres carry their own opacity, because one alpha does not
    // read the same on both: the day side keeps the multiply on coverage, and
    // the night side reads its slider as an optical depth, which is what puts
    // full cover at the top of the range and leaves an edge that still fades.
    // `docs/rendering.md` has the measurements that forced the split.
    let depth = uniforms.cloud_opacity_night
        / max(1.0 - uniforms.cloud_opacity_night, NIGHT_OPACITY_MIN_TRANSMITTANCE);
    // The base is held off zero because pow(0, 0) is a NaN through WGSL's
    // exp2(y * log2(x)), and a fully dense cloud at zero night opacity is
    // exactly that call.
    let night_alpha = saturate(1.0 - pow(max(1.0 - cloud_density, 1e-6), depth));
    let day_alpha = cloud_density * uniforms.cloud_opacity;
    return vec4<f32>(brightness, mix(night_alpha, day_alpha, sunlit));
}
