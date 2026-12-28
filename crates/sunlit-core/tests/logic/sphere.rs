use sunlit_core::geometry::sphere::{Vertex, generate_uv_sphere};

#[test]
fn sphere_has_correct_vertex_count() {
    let mesh = generate_uv_sphere(4, 8);
    // (stacks + 1) * (sectors + 1) vertices
    assert_eq!(mesh.vertices.len(), 5 * 9);
}

#[test]
fn sphere_has_correct_index_count() {
    let mesh = generate_uv_sphere(4, 8);
    // stacks * sectors * 6 indices (2 triangles per quad, 3 indices each)
    assert_eq!(mesh.indices.len(), 4 * 8 * 6);
}

#[test]
fn all_vertices_on_unit_sphere() {
    let mesh = generate_uv_sphere(32, 64);
    for v in &mesh.vertices {
        let len = (v.position[0].powi(2) + v.position[1].powi(2) + v.position[2].powi(2)).sqrt();
        assert!(
            (len - 1.0).abs() < 1e-5,
            "Vertex at {:?} has length {len}, expected 1.0",
            v.position
        );
    }
}

#[test]
fn uv_coordinates_in_range() {
    let mesh = generate_uv_sphere(16, 32);
    for v in &mesh.vertices {
        assert!(
            (0.0..=1.0).contains(&v.uv[0]) && (0.0..=1.0).contains(&v.uv[1]),
            "UV {:?} out of [0,1] range",
            v.uv
        );
    }
}

#[test]
fn indices_in_range() {
    let mesh = generate_uv_sphere(16, 32);
    let vertex_count = u32::try_from(mesh.vertices.len()).expect("mesh fits in u32 indices");
    for &idx in &mesh.indices {
        assert!(
            idx < vertex_count,
            "Index {idx} >= vertex count {vertex_count}"
        );
    }
}

#[test]
fn vertex_layout_has_two_attributes() {
    let layout = Vertex::buffer_layout();
    assert_eq!(layout.attributes.len(), 2);
    assert_eq!(layout.array_stride, 20); // 3+2 floats = 5 * 4 = 20 bytes
}
