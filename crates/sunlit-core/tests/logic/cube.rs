use approx::assert_relative_eq;
use glam::DVec3;
use sunlit_core::geometry::cube::{FACES, direction, locate, texel_center, texel_coordinate};

/// Longitude and latitude in degrees, east and north positive.
fn lon_lat(dir: DVec3) -> (f64, f64) {
    (
        dir.x.atan2(dir.z).to_degrees(),
        dir.y.atan2(dir.x.hypot(dir.z)).to_degrees(),
    )
}

#[test]
fn every_face_center_points_along_its_axis() {
    let axes = [
        DVec3::X,
        DVec3::NEG_X,
        DVec3::Y,
        DVec3::NEG_Y,
        DVec3::Z,
        DVec3::NEG_Z,
    ];
    for (face, axis) in axes.into_iter().enumerate() {
        assert_eq!(direction(face, 0.0, 0.0), axis, "face {face}");
        assert_eq!(locate(axis), (face, 0.0, 0.0), "face {face}");
    }
}

/// The frame the bake uses: Africa upright on +Z, north up on the side
/// faces, east to the right, and the Arctic on +Y with longitude 0 toward
/// its bottom row.
#[test]
fn the_faces_sit_where_the_bake_put_them() {
    let (lon, lat) = lon_lat(direction(4, 0.0, -0.5));
    assert_relative_eq!(lon, 0.0);
    assert!(lat > 20.0, "row 0 of +Z is north: {lat}");
    let (lon, _) = lon_lat(direction(4, 0.5, 0.0));
    assert!(lon > 20.0, "the last column of +Z is east: {lon}");

    let (lon, lat) = lon_lat(direction(0, 0.0, 0.0));
    assert_relative_eq!(lon, 90.0);
    assert_relative_eq!(lat, 0.0);
    let (lon, _) = lon_lat(direction(1, 0.0, 0.0));
    assert_relative_eq!(lon, -90.0);
    let (lon, _) = lon_lat(direction(5, 0.0, 0.0));
    assert_relative_eq!(lon.abs(), 180.0);

    let (lon, lat) = lon_lat(direction(2, 0.0, 0.5));
    assert_relative_eq!(lon, 0.0);
    assert!(lat > 45.0 && lat < 90.0, "{lat}");
    let (_, lat) = lon_lat(direction(3, 0.0, 0.0));
    assert_relative_eq!(lat, -90.0);
}

#[test]
fn locate_inverts_direction_inside_every_face() {
    for face in 0..FACES {
        for (s, t) in [(-0.9, 0.3), (0.0, 0.99), (0.5, -0.5), (-0.99, -0.99)] {
            let (found, fs, ft) = locate(direction(face, s, t) * 3.0);
            assert_eq!(found, face);
            assert_relative_eq!(fs, s, epsilon = 1e-12);
            assert_relative_eq!(ft, t, epsilon = 1e-12);
        }
    }
}

/// Past the edge of a face the direction continues onto its neighbor, at
/// the angle the warped coordinate says: a step of one texel across the
/// edge is one texel's angle on either side of it.
#[test]
fn a_coordinate_past_the_edge_lands_on_the_neighbor_at_the_same_spacing() {
    let size = 64;
    let inside = direction(4, texel_center(63, size), 0.0);
    let outside = direction(4, texel_center(64, size), 0.0);
    let (face, s, t) = locate(outside);
    assert_eq!(face, 0, "right of +Z is +X");
    assert_relative_eq!(texel_coordinate(s, size), 0.0, epsilon = 1e-9);
    assert_relative_eq!(t, 0.0);
    assert_relative_eq!(
        inside.angle_between(outside),
        std::f64::consts::FRAC_PI_2 / f64::from(size),
        epsilon = 1e-12
    );
}

#[test]
fn texel_centers_and_coordinates_are_inverse() {
    for size in [1, 16, 2048] {
        for index in [-8, 0, 7, i64::from(size) + 3] {
            #[expect(clippy::cast_precision_loss, reason = "small test indices")]
            let expected = index as f64;
            assert_relative_eq!(
                texel_coordinate(texel_center(index, size), size),
                expected,
                epsilon = 1e-9
            );
        }
    }
    assert_relative_eq!(texel_center(0, 2), -0.5);
    assert_relative_eq!(texel_center(1, 2), 0.5);
}
