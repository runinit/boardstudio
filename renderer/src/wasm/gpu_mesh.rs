//! Slim triangle mesh geometry for scene objects.
//!
//! `three_d::Mesh` always uploads `u32` indices, `vec3` normals and linear-f32
//! `vec4` vertex colours (16 bytes per vertex). This geometry keeps the same
//! shading but uploads
//! - `u16` indices when the mesh has fewer than 65,535 vertices,
//! - no normal buffer for flat meshes (every normal equal, e.g. print layers),
//!   sending one uniform instead, and
//! - vertex colours as four normalized-on-the-GPU `u8` channels (4 bytes per
//!   vertex), linearized in the vertex shader exactly as `Srgba::to_linear_srgb`.

use super::*;
use three_d::{ElementBuffer, TriangleBuffer};

const VERTEX_SOURCE: &str = "
uniform mat4 viewProjection;
uniform mat4 modelMatrix;
uniform mat4 normalMatrix;
uniform vec3 flatNormal;
uniform int useFlatNormal;
in vec3 position;
in vec3 normal;
#ifdef USE_VERTEX_COLORS
in uvec4 color;
#endif
out vec3 pos;
out vec3 nor;
out vec4 col;
flat out int instance_id;

float srgb_to_linear(float c) {
    return c < 0.04045 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4);
}

void main() {
    vec4 worldPosition = modelMatrix * vec4(position, 1.0);
    gl_Position = viewProjection * worldPosition;
    pos = worldPosition.xyz / worldPosition.w;
    nor = normalize(mat3(normalMatrix) * (useFlatNormal == 1 ? flatNormal : normal));
    col = vec4(1.0);
#ifdef USE_VERTEX_COLORS
    vec4 raw = vec4(color) / 255.0;
    col = vec4(srgb_to_linear(raw.r), srgb_to_linear(raw.g), srgb_to_linear(raw.b), raw.a);
#endif
    instance_id = gl_InstanceID;
}
";

pub(super) struct GpuMesh {
    context: three_d::core::Context,
    positions: VertexBuffer<Vec3>,
    /// `None` when every normal equals `flat_normal`.
    normals: Option<VertexBuffer<Vec3>>,
    flat_normal: Vec3,
    colors: Option<VertexBuffer<[u8; 4]>>,
    indices: TriangleBuffer,
    aabb: AxisAlignedBoundingBox,
    transformation: Mat4,
}

/// The shared normal when every vertex normal is bit-identical.
pub(super) fn flat_normal(normals: &[Vec3]) -> Option<Vec3> {
    let first = *normals.first()?;
    let bits = |v: Vec3| [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()];
    let first_bits = bits(first);
    normals
        .iter()
        .all(|&normal| bits(normal) == first_bits)
        .then_some(first)
}

fn triangle_buffer(
    context: &three_d::core::Context,
    mesh: &CpuMesh,
    vertices: usize,
) -> TriangleBuffer {
    match &mesh.indices {
        Indices::U32(indices) if vertices < usize::from(u16::MAX) => {
            let narrow = indices
                .iter()
                .map(|&index| index as u16)
                .collect::<Vec<_>>();
            TriangleBuffer::IndexedU16(ElementBuffer::new_with_data(context, &narrow))
        }
        Indices::U32(indices) => {
            TriangleBuffer::IndexedU32(ElementBuffer::new_with_data(context, indices))
        }
        Indices::U16(indices) => {
            TriangleBuffer::IndexedU16(ElementBuffer::new_with_data(context, indices))
        }
        Indices::U8(indices) => {
            TriangleBuffer::IndexedU8(ElementBuffer::new_with_data(context, indices))
        }
        Indices::None => TriangleBuffer::Unindexed {
            number_of_vertices: vertices as u32,
        },
    }
}

impl GpuMesh {
    pub(super) fn new(context: &three_d::core::Context, mesh: &CpuMesh) -> Self {
        let positions = mesh_positions(mesh);
        let colors = mesh.colors.as_deref();
        let (normals, flat) = split_normals(context, mesh.normals.as_deref());
        let colors = upload_colors(context, colors);
        Self {
            context: context.clone(),
            positions: VertexBuffer::new_with_data(context, positions),
            normals,
            flat_normal: flat,
            colors,
            indices: triangle_buffer(context, mesh, positions.len()),
            aabb: AxisAlignedBoundingBox::new_with_positions(positions),
            transformation: Mat4::identity(),
        }
    }

    pub(super) fn from_parts(
        context: &three_d::core::Context,
        positions: &[Vec3],
        normals: Option<&[Vec3]>,
        colors: Option<&[Srgba]>,
        indices: &[u32],
        aabb: AxisAlignedBoundingBox,
    ) -> Self {
        let (normals, flat) = split_normals(context, normals);
        let colors = upload_colors(context, colors);
        let triangle_buf = if positions.len() < usize::from(u16::MAX) {
            let narrow = indices
                .iter()
                .map(|&index| index as u16)
                .collect::<Vec<_>>();
            TriangleBuffer::IndexedU16(ElementBuffer::new_with_data(context, &narrow))
        } else {
            TriangleBuffer::IndexedU32(ElementBuffer::new_with_data(context, indices))
        };
        Self {
            context: context.clone(),
            positions: VertexBuffer::new_with_data(context, positions),
            normals,
            flat_normal: flat,
            colors,
            indices: triangle_buf,
            aabb,
            transformation: Mat4::identity(),
        }
    }

    pub(super) fn set_indices(&mut self, indices: &[u32]) {
        match &mut self.indices {
            TriangleBuffer::IndexedU16(buffer) => {
                let narrow = indices
                    .iter()
                    .map(|&index| index as u16)
                    .collect::<Vec<_>>();
                buffer.fill(&narrow);
            }
            TriangleBuffer::IndexedU32(buffer) => {
                buffer.fill(indices);
            }
            _ => {}
        }
    }

    pub(super) fn set_aabb(&mut self, aabb: AxisAlignedBoundingBox) {
        self.aabb = aabb;
    }

    pub(super) fn has_colors(&self) -> bool {
        self.colors.is_some()
    }

    pub(super) fn transformation(&self) -> Mat4 {
        self.transformation
    }

    pub(super) fn set_transformation(&mut self, transformation: Mat4) {
        self.transformation = transformation;
    }
}

fn split_normals(
    context: &three_d::core::Context,
    normals: Option<&[Vec3]>,
) -> (Option<VertexBuffer<Vec3>>, Vec3) {
    match normals {
        Some(normals) => match flat_normal(normals) {
            Some(flat) => (None, flat),
            None => (
                Some(VertexBuffer::new_with_data(context, normals)),
                Vec3::new(0.0, 0.0, 1.0),
            ),
        },
        None => (None, Vec3::new(0.0, 0.0, 1.0)),
    }
}

fn upload_colors(
    context: &three_d::core::Context,
    colors: Option<&[Srgba]>,
) -> Option<VertexBuffer<[u8; 4]>> {
    colors.map(|colors| {
        let bytes = colors
            .iter()
            .map(|color| [color.r, color.g, color.b, color.a])
            .collect::<Vec<_>>();
        VertexBuffer::new_with_data(context, &bytes)
    })
}

impl<'a> IntoIterator for &'a GpuMesh {
    type Item = &'a dyn Geometry;
    type IntoIter = std::iter::Once<&'a dyn Geometry>;

    fn into_iter(self) -> Self::IntoIter {
        std::iter::once(self)
    }
}

impl Geometry for GpuMesh {
    fn aabb(&self) -> AxisAlignedBoundingBox {
        self.aabb.transformed(self.transformation)
    }

    fn animate(&mut self, _time: f32) {}

    fn draw(&self, viewer: &dyn Viewer, program: &Program, render_states: RenderStates) {
        let Some(inverse) = self.transformation.invert() else {
            return;
        };
        program.use_uniform_if_required("normalMatrix", inverse.transpose());
        program.use_uniform("viewProjection", viewer.projection() * viewer.view());
        program.use_uniform("modelMatrix", self.transformation);
        program.use_uniform_if_required("flatNormal", self.flat_normal);
        program.use_uniform_if_required("useFlatNormal", i32::from(self.normals.is_none()));
        program.use_vertex_attribute("position", &self.positions);
        if let Some(normals) = &self.normals
            && program.requires_attribute("normal")
        {
            program.use_vertex_attribute("normal", normals);
        }
        if let Some(colors) = &self.colors
            && program.requires_attribute("color")
        {
            program.use_vertex_attribute("color", colors);
        }
        self.indices.draw(program, render_states, viewer);
    }

    fn vertex_shader_source(&self) -> String {
        let colors = if self.colors.is_some() {
            "#define USE_VERTEX_COLORS\n"
        } else {
            ""
        };
        format!("{colors}{VERTEX_SOURCE}")
    }

    fn id(&self) -> GeometryId {
        if self.colors.is_some() {
            SLIM_MESH_COLORED_GEOMETRY_ID
        } else {
            SLIM_MESH_GEOMETRY_ID
        }
    }

    fn render_with_material(
        &self,
        material: &dyn Material,
        viewer: &dyn Viewer,
        lights: &[&dyn Light],
    ) {
        let _ =
            three_d::renderer::render_with_material(&self.context, viewer, &self, material, lights);
    }

    fn render_with_effect(
        &self,
        material: &dyn Effect,
        viewer: &dyn Viewer,
        lights: &[&dyn Light],
        color_texture: Option<ColorTexture>,
        depth_texture: Option<DepthTexture>,
    ) {
        let _ = three_d::renderer::render_with_effect(
            &self.context,
            viewer,
            self,
            material,
            lights,
            color_texture,
            depth_texture,
        );
    }
}
