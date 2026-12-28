use glam::Mat4;

/// Groups all camera-related parameters that flow from the UI to the renderer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraParams {
    pub longitude: f32,
    pub latitude: f32,
    pub zoom: f32,
    pub offset_x: f32,
    pub offset_y: f32,
    pub tilt_deg: f32,
    pub yaw_deg: f32,
    pub pitch_deg: f32,
    /// Vertical field of view of the Earth lens, in degrees.
    pub fov_deg: f32,
}

impl Default for CameraParams {
    fn default() -> Self {
        Self {
            longitude: 0.0,
            latitude: 30.0,
            zoom: distance_to_zoom(8.0),
            offset_x: 0.0,
            offset_y: 0.0,
            tilt_deg: 0.0,
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            fov_deg: DEFAULT_CAMERA_FOV,
        }
    }
}

/// The Earth lens a preset and a fresh config start from.
pub(crate) const DEFAULT_CAMERA_FOV: f32 = 20.0;
/// Narrowest Earth lens the main window offers, in degrees.
pub(crate) const CAMERA_FOV_MIN: f32 = 10.0;
/// Widest Earth lens the main window offers, in degrees.
///
/// The perspective projection scales by `1 / tan(fov / 2)`, which reaches zero
/// at 180 degrees and takes the whole scene to a point with it. 170 is as wide
/// as the lens goes while the projection is still finite.
pub(crate) const CAMERA_FOV_MAX: f32 = 170.0;

/// Camera presets for the 3x3 preset grid in the UI.
///
/// Order: Europe, N. America, S. America, Africa, Asia, Oceania, Pacific,
/// Blue Marble, Earthrise.
///
/// The grid reads Africa, N. America, S. America / Asia, Europe, Oceania /
/// Pacific, Blue Marble, Earthrise. The two orders are deliberately different:
/// each button carries the index it fires, so the cells can be rearranged
/// without moving anything here or in a stored config.
pub const PRESETS: [CameraParams; 9] = [
    // 0: Europe (distance 3.2)
    CameraParams {
        longitude: 11.0,
        latitude: 24.0,
        zoom: 0.19,
        tilt_deg: 0.0,
        yaw_deg: 0.0,
        pitch_deg: 30.0,
        offset_x: 0.0,
        offset_y: 0.0,
        fov_deg: DEFAULT_CAMERA_FOV,
    },
    // 1: N. America
    CameraParams {
        longitude: -102.0,
        latitude: 32.0,
        zoom: 0.3,
        tilt_deg: 0.0,
        yaw_deg: 0.0,
        pitch_deg: 0.0,
        offset_x: 0.0,
        offset_y: 0.28,
        fov_deg: DEFAULT_CAMERA_FOV,
    },
    // 2: S. America
    CameraParams {
        longitude: -60.0,
        latitude: -20.0,
        zoom: 0.35,
        tilt_deg: 0.0,
        yaw_deg: 0.0,
        pitch_deg: 0.0,
        offset_x: 0.0,
        offset_y: 0.0,
        fov_deg: DEFAULT_CAMERA_FOV,
    },
    // 3: Africa
    CameraParams {
        longitude: 20.0,
        latitude: -10.0,
        zoom: 0.35,
        tilt_deg: 0.0,
        yaw_deg: 0.0,
        pitch_deg: 0.0,
        offset_x: 0.0,
        offset_y: 0.0,
        fov_deg: DEFAULT_CAMERA_FOV,
    },
    // 4: Asia
    CameraParams {
        longitude: 90.0,
        latitude: 24.0,
        zoom: 0.35,
        tilt_deg: 0.0,
        yaw_deg: 0.0,
        pitch_deg: 0.0,
        offset_x: 0.0,
        offset_y: 0.0,
        fov_deg: DEFAULT_CAMERA_FOV,
    },
    // 5: Oceania
    CameraParams {
        longitude: 147.0,
        latitude: -5.0,
        zoom: 0.22,
        tilt_deg: -155.0,
        yaw_deg: 0.0,
        pitch_deg: -26.0,
        offset_x: 0.0,
        offset_y: 0.0,
        fov_deg: DEFAULT_CAMERA_FOV,
    },
    // 6: Pacific
    CameraParams {
        longitude: -150.0,
        latitude: -20.0,
        zoom: 0.35,
        tilt_deg: 0.0,
        yaw_deg: 0.0,
        pitch_deg: 0.0,
        offset_x: 0.0,
        offset_y: 0.0,
        fov_deg: DEFAULT_CAMERA_FOV,
    },
    // 7: Blue Marble
    CameraParams {
        longitude: 37.4,
        latitude: -26.3,
        zoom: 0.35,
        tilt_deg: -176.0,
        yaw_deg: 0.0,
        pitch_deg: 0.0,
        offset_x: 0.0,
        offset_y: 0.0,
        fov_deg: DEFAULT_CAMERA_FOV,
    },
    // 8: Earthrise
    CameraParams {
        longitude: -12.0,
        latitude: 4.0,
        zoom: 0.75,
        tilt_deg: -116.0,
        yaw_deg: 0.0,
        pitch_deg: 45.0,
        offset_x: 0.0,
        offset_y: 0.0,
        fov_deg: DEFAULT_CAMERA_FOV,
    },
];

/// Minimum camera distance (closest zoom).
pub(crate) const ZOOM_DISTANCE_MIN: f32 = 1.5;
/// Maximum camera distance (farthest zoom).
pub(crate) const ZOOM_DISTANCE_MAX: f32 = 80.0;

/// Map a normalized slider value (0.0 to 1.0) to a camera distance
/// using an exponential curve: `1.5 * (80.0 / 1.5)^t`.
pub fn zoom_to_distance(t: f32) -> f32 {
    ZOOM_DISTANCE_MIN * (ZOOM_DISTANCE_MAX / ZOOM_DISTANCE_MIN).powf(t)
}

/// Inverse of `zoom_to_distance`: convert a camera distance back to
/// a normalized slider value.
pub(crate) fn distance_to_zoom(distance: f32) -> f32 {
    (distance / ZOOM_DISTANCE_MIN).ln() / (ZOOM_DISTANCE_MAX / ZOOM_DISTANCE_MIN).ln()
}

/// The Sun's apparent motion over the ground, in degrees of longitude an hour.
const DEGREES_PER_HOUR: f32 = 15.0;

/// A longitude in degrees, wrapped into `[-180, 180)`.
fn wrap180(degrees: f32) -> f32 {
    let wrapped = (degrees + 180.0).rem_euclid(360.0) - 180.0;
    if wrapped >= 180.0 { -180.0 } else { wrapped }
}

/// A time of day in hours, wrapped into `[0, 24)`.
fn wrap24(hours: f32) -> f32 {
    let wrapped = hours.rem_euclid(24.0);
    if wrapped >= 24.0 { 0.0 } else { wrapped }
}

/// The longitude the Sun stands over, in degrees east, from its direction in
/// the Earth-fixed world frame.
pub fn subsolar_longitude(sun: glam::Vec3) -> f32 {
    sun.x.atan2(sun.z).to_degrees()
}

/// The longitude beneath a camera at `solar_time`, the local apparent solar
/// time in hours, with the Sun in direction `sun`: 12:00 is the meridian the
/// Sun stands over and 18:00 the evening terminator, a quarter turn east.
pub fn longitude_of(solar_time: f32, sun: glam::Vec3) -> f32 {
    wrap180(subsolar_longitude(sun) + (solar_time - 12.0) * DEGREES_PER_HOUR)
}

/// The local apparent solar time at `longitude` with the Sun in direction
/// `sun`, in hours from 0 to 24. The inverse of [`longitude_of`].
pub fn solar_time_of(longitude: f32, sun: glam::Vec3) -> f32 {
    wrap24(12.0 + (longitude - subsolar_longitude(sun)) / DEGREES_PER_HOUR)
}

/// The longitude the Sun-fixed mode holds a time of day at: where the camera
/// would be with the Sun over the prime meridian. A drag measures its rate in
/// it, and the globe drag moves the time of day through it.
pub fn held_longitude(solar_time: f32) -> f32 {
    longitude_of(solar_time, glam::Vec3::Z)
}

/// The time of day a held longitude stands for. The inverse of
/// [`held_longitude`].
pub fn solar_time_of_held(longitude: f32) -> f32 {
    solar_time_of(longitude, glam::Vec3::Z)
}

/// Orbital camera that orbits around the origin.
pub struct OrbitalCamera {
    /// Camera longitude in degrees (-180 to 180)
    pub longitude_deg: f32,
    /// Camera latitude in degrees (-90 to 90)
    pub latitude_deg: f32,
    /// Distance from the origin
    pub distance: f32,
    /// Vertical field of view in degrees
    pub fov_deg: f32,
    /// Screen-space horizontal offset (-1.0 to 1.0)
    pub offset_x: f32,
    /// Screen-space vertical offset (-1.0 to 1.0)
    pub offset_y: f32,
    /// Camera roll (tilt) in degrees
    pub tilt_deg: f32,
    /// Camera yaw (horizontal look redirection) in degrees
    pub yaw_deg: f32,
    /// Camera pitch (vertical look redirection) in degrees
    pub pitch_deg: f32,
}

impl OrbitalCamera {
    pub fn new(longitude_deg: f32, latitude_deg: f32, distance: f32) -> Self {
        Self {
            longitude_deg,
            // Clamp to avoid gimbal lock: at ±90° the eye aligns with the
            // up vector, making look_at_mat4 produce a NaN view matrix.
            latitude_deg: latitude_deg.clamp(-89.9, 89.9),
            distance,
            fov_deg: DEFAULT_CAMERA_FOV,
            offset_x: 0.0,
            offset_y: 0.0,
            tilt_deg: 0.0,
            yaw_deg: 0.0,
            pitch_deg: 0.0,
        }
    }

    /// The camera a frame is drawn with. `write_uniforms` builds the frame's
    /// view and projection from it, and the residency measures tiles with the
    /// same one, so the two cannot disagree about what the frame shows. Both
    /// are given the camera `SceneParams::camera_at` resolves, never the
    /// settings' own.
    pub fn from_params(params: &CameraParams) -> Self {
        let mut camera = Self::new(
            params.longitude,
            params.latitude,
            zoom_to_distance(params.zoom),
        );
        camera.offset_x = params.offset_x;
        camera.offset_y = params.offset_y;
        camera.tilt_deg = params.tilt_deg;
        camera.yaw_deg = params.yaw_deg;
        camera.pitch_deg = params.pitch_deg;
        camera.fov_deg = params.fov_deg;
        camera
    }

    /// Compute the camera's position in world space.
    pub fn eye_position(&self) -> glam::Vec3 {
        let lon = self.longitude_deg.to_radians();
        let lat = self.latitude_deg.to_radians();

        let x = self.distance * lat.cos() * lon.sin();
        let y = self.distance * lat.sin();
        let z = self.distance * lat.cos() * lon.cos();

        glam::Vec3::new(x, y, z)
    }

    /// Compute the view matrix (camera looking at the origin with optional offset).
    ///
    /// Yaw and pitch shift the look-at target away from the origin along the
    /// camera's local right and up axes via `sin()` mapping: 0 degrees looks at
    /// the center, 90 degrees shifts the target by 1.0 (Earth's radius) toward
    /// the surface. Tilt remains a post-view Z rotation (roll around the forward
    /// axis).
    pub fn view_matrix(&self) -> Mat4 {
        let eye = self.eye_position();
        let up = glam::Vec3::Y;

        let forward = (-eye).normalize();
        let right = forward.cross(up).normalize();
        let cam_up = right.cross(forward).normalize();

        let target = glam::Vec3::ZERO
            + right * self.yaw_deg.to_radians().sin()
            + cam_up * self.pitch_deg.to_radians().sin();

        let base_view = glam::camera::rh::view::look_at_mat4(eye, target, up);

        let tilt = Mat4::from_rotation_z(self.tilt_deg.to_radians());
        tilt * base_view
    }

    /// Compute the projection matrix for the given aspect ratio.
    pub(crate) fn projection_matrix(&self, aspect_ratio: f32) -> Mat4 {
        glam::camera::rh::proj::directx::perspective(
            self.fov_deg.to_radians(),
            aspect_ratio,
            0.1,
            100.0,
        )
    }

    /// Compute the combined model-view-projection matrix.
    /// The model matrix is identity (sphere at origin).
    /// Applies a post-projection translation for screen-space pan/offset.
    pub fn mvp_matrix(&self, aspect_ratio: f32) -> Mat4 {
        let base_mvp = self.projection_matrix(aspect_ratio) * self.view_matrix();
        let offset = Mat4::from_translation(glam::Vec3::new(-self.offset_x, -self.offset_y, 0.0));
        offset * base_mvp
    }
}

#[cfg(test)]
mod tests;
