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

use super::scene::RawBoardMesh;
use super::*;
use boardstudio_board_mesh::flat_normal_bits;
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

enum Vec3Buffer {
    Vec3(VertexBuffer<Vec3>),
    Array(VertexBuffer<[f32; 3]>),
}

impl Vec3Buffer {
    fn use_attribute(&self, program: &Program, name: &str) {
        match self {
            Self::Vec3(buffer) => program.use_vertex_attribute(name, buffer),
            Self::Array(buffer) => program.use_vertex_attribute(name, buffer),
        }
    }
}

struct GpuMeshData {
    context: three_d::core::Context,
    positions: Vec3Buffer,
    /// `None` when every normal equals `flat_normal`.
    normals: Option<Vec3Buffer>,
    flat_normal: Vec3,
    colors: Option<VertexBuffer<[u8; 4]>>,
    indices: TriangleBuffer,
    aabb: AxisAlignedBoundingBox,
}

#[derive(Clone)]
pub(super) struct GpuMesh {
    data: Rc<GpuMeshData>,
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

fn triangle_buffer_from_u32(
    context: &three_d::core::Context,
    indices: &[u32],
    vertices: usize,
) -> TriangleBuffer {
    if vertices < usize::from(u16::MAX) {
        let narrow = indices
            .iter()
            .map(|&index| index as u16)
            .collect::<Vec<_>>();
        TriangleBuffer::IndexedU16(ElementBuffer::new_with_data(context, &narrow))
    } else {
        TriangleBuffer::IndexedU32(ElementBuffer::new_with_data(context, indices))
    }
}

fn triangle_buffer(
    context: &three_d::core::Context,
    mesh: &CpuMesh,
    vertices: usize,
) -> TriangleBuffer {
    match &mesh.indices {
        Indices::U32(indices) => triangle_buffer_from_u32(context, indices, vertices),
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

fn aabb_from_raw_positions(positions: &[[f32; 3]]) -> AxisAlignedBoundingBox {
    if positions.is_empty() {
        return AxisAlignedBoundingBox::EMPTY;
    }
    let mut low = Vec3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
    let mut high = Vec3::new(f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
    for &[x, y, z] in positions {
        low.x = low.x.min(x);
        low.y = low.y.min(y);
        low.z = low.z.min(z);
        high.x = high.x.max(x);
        high.y = high.y.max(y);
        high.z = high.z.max(z);
    }
    AxisAlignedBoundingBox::new_with_positions(&[low, high])
}

impl GpuMesh {
    fn from_data(data: GpuMeshData) -> Self {
        Self {
            data: Rc::new(data),
            transformation: Mat4::identity(),
        }
    }

    pub(super) fn new(context: &three_d::core::Context, mesh: &CpuMesh) -> Self {
        let positions = mesh_positions(mesh);
        let colors = mesh.colors.as_deref();
        let (normals, flat) = split_normals(context, mesh.normals.as_deref());
        let colors = upload_colors(context, colors);
        Self::from_data(GpuMeshData {
            context: context.clone(),
            positions: Vec3Buffer::Vec3(VertexBuffer::new_with_data(context, positions)),
            normals,
            flat_normal: flat,
            colors,
            indices: triangle_buffer(context, mesh, positions.len()),
            aabb: AxisAlignedBoundingBox::new_with_positions(positions),
        })
    }

    pub(super) fn from_raw(context: &three_d::core::Context, raw: &RawBoardMesh) -> Self {
        let (normals, flat_normal) = if let Some(flat) = raw.flat_normal {
            (None, Vec3::from(flat))
        } else if let Some(flat) = flat_normal_bits(&raw.normals) {
            (None, Vec3::from(flat))
        } else if raw.normals.is_empty() {
            (None, Vec3::new(0.0, 0.0, 1.0))
        } else {
            (
                Some(Vec3Buffer::Array(VertexBuffer::new_with_data(
                    context,
                    &raw.normals,
                ))),
                Vec3::new(0.0, 0.0, 1.0),
            )
        };
        let colors = raw
            .colors
            .as_deref()
            .map(|bytes| VertexBuffer::new_with_data(context, bytes));
        let indices = match &raw.indices {
            Some(indices) => triangle_buffer_from_u32(context, indices, raw.positions.len()),
            None => TriangleBuffer::Unindexed {
                number_of_vertices: raw.positions.len() as u32,
            },
        };
        let aabb = match raw.aabb {
            Some([min, max]) => {
                AxisAlignedBoundingBox::new_with_positions(&[Vec3::from(min), Vec3::from(max)])
            }
            None => aabb_from_raw_positions(&raw.positions),
        };
        Self::from_data(GpuMeshData {
            context: context.clone(),
            positions: Vec3Buffer::Array(VertexBuffer::new_with_data(context, &raw.positions)),
            normals,
            flat_normal,
            colors,
            indices,
            aabb,
        })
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
        Self::from_data(GpuMeshData {
            context: context.clone(),
            positions: Vec3Buffer::Vec3(VertexBuffer::new_with_data(context, positions)),
            normals,
            flat_normal: flat,
            colors,
            indices: triangle_buffer_from_u32(context, indices, positions.len()),
            aabb,
        })
    }

    pub(super) fn from_template(
        context: &three_d::core::Context,
        positions: &[Vec3],
        normals: Option<&[Vec3]>,
        colors: Option<&[Srgba]>,
        aabb: AxisAlignedBoundingBox,
    ) -> Self {
        let (normals, flat) = split_normals(context, normals);
        let colors = upload_colors(context, colors);
        Self::from_data(GpuMeshData {
            context: context.clone(),
            positions: Vec3Buffer::Vec3(VertexBuffer::new_with_data(context, positions)),
            normals,
            flat_normal: flat,
            colors,
            indices: TriangleBuffer::Unindexed {
                number_of_vertices: positions.len() as u32,
            },
            aabb,
        })
    }

    pub(super) fn set_indices(&mut self, indices: &[u32]) {
        let Some(data) = Rc::get_mut(&mut self.data) else {
            return;
        };
        match &mut data.indices {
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
        if let Some(data) = Rc::get_mut(&mut self.data) {
            data.aabb = aabb;
        }
    }

    pub(super) fn has_colors(&self) -> bool {
        self.data.colors.is_some()
    }

    pub(super) fn transformation(&self) -> Mat4 {
        self.transformation
    }

    pub(super) fn set_transformation(&mut self, transformation: Mat4) {
        self.transformation = transformation;
    }

    #[cfg(test)]
    pub(super) fn shares_gpu_data_with(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.data, &other.data)
    }
}

fn split_normals(
    context: &three_d::core::Context,
    normals: Option<&[Vec3]>,
) -> (Option<Vec3Buffer>, Vec3) {
    match normals {
        Some(normals) => match flat_normal(normals) {
            Some(flat) => (None, flat),
            None => (
                Some(Vec3Buffer::Vec3(VertexBuffer::new_with_data(
                    context, normals,
                ))),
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
        self.data.aabb.transformed(self.transformation)
    }

    fn animate(&mut self, _time: f32) {}

    fn draw(&self, viewer: &dyn Viewer, program: &Program, render_states: RenderStates) {
        let Some(inverse) = self.transformation.invert() else {
            return;
        };
        program.use_uniform_if_required("normalMatrix", inverse.transpose());
        program.use_uniform("viewProjection", viewer.projection() * viewer.view());
        program.use_uniform("modelMatrix", self.transformation);
        program.use_uniform_if_required("flatNormal", self.data.flat_normal);
        program.use_uniform_if_required("useFlatNormal", i32::from(self.data.normals.is_none()));
        self.data.positions.use_attribute(program, "position");
        if let Some(normals) = &self.data.normals
            && program.requires_attribute("normal")
        {
            normals.use_attribute(program, "normal");
        }
        if let Some(colors) = &self.data.colors
            && program.requires_attribute("color")
        {
            program.use_vertex_attribute("color", colors);
        }
        self.data.indices.draw(program, render_states, viewer);
    }

    fn vertex_shader_source(&self) -> String {
        let colors = if self.data.colors.is_some() {
            "#define USE_VERTEX_COLORS\n"
        } else {
            ""
        };
        format!("{colors}{VERTEX_SOURCE}")
    }

    fn id(&self) -> GeometryId {
        if self.data.colors.is_some() {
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
        let _ = three_d::renderer::render_with_material(
            &self.data.context,
            viewer,
            &self,
            material,
            lights,
        );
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
            &self.data.context,
            viewer,
            self,
            material,
            lights,
            color_texture,
            depth_texture,
        );
    }
}
