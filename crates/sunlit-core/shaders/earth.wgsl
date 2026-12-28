// ---------------------------------------------------------------------------
// The globe's surface: the day and night maps, the water and the sea ice
// ---------------------------------------------------------------------------

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = uniforms.mvp * vec4<f32>(in.position, 1.0);
    out.uv = in.uv;
    // On a unit sphere, the vertex position IS the surface normal
    out.world_normal = in.position;
    return out;
}

/// Schlick-like Fresnel reflectance for water.
/// f0 = 0.02 is the normal-incidence reflectance of water.
/// The exponent controls the extent of the effect: 5.0 is the
/// physical Schlick approximation; lower values spread the
/// effect further from the limb, higher values concentrate it.
fn schlick_fresnel(n_dot_v: f32, exponent: f32) -> f32 {
    let f0 = 0.02;
    return f0 + (1.0 - f0) * pow(1.0 - n_dot_v, exponent);
}

const FOUR_OVER_PI: f32 = 1.2732395447351628;

/// The warped direction of the equi-angular cube for a unit normal: the
/// tangent warp with theta = pi / 4, `atan(n / m) * 4 / pi` with `m` the largest
/// component's magnitude.
///
/// Its largest component is exactly +-1 and the other two are the equi-angular
/// coordinates on that face, so the hardware's face selection and its face
/// coordinates are the ones the bake used, with the cube in the world frame.
/// It is continuous everywhere, face edges included, which is what makes the
/// implicit derivatives of a sample through it sound.
fn equi_angular(n: vec3<f32>) -> vec3<f32> {
    let a = abs(n);
    return atan(n / max(a.x, max(a.y, a.z))) * FOUR_OVER_PI;
}

/// The day texel's luminance, on its stored sRGB values, over which the water
/// term fades out. Open water is the flattened fill, at most 46 of 255 after
/// the BC7 transcode, and the sea ice the bake composited over it is at least
/// 76 where it covers a texel fully, so a texel between is partly covered.
const ICE_LUMA_FOOT: f32 = 52.0 / 255.0;
const ICE_LUMA_TOP: f32 = 76.0 / 255.0;
const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);

/// The latitudes, in degrees from the equator, over which the ice term fades
/// in. The bake composites sea ice within its polar caps alone, which reach to
/// 35 degrees, so nearer the equator a bright texel over water is a coast's
/// land, and the water beside it keeps its glint.
const ICE_LATITUDE_FOOT: f32 = 30.0;
const ICE_LATITUDE_TOP: f32 = 35.0;

/// The night draws sea ice in the color the Black Marble gives the ice sheets,
/// on its stored sRGB values, scaled by the day texel's luminance against
/// winter pack's, so thin ice and leads stay darker as they are by day.
const NIGHT_ICE: vec3<f32> = vec3<f32>(41.0 / 255.0, 49.0 / 255.0, 81.0 / 255.0);
const NIGHT_ICE_DAY_LUMA: f32 = 240.0 / 255.0;

/// The night texel with the ice in place of its water's share of the fill, as
/// the bake composites the day's, so a coast's land and its lights keep their
/// color. The result stays between the texel and the ice, so water that is not
/// the fill, lights at sea, is not brightened past both.
fn night_with_ice(night: vec3<f32>, ice: vec3<f32>, weight: f32) -> vec3<f32> {
    let fill = unpack4x8unorm(uniforms.night_ocean).rgb;
    return clamp(night + weight * (ice - fill), min(night, ice), max(night, ice));
}

/// What the globe's surface holds at a fragment: the day color, the night
/// color in blend mode, and how much of it is open water, 0 to 1, by the mask.
struct Surface {
    day: vec3<f32>,
    night: vec3<f32>,
    water: f32,
}

/// Bit 2 of `uniforms.flags`: the cube at binding 4 is the night floor drawn
/// alone, so what refines it is the night half of the page table.
const FLAG_NIGHT_ALONE: u32 = 4u;

/// The kinds of one half of a page table entry, in its bits 14 and 15; zero is
/// the floor. Bits 12 and 13 of a tile say how many levels coarser than the
/// finest it is, and bits 0 to 11 its layer.
const PAGE_OCEAN: u32 = 1u;
const PAGE_TILE: u32 = 2u;

/// Where a warped direction falls on its face: the face in cube layer order,
/// its coordinates 0 to 1 across the face, along a row and then down a column,
/// and their screen derivatives.
struct FacePoint {
    face: u32,
    uv: vec2<f32>,
    ddx: vec2<f32>,
    ddy: vec2<f32>,
}

/// The face and the face coordinates the hardware's cube table gives `w`, and
/// their derivatives from those of `w` by the quotient rule, as the hardware
/// takes a cube's own: which is what keeps a tile's footprint the floor's.
fn face_point(w: vec3<f32>, dx: vec3<f32>, dy: vec3<f32>) -> FacePoint {
    let a = abs(w);
    var face: u32;
    var along: vec3<f32>;
    var down: vec3<f32>;
    var major: vec3<f32>;
    if a.x >= a.y && a.x >= a.z {
        face = select(1u, 0u, w.x > 0.0);
        along = vec3<f32>(0.0, 0.0, select(1.0, -1.0, w.x > 0.0));
        down = vec3<f32>(0.0, -1.0, 0.0);
        major = vec3<f32>(sign(w.x), 0.0, 0.0);
    } else if a.y >= a.z {
        face = select(3u, 2u, w.y > 0.0);
        along = vec3<f32>(1.0, 0.0, 0.0);
        down = vec3<f32>(0.0, 0.0, sign(w.y));
        major = vec3<f32>(0.0, sign(w.y), 0.0);
    } else {
        face = select(5u, 4u, w.z > 0.0);
        along = vec3<f32>(sign(w.z), 0.0, 0.0);
        down = vec3<f32>(0.0, -1.0, 0.0);
        major = vec3<f32>(0.0, 0.0, sign(w.z));
    }
    let m = dot(major, w);
    let st = vec2<f32>(dot(along, w), dot(down, w)) / m;
    let st_dx = (vec2<f32>(dot(along, dx), dot(down, dx)) - st * dot(major, dx)) / m;
    let st_dy = (vec2<f32>(dot(along, dy), dot(down, dy)) - st * dot(major, dy)) / m;
    // A GPU's division need not round correctly, so at a face edge `st` can
    // land a few ulps past it, which would put a tile at -1.
    let uv = clamp(st * 0.5 + 0.5, vec2<f32>(0.0), vec2<f32>(1.0));
    return FacePoint(face, uv, st_dx * 0.5, st_dy * 0.5);
}

/// What one half of a page table entry draws at `at`: `base`, the floor's
/// sample, the constant ocean color `ocean`, or the tile the entry names.
///
/// A tile is read through its gutter at the place `at` falls within it, with
/// the face coordinates' own derivatives scaled into the layer, so it samples
/// the footprint the floor's sample covers.
fn refined(entry: u32, base: vec3<f32>, ocean: u32, at: FacePoint) -> vec3<f32> {
    let kind = entry >> 14u;
    if kind == PAGE_OCEAN {
        return unpack4x8unorm(ocean).rgb;
    }
    if kind != PAGE_TILE {
        return base;
    }
    let across = f32(textureDimensions(page_table).x >> ((entry >> 12u) & 3u));
    let place = at.uv * across;
    let tile = min(floor(place), vec2<f32>(across - 1.0));
    let layer_texels = uniforms.tile_texels + 2.0 * uniforms.tile_gutter;
    let coords = (uniforms.tile_gutter + (place - tile) * uniforms.tile_texels) / layer_texels;
    let scale = across * uniforms.tile_texels / layer_texels;
    return textureSampleGrad(
        tile_array, sphere_sampler, coords, entry & 0xFFFu, at.ddx * scale, at.ddy * scale
    ).rgb;
}

/// The cubes are read with `textureSample`, whose implicit derivatives are the
/// screen derivatives of `w`, and never with `textureSampleGrad`: naga's MSL
/// writer passes every explicit gradient as `metal::gradient2d`, which Metal
/// refuses from a cube. Both branches are taken on uniforms alone, so the
/// samples and the derivatives stay in the uniform control flow they need;
/// the page table's choice between the floor and a tile is made per fragment
/// after them, and a tile is read with explicit gradients from a 2D array.
fn globe_surface(in: VertexOutput) -> Surface {
    let single = uniforms.terminator_width < 0.0;
    let w = equi_angular(normalize(in.world_normal));
    let w_dx = dpdx(w);
    let w_dy = dpdy(w);
    let day_floor = textureSample(day_cube, sphere_sampler, w).rgb;
    let water = textureSample(water_cube, sphere_sampler, w).r;
    var night_floor = vec3<f32>(0.0);
    if !single {
        night_floor = textureSample(night_cube, sphere_sampler, w).rgb;
    }

    let at = face_point(w, w_dx, w_dy);
    let cells = textureDimensions(page_table).x;
    let cell = min(vec2<u32>(at.uv * f32(cells)), vec2<u32>(cells - 1u));
    let entry = textureLoad(page_table, cell, at.face, 0).x;
    if single {
        let night_alone = (uniforms.flags & FLAG_NIGHT_ALONE) != 0u;
        let half = select(entry & 0xFFFFu, entry >> 16u, night_alone);
        let ocean = select(uniforms.day_ocean, uniforms.night_ocean, night_alone);
        return Surface(refined(half, day_floor, ocean, at), vec3<f32>(0.0), water);
    }
    return Surface(
        refined(entry & 0xFFFFu, day_floor, uniforms.day_ocean, at),
        refined(entry >> 16u, night_floor, uniforms.night_ocean, at),
        water
    );
}

/// `texel` with the open water's share of its pack's fill moved by `shift`,
/// the chosen color less the fill, clamped for `apply_gamma`.
fn recolor_ocean(texel: vec3<f32>, open_water: f32, shift: vec3<f32>) -> vec3<f32> {
    return clamp(texel + open_water * shift, vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let surface = globe_surface(in);

    let n = normalize(in.world_normal);
    let latitude = degrees(asin(clamp(n.y, -1.0, 1.0)));
    let day_luma = dot(surface.day, LUMA);
    let ice = smoothstep(ICE_LATITUDE_FOOT, ICE_LATITUDE_TOP, abs(latitude))
        * smoothstep(ICE_LUMA_FOOT, ICE_LUMA_TOP, day_luma);
    let water = surface.water * (1.0 - ice);

    // The night drawn alone has no day texel and so no ice: its frozen seas
    // are the fill, and its whole share of water takes the night's color.
    let night_alone = (uniforms.flags & FLAG_NIGHT_ALONE) != 0u;
    var surface_texel = surface.day;
    if night_alone {
        if any(uniforms.night_ocean_shift != vec3<f32>(0.0)) {
            surface_texel = recolor_ocean(surface_texel, surface.water, uniforms.night_ocean_shift);
        }
    } else if any(uniforms.day_ocean_shift != vec3<f32>(0.0)) {
        surface_texel = recolor_ocean(surface_texel, water, uniforms.day_ocean_shift);
    }

    // If terminator_width is negative, we're in single-texture mode
    // (the night texture binding is a dummy placeholder)
    if uniforms.terminator_width < 0.0 {
        let gamma = select(uniforms.day_gamma, uniforms.night_gamma, night_alone);
        let saturation = select(uniforms.day_saturation, uniforms.night_saturation, night_alone);
        return vec4<f32>(adjust_saturation(apply_gamma(surface_texel, gamma), saturation), 1.0);
    }

    var day_rgb = apply_gamma(surface_texel, uniforms.day_gamma);
    day_rgb = adjust_saturation(day_rgb, uniforms.day_saturation);

    let night_ice = NIGHT_ICE * min(day_luma / NIGHT_ICE_DAY_LUMA, 1.0);
    var night_texel = night_with_ice(surface.night, night_ice, ice * surface.water);
    if any(uniforms.night_ocean_shift != vec3<f32>(0.0)) {
        night_texel = recolor_ocean(night_texel, water, uniforms.night_ocean_shift);
    }
    var night_rgb = apply_gamma(night_texel, uniforms.night_gamma);
    night_rgb = adjust_saturation(night_rgb, uniforms.night_saturation);

    let n_dot_l = dot(n, uniforms.sun_dir);
    let sunlight = eclipse_shade(n, 0.0);

    let result = blend_fragment_lit(
        day_rgb, night_rgb, n_dot_l,
        uniforms.terminator_width,
        (uniforms.flags & 1u) != 0u,
        uniforms.diffuse_floor,
        uniforms.diffuse_ramp,
        sunlight,
    );

    var color = result.color;

    if water > 0.0 {
        let v = normalize(uniforms.eye_pos - in.world_normal);
        let n_dot_v = max(dot(n, v), 0.0);
        let fresnel = schlick_fresnel(n_dot_v, uniforms.fresnel_exp);

        // Specular sun glint on water (Blinn-Phong with Fresnel)
        if uniforms.spec_intensity > 0.0 {
            let h = normalize(uniforms.sun_dir + v);
            let n_dot_h = max(dot(n, h), 0.0);
            let spec = pow(n_dot_h, uniforms.spec_shininess);
            // Normalize Fresnel by F0 so specular stays at its pre-Fresnel
            // intensity at normal incidence and only grows at grazing angles.
            let glint = spec * (fresnel / 0.02) * max(n_dot_l, 0.0) * result.blend
                        * uniforms.spec_intensity * water * sunlight;
            color += vec3<f32>(glint);
        }

        // Fresnel-driven diffuse color shift: at grazing angles, mix ocean
        // color toward a sky reflection color, simulating reduced
        // transmission and increased sky reflection on real water.
        if uniforms.fresnel_mix > 0.0 {
            let sky_color = vec3<f32>(0.5, 0.7, 0.9);
            color = mix(color, sky_color * result.blend * sunlight, fresnel * uniforms.fresnel_mix * water);
        }
    }

    return vec4<f32>(color, 1.0);
}
