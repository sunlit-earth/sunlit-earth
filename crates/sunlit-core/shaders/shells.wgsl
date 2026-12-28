/// A concentric shell around the globe: the same mesh, scaled to `radius`.
///
/// The four shells (clouds, Rayleigh, and the two nightglow layers) differ only
/// in which radius uniform they pass in. The normal is the unscaled unit-sphere
/// direction, which the scale leaves untouched.
fn shell_vertex(in: VertexInput, radius: f32) -> VertexOutput {
    var out: VertexOutput;
    let scaled = in.position * radius;
    out.clip_position = uniforms.mvp * vec4<f32>(scaled, 1.0);
    out.uv = in.uv;
    out.world_normal = in.position;
    return out;
}

/// Bits 3 and 4 of `uniforms.flags`: the surface mode shows one map lit
/// evenly, so the shells over the globe are lit as day everywhere, or as night
/// everywhere, rather than by the Sun.
const FLAG_UNIFORM_DAY: u32 = 8u;
const FLAG_UNIFORM_NIGHT: u32 = 16u;

fn shells_follow_the_sun() -> bool {
    return (uniforms.flags & (FLAG_UNIFORM_DAY | FLAG_UNIFORM_NIGHT)) == 0u;
}

/// The cosine of the Sun's angle from the zenith that the shells light the
/// point under `n` by: the Sun's own, or the noon or the midnight of every
/// point when the surface mode lights the globe evenly.
fn shell_n_dot_l(n: vec3<f32>) -> f32 {
    if (uniforms.flags & FLAG_UNIFORM_DAY) != 0u {
        return 1.0;
    }
    if (uniforms.flags & FLAG_UNIFORM_NIGHT) != 0u {
        return -1.0;
    }
    return dot(n, uniforms.sun_dir);
}

// --- Rayleigh scattering shell (closest to surface, ~1.003 radius) ---

@vertex
fn vs_rayleigh(in: VertexInput) -> VertexOutput {
    return shell_vertex(in, uniforms.rayleigh_radius);
}

@fragment
fn fs_rayleigh(in: VertexOutput) -> @location(0) vec4<f32> {
    let n = normalize(in.world_normal);
    let v = normalize(uniforms.eye_pos - in.world_normal);
    let n_dot_v = clamp(dot(n, v), 0.0, 1.0);
    let n_dot_l = shell_n_dot_l(n);
    let sunlight = eclipse_shade(n, uniforms.rayleigh_radius - 1.0);

    // Bidirectional falloff: Gaussian-like profile peaking where the view ray
    // grazes the Earth's surface (not at the shell edge). The shell is larger
    // than the physical atmosphere so fragments exist on both sides of the peak.
    // earth_limb_ndotv is the NdotV at which a ray is tangent to the unit sphere
    // from the atmosphere shell surface: cos(asin(1/R)) ≈ sqrt(1 - 1/R²).
    let r = uniforms.rayleigh_radius;
    let earth_limb_ndotv = sqrt(1.0 - 1.0 / (r * r));
    let dist_from_limb = (n_dot_v - earth_limb_ndotv) * uniforms.rayleigh_sharpness;
    let rim = exp(-dist_from_limb * dist_from_limb);

    // Day-side blue Rayleigh
    let day_t = smoothstep(-0.1, 0.2, n_dot_l);
    // Terminator orange (Gaussian peak at terminator)
    let term_t = exp(-n_dot_l * n_dot_l / 0.008);
    let day_color = vec3<f32>(0.1, 0.4, 0.9);  // deep blue, darker than ocean
    let term_color = vec3<f32>(1.0, 0.5, 0.2);  // orange spectral depletion
    // Night-side fadeout
    let night_fade = smoothstep(0.0, -0.3, n_dot_l);
    let color = mix(term_color * term_t * 0.5, day_color * sunlight, day_t) * (1.0 - night_fade);

    // The forward-scattering lobe around the Sun's own azimuth. Its color is the
    // same light path the Sun's disk is drawn through, taken at this fragment's
    // own ray height, so the band is red where the ray grazes the surface and
    // white where it leaves the atmosphere.
    //
    // The scattering angle is the composite's, not the scene's: between the
    // fragment's own sky-lens ray and the Sun's image, which is the frame every
    // other term about the Sun is measured in. The globe is painted through the
    // camera lens and the Sun through this one, so a lobe in the true angle
    // peaks where the true Sun crosses the true limb, which at a close camera
    // is many degrees from where the disk is drawn.
    //
    // The floor is subtracted and the remainder renormalized, the way the star
    // halo has the value at its own edge taken off: Henyey-Greenstein keeps a
    // few percent at every backscattering angle, and left in that few percent
    // warms the whole limb of every frame whose Sun is behind the camera, which
    // is not a lobe around anything.
    let ray = sky_lens_direction(in.clip_position.xy);
    let cos_scatter = dot(ray, normalize(uniforms.sun_view_dir));
    let g = uniforms.atmo_sunrise_g;
    let forward = pow((1.0 - g) * (1.0 - g) / max(1.0 + g * g - 2.0 * g * cos_scatter, 1e-4), 1.5);
    let backward = pow((1.0 - g) / (1.0 + g), 3.0);
    let lobe = max(forward - backward, 0.0) / max(1.0 - backward, 1e-4);
    let ray_height = (r * sqrt(max(1.0 - n_dot_v * n_dot_v, 0.0)) - 1.0) * EARTH_RADIUS_KM;
    // The atmosphere at the top of the band sees the Sun some ten degrees past
    // the surface terminator, so the gate reaches a little into the night side.
    // The lobe is a terminator effect, so a globe lit evenly has none.
    let sunlit = smoothstep(-0.2, 0.0, n_dot_l) * f32(shells_follow_the_sun());
    let sunrise = limb_hue_km(ray_height) * lobe * sunlit * uniforms.atmo_sunrise_glow * sunlight;

    // In-scattering: blue light scattered toward the viewer.
    // Extinction: original light blocked by the atmosphere (controlled by haze).
    // Both share the same spatial profile (rim) since they're the same interaction.
    let scatter = (color + sunrise) * rim * uniforms.rayleigh_intensity;
    let extinction = rim * uniforms.rayleigh_intensity * uniforms.rayleigh_haze;
    return vec4<f32>(scatter, extinction);
}

// --- Orange nightglow shell (sodium D + FeO, ~1.014 radius) ---

@vertex
fn vs_nightglow_orange(in: VertexInput) -> VertexOutput {
    return shell_vertex(in, uniforms.nightglow_orange_radius);
}

@fragment
fn fs_nightglow_orange(in: VertexOutput) -> @location(0) vec4<f32> {
    let n = normalize(in.world_normal);
    let v = normalize(uniforms.eye_pos - in.world_normal);
    let n_dot_v = clamp(dot(n, v), 0.0, 1.0);
    let n_dot_l = shell_n_dot_l(n);

    // Rim falloff toward disk center, with soft edge at the shell silhouette
    // to avoid a hard color band where the sphere geometry ends.
    let rim = pow(1.0 - n_dot_v, uniforms.nightglow_falloff)
            * smoothstep(0.0, 0.05, n_dot_v);

    // Night-side mask: fully fades before reaching the day side
    let night_mask = smoothstep(-0.05, -0.2, n_dot_l);
    // Time-of-night: orange is STRONGER near the terminator, weaker at midnight
    let depth = clamp(-n_dot_l, 0.0, 1.0);
    let time_mod = 1.0 - 0.5 * depth;
    // Latitude modulation: enhanced near +/-23 degrees geomagnetic latitude
    let lat = asin(clamp(n.y, -1.0, 1.0));
    let lat_mod = 0.7 + 0.3 * exp(-pow((abs(lat) - 0.4) / 0.2, 2.0));

    let color = vec3<f32>(1.0, 0.7, 0.2);  // warm orange-yellow (sodium D + FeO)
    let intensity = uniforms.nightglow_intensity * (1.0 - uniforms.nightglow_balance);
    let rgb = color * rim * intensity * night_mask * time_mod * lat_mod;

    return vec4<f32>(rgb + dither(in.clip_position), 0.0);
}

// --- Green nightglow shell (OI 557.7nm, ~1.015 radius) ---

@vertex
fn vs_nightglow_green(in: VertexInput) -> VertexOutput {
    return shell_vertex(in, uniforms.nightglow_green_radius);
}

@fragment
fn fs_nightglow_green(in: VertexOutput) -> @location(0) vec4<f32> {
    let n = normalize(in.world_normal);
    let v = normalize(uniforms.eye_pos - in.world_normal);
    let n_dot_v = clamp(dot(n, v), 0.0, 1.0);
    let n_dot_l = shell_n_dot_l(n);

    // Rim falloff toward disk center, with soft edge at the shell silhouette
    let rim = pow(1.0 - n_dot_v, uniforms.nightglow_falloff)
            * smoothstep(0.0, 0.05, n_dot_v);

    // Night-side mask: fully fades before reaching the day side
    let night_mask = smoothstep(-0.05, -0.2, n_dot_l);
    // Time-of-night: green is WEAKER near the terminator, STRONGER at midnight
    let depth = clamp(-n_dot_l, 0.0, 1.0);
    let time_mod = 0.5 + 0.5 * depth;
    // Latitude modulation: enhanced near +/-23 degrees geomagnetic latitude
    let lat = asin(clamp(n.y, -1.0, 1.0));
    let lat_mod = 0.7 + 0.3 * exp(-pow((abs(lat) - 0.4) / 0.2, 2.0));

    let color = vec3<f32>(0.2, 1.0, 0.3);  // green (OI 557.7nm)
    let intensity = uniforms.nightglow_intensity * uniforms.nightglow_balance;
    let rgb = color * rim * intensity * night_mask * time_mod * lat_mod;

    return vec4<f32>(rgb + dither(in.clip_position), 0.0);
}
