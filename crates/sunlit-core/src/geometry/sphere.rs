use bytemuck::{Pod, Zeroable};

/// A vertex with position and UV coordinates.
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub uv: [f32; 2],
}

impl Vertex {
    /// The vertex buffer layout descriptor for wgpu.
    pub fn buffer_layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: size_of::<Vertex>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[
                // position
                wgpu::VertexAttribute {
                    offset: 0,
                    shader_location: 0,
                    format: wgpu::VertexFormat::Float32x3,
                },
                // uv
                wgpu::VertexAttribute {
                    offset: 12,
                    shader_location: 1,
                    format: wgpu::VertexFormat::Float32x2,
                },
            ],
        }
    }
}

/// Mesh data for a UV sphere.
pub struct SphereMesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

/// Stacks of the globe's mesh, the rings from pole to pole.
pub const GLOBE_STACKS: u32 = 64;

/// Sectors of the globe's mesh, the slices round the pole.
pub const GLOBE_SECTORS: u32 = 64;

/// The angle from the middle of the largest facet of a UV sphere of `stacks`
/// and `sectors` to its corners: half the diagonal of a quad at the equator,
/// a stack high and a sector wide, which is the circumradius of each of its
/// two triangles.
#[must_use]
pub fn facet_radius(stacks: u32, sectors: u32) -> f64 {
    let stack = std::f64::consts::PI / f64::from(stacks);
    let sector = std::f64::consts::TAU / f64::from(sectors);
    0.5 * stack.hypot(sector)
}

/// Generate a UV sphere with the given number of stacks (horizontal rings)
/// and sectors (vertical slices).
#[expect(
    clippy::many_single_char_names,
    clippy::cast_precision_loss,
    reason = "i, j, u and v are the mesh's own names, and a ring count is far inside the f32 mantissa"
)]
pub fn generate_uv_sphere(stacks: u32, sectors: u32) -> SphereMesh {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();

    let stacks_f = stacks as f32;
    let sectors_f = sectors as f32;

    // Generate vertices
    for i in 0..=stacks {
        let stack_angle =
            std::f32::consts::FRAC_PI_2 - (i as f32) * std::f32::consts::PI / stacks_f;
        let xy = stack_angle.cos();
        let y = stack_angle.sin();

        for j in 0..=sectors {
            let sector_angle = (j as f32) * 2.0 * std::f32::consts::PI / sectors_f;

            let x = xy * sector_angle.cos();
            let z = xy * sector_angle.sin();

            let u = j as f32 / sectors_f;
            let v = i as f32 / stacks_f;

            vertices.push(Vertex {
                position: [x, y, z],
                uv: [u, v],
            });
        }
    }

    // Generate indices (two triangles per quad)
    for i in 0..stacks {
        for j in 0..sectors {
            let first = i * (sectors + 1) + j;
            let second = first + sectors + 1;

            // First triangle (CCW from outside)
            indices.push(first);
            indices.push(first + 1);
            indices.push(second);

            // Second triangle (CCW from outside)
            indices.push(first + 1);
            indices.push(second + 1);
            indices.push(second);
        }
    }

    SphereMesh { vertices, indices }
}
