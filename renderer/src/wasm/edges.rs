//! Instanced feature-edge geometry: one instance per segment (two `vec3`
//! endpoints, 24 bytes) expanded in the vertex shader to two crossed quads
//! (8 vertices, 12 indices per segment, the layout the CPU edge ribbon used),
//! so nothing is built, hashed or uploaded per segment beyond its endpoints.

use super::*;
use three_d::{ElementBuffer, InstanceBuffer};

/// Half-width of each edge quad in board millimetres.
const EDGE_HALF_WIDTH: f32 = 0.075;
/// Padding that covers both quads' corner offsets around a segment's AABB.
const EDGE_AABB_PAD: f32 = EDGE_HALF_WIDTH * std::f32::consts::SQRT_2;

const EDGE_VERTEX_SHADER: &str = "
uniform mat4 viewProjection;
uniform mat4 modelMatrix;
uniform mat4 normalMatrix;
in float corner;
in vec3 seg_a;
in vec3 seg_b;
out vec3 pos;
out vec3 nor;
out vec4 col;
flat out int instance_id;

vec3 unit(vec3 v) {
    float len = length(v);
    return len == 0.0 ? vec3(0.0) : v / len;
}

// Two quads at +-delta around the segment, with `perpendicular` and `other`
// crossed so the line reads from any angle. Quad corners: a-d, b-d, b+d, a+d.
void main() {
    vec3 dir = unit(seg_b - seg_a);
    vec3 axis = abs(dir.z) < 0.9 ? vec3(0.0, 0.0, 1.0) : vec3(0.0, 1.0, 0.0);
    vec3 perpendicular = unit(cross(dir, axis)) * EDGE_HALF_WIDTH;
    vec3 other = unit(cross(dir, perpendicular)) * EDGE_HALF_WIDTH;
    int c = int(corner);
    int k = c & 3;
    vec3 delta = c < 4 ? perpendicular : other;
    vec3 base = (k == 0 || k == 3) ? seg_a : seg_b;
    vec3 local = base + delta * (k < 2 ? -1.0 : 1.0);
    vec4 worldPosition = modelMatrix * vec4(local, 1.0);
    gl_Position = viewProjection * worldPosition;
    pos = worldPosition.xyz / worldPosition.w;
    nor = unit(mat3(normalMatrix) * unit(cross(dir, delta)));
    col = vec4(1.0);
    instance_id = gl_InstanceID;
}
";

/// Per-corner template and indices shared by every edge object of a renderer.
pub(super) struct EdgeTemplate {
    corners: VertexBuffer<f32>,
    indices: ElementBuffer<u8>,
}

impl EdgeTemplate {
    pub(super) fn new(context: &three_d::core::Context) -> Self {
        Self {
            corners: VertexBuffer::new_with_data(
                context,
                &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0],
            ),
            indices: ElementBuffer::new_with_data(context, &[0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7]),
        }
    }
}

struct EdgeInstancesData {
    context: three_d::core::Context,
    template: Rc<EdgeTemplate>,
    start: InstanceBuffer<[f32; 3]>,
    end: InstanceBuffer<[f32; 3]>,
    count: u32,
    aabb: AxisAlignedBoundingBox,
}

#[derive(Clone)]
pub(super) struct EdgeInstances {
    data: Rc<EdgeInstancesData>,
    transformation: Mat4,
}

impl EdgeInstances {
    pub(super) fn from_split(
        context: &three_d::core::Context,
        template: &Rc<EdgeTemplate>,
        starts: &[[f32; 3]],
        ends: &[[f32; 3]],
        known_aabb: Option<(Vec3, Vec3)>,
    ) -> Self {
        debug_assert_eq!(starts.len(), ends.len());
        let count = starts.len().min(ends.len());
        let aabb = if count == 0 {
            AxisAlignedBoundingBox::EMPTY
        } else if let Some((low, high)) = known_aabb {
            let pad = Vec3::new(EDGE_AABB_PAD, EDGE_AABB_PAD, EDGE_AABB_PAD);
            AxisAlignedBoundingBox::new_with_positions(&[low - pad, high + pad])
        } else {
            let (low, high) = bounds_of(
                starts[..count]
                    .iter()
                    .chain(&ends[..count])
                    .copied()
                    .map(Vec3::from),
            );
            let pad = Vec3::new(EDGE_AABB_PAD, EDGE_AABB_PAD, EDGE_AABB_PAD);
            AxisAlignedBoundingBox::new_with_positions(&[low - pad, high + pad])
        };
        Self {
            data: Rc::new(EdgeInstancesData {
                context: context.clone(),
                template: template.clone(),
                start: InstanceBuffer::new_with_data(context, &starts[..count]),
                end: InstanceBuffer::new_with_data(context, &ends[..count]),
                count: count as u32,
                aabb,
            }),
            transformation: Mat4::identity(),
        }
    }

    pub(super) fn new(
        context: &three_d::core::Context,
        template: &Rc<EdgeTemplate>,
        segments: &[[[f32; 3]; 2]],
        known_aabb: Option<(Vec3, Vec3)>,
    ) -> Self {
        let mut start = Vec::with_capacity(segments.len());
        let mut end = Vec::with_capacity(segments.len());
        for &[a, b] in segments {
            start.push(a);
            end.push(b);
        }
        Self::from_split(context, template, &start, &end, known_aabb)
    }

    #[cfg(test)]
    pub(super) fn transformation(&self) -> Mat4 {
        self.transformation
    }

    #[cfg(test)]
    pub(super) fn shares_gpu_data_with(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.data, &other.data)
    }

    pub(super) fn set_transformation(&mut self, transformation: Mat4) {
        self.transformation = transformation;
    }

    pub(super) fn update_segments(&mut self, segments: &[[[f32; 3]; 2]]) {
        let Some(data) = Rc::get_mut(&mut self.data) else {
            let rebuilt = Self::new(&self.data.context, &self.data.template, segments, None);
            self.data = rebuilt.data;
            return;
        };
        let mut start = Vec::with_capacity(segments.len());
        let mut end = Vec::with_capacity(segments.len());
        let mut low = Vec3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
        let mut high = -low;
        for &[a, b] in segments {
            for point in [a, b] {
                low.x = low.x.min(point[0]);
                low.y = low.y.min(point[1]);
                low.z = low.z.min(point[2]);
                high.x = high.x.max(point[0]);
                high.y = high.y.max(point[1]);
                high.z = high.z.max(point[2]);
            }
            start.push(a);
            end.push(b);
        }
        let pad = Vec3::new(EDGE_AABB_PAD, EDGE_AABB_PAD, EDGE_AABB_PAD);
        data.start.fill(&start);
        data.end.fill(&end);
        data.count = segments.len() as u32;
        data.aabb = if segments.is_empty() {
            AxisAlignedBoundingBox::EMPTY
        } else {
            AxisAlignedBoundingBox::new_with_positions(&[low - pad, high + pad])
        };
    }
}

impl<'a> IntoIterator for &'a EdgeInstances {
    type Item = &'a dyn Geometry;
    type IntoIter = std::iter::Once<&'a dyn Geometry>;

    fn into_iter(self) -> Self::IntoIter {
        std::iter::once(self)
    }
}

impl Geometry for EdgeInstances {
    fn aabb(&self) -> AxisAlignedBoundingBox {
        self.data.aabb.transformed(self.transformation)
    }

    fn animate(&mut self, _time: f32) {}

    fn draw(&self, viewer: &dyn Viewer, program: &Program, render_states: RenderStates) {
        if self.data.count == 0 {
            return;
        }
        let Some(inverse) = self.transformation.invert() else {
            return;
        };
        program.use_uniform_if_required("normalMatrix", inverse.transpose());
        program.use_uniform("viewProjection", viewer.projection() * viewer.view());
        program.use_uniform("modelMatrix", self.transformation);
        program.use_vertex_attribute("corner", &self.data.template.corners);
        program.use_instance_attribute("seg_a", &self.data.start);
        program.use_instance_attribute("seg_b", &self.data.end);
        program.draw_elements_instanced(
            render_states,
            viewer.viewport(),
            &self.data.template.indices,
            self.data.count,
        );
    }

    fn vertex_shader_source(&self) -> String {
        // `{:?}` keeps the decimal point GLSL needs for a float literal.
        format!("const float EDGE_HALF_WIDTH = {EDGE_HALF_WIDTH:?};\n{EDGE_VERTEX_SHADER}")
    }

    fn id(&self) -> GeometryId {
        EDGE_INSTANCES_GEOMETRY_ID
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
