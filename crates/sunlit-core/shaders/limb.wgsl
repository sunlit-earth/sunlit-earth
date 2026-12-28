// ---------------------------------------------------------------------------
// The light path through the band
//
// One model serves the Sun's disk, the glare's color and the Rayleigh shell's
// forward lobe: how much of the light survives a path whose lowest point is a
// given height above the surface, and what color it is by the time it arrives.
// Mirrored by `limb_air_mass`, `limb_transmission` and `limb_disk_amplitude`
// in `scene::limb_extinction`, which is what integrates it over the visible disk.
// It takes a height or a framebuffer position and nothing about the Sun, so
// the Moon can be given the same limb without moving anything here.
// ---------------------------------------------------------------------------

const EARTH_RADIUS_KM: f32 = 6371.0;
const ATMOSPHERE_SCALE_HEIGHT_KM: f32 = 7.0;
const HORIZON_AIR_MASS: f32 = 70.0;
/// Transmission per air mass for red, green and blue: Mallama's 90 and 73
/// percent with green fitted to his own table.
const CHANNEL_TRANSMISSION: vec3<f32> = vec3<f32>(0.90, 0.836, 0.73);
/// Where the disk stops being clipped white, as a gain on the green channel.
const DISK_FADE_GAIN: f32 = 40.0;

fn limb_air_mass(height_km: f32) -> f32 {
    return HORIZON_AIR_MASS
        * exp(-max(height_km, 0.0) / ATMOSPHERE_SCALE_HEIGHT_KM)
        * uniforms.sun_reddening;
}

fn limb_transmission_km(height_km: f32) -> vec3<f32> {
    return pow(CHANNEL_TRANSMISSION, vec3<f32>(limb_air_mass(height_km)));
}

/// The same light as a hue: divided by its largest channel, which red always
/// is, because the disk and the glare are clipped bright long before the path
/// stops carrying anything.
fn limb_hue_km(height_km: f32) -> vec3<f32> {
    let transmitted = limb_transmission_km(height_km);
    return transmitted / max(max(transmitted.r, transmitted.g), max(transmitted.b, 1e-30));
}

/// How far the disk is still drawn where the path carries almost nothing: a
/// tenth of the Sun is a blinding source, so it clips white down to about nine
/// kilometers and fades out below rather than being cut at the painted limb.
fn limb_disk_amplitude(green_transmission: f32) -> f32 {
    return sqrt(saturate(green_transmission * DISK_FADE_GAIN));
}

/// How high in the band a framebuffer position sits, in kilometers.
///
/// The painted annulus between the globe's silhouette and the atmosphere
/// shell's stands for the whole band, widened to `sun_zone_width` so the
/// gradient exists on a preview where the annulus is a pixel.
fn limb_band_height(position: vec2<f32>) -> f32 {
    let band_km = (uniforms.rayleigh_radius - 1.0) * EARTH_RADIUS_KM;
    let outside = length(position - uniforms.sun_globe_center) - uniforms.sun_globe_radius;
    return outside / max(uniforms.sun_zone_width, 0.0001) * band_km;
}

fn limb_transmission(position: vec2<f32>) -> vec3<f32> {
    return limb_transmission_km(limb_band_height(position));
}
