use super::*;

/// Analytic feature-edge segments, shared across canvases and expanded to
/// quads on the GPU (`EdgeInstances`).
#[derive(Clone)]
pub(super) struct BoardEdges {
    pub(super) starts: Rc<[[f32; 3]]>,
    pub(super) ends: Rc<[[f32; 3]]>,
    /// Explicit endpoint AABB when edges come from external `BodyInput` buffers
    /// (which may extend past the mesh vertices). `None` for board-body edges
    /// derived strictly from board contours enclosed by `item.local_aabb`.
    pub(super) bounds: Option<(Vec3, Vec3)>,
}

impl BoardEdges {
    pub(super) fn from_split(starts: Vec<[f32; 3]>, ends: Vec<[f32; 3]>) -> Self {
        Self {
            starts: Rc::from(starts),
            ends: Rc::from(ends),
            bounds: None,
        }
    }

    pub(super) fn from_flat_with_bounds(
        starts: Vec<f32>,
        ends: Vec<f32>,
        bounds: Option<(Vec3, Vec3)>,
    ) -> Self {
        let to_points = |flat: Vec<f32>| -> Rc<[[f32; 3]]> {
            flat.as_chunks::<3>().0.iter().copied().collect()
        };
        Self {
            starts: to_points(starts),
            ends: to_points(ends),
            bounds,
        }
    }

    pub(super) fn same_bits(&self, other: &Self) -> bool {
        let same_slice = |a: &Rc<[[f32; 3]]>, b: &Rc<[[f32; 3]]>| {
            Rc::ptr_eq(a, b)
                || (a.len() == b.len()
                    && a.iter().zip(b.iter()).all(|(lhs, rhs)| {
                        lhs[0].to_bits() == rhs[0].to_bits()
                            && lhs[1].to_bits() == rhs[1].to_bits()
                            && lhs[2].to_bits() == rhs[2].to_bits()
                    }))
        };
        same_slice(&self.starts, &other.starts) && same_slice(&self.ends, &other.ends)
    }
}

pub(super) fn same_precomputed_edges(a: &Option<BoardEdges>, b: &Option<BoardEdges>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a.same_bits(b),
        _ => false,
    }
}

#[derive(Default)]
pub(super) struct TemplateGpuCache {
    local_bounds: std::cell::OnceCell<(Option<(Vec3, Vec3)>, bool)>,
    local_triangles: std::cell::OnceCell<Rc<[[Vec3; 3]]>>,
    gpu_mesh: std::cell::OnceCell<GpuMesh>,
    gpu_edges: std::cell::OnceCell<Option<EdgeInstances>>,
    gpu_lines: std::cell::OnceCell<Option<WorldLines>>,
}

/// Deduplicated local-space mesh template shared across placed instances.
pub(super) struct SceneMeshTemplate {
    pub(super) geometry_hash: u64,
    pub(super) attributes_hash: u64,
    pub(super) positions: Vec<Vec3>,
    pub(super) normals: Vec<Vec3>,
    pub(super) colors: Option<Vec<Srgba>>,
    pub(super) lines: Vec<Vec3>,
    pub(super) has_explicit_normals: bool,
    pub(super) finite_vertices: bool,
    pub(super) local_edges: std::cell::OnceCell<Vec<[[f32; 3]; 2]>>,
    pub(super) gpu_cache: TemplateGpuCache,
}

impl SceneMeshTemplate {
    pub(super) fn local_edges(&self) -> &[[[f32; 3]; 2]] {
        self.local_edges.get_or_init(|| {
            let iter = self
                .positions
                .as_chunks::<3>()
                .0
                .iter()
                .map(|tri| tri.map(|p| [p.x, p.y, p.z]));
            feature_edges_from_triangles(iter, self.positions.len() / 3)
        })
    }

    pub(super) fn local_bounds(&self) -> (Option<(Vec3, Vec3)>, bool) {
        *self.gpu_cache.local_bounds.get_or_init(|| {
            let mut finite = self.finite_vertices;
            let (low, high) = if self.finite_vertices {
                bounds_of(self.positions.iter().chain(&self.lines).copied())
            } else {
                bounds_of(
                    self.positions
                        .iter()
                        .chain(&self.lines)
                        .copied()
                        .inspect(|p| {
                            finite &= p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
                        }),
                )
            };
            (low.x.is_finite().then_some((low, high)), finite)
        })
    }

    pub(super) fn triangles_rc(&self) -> &Rc<[[Vec3; 3]]> {
        self.gpu_cache
            .local_triangles
            .get_or_init(|| Rc::from(self.positions.as_chunks::<3>().0))
    }

    pub(super) fn gpu_mesh(
        &self,
        context: &three_d::core::Context,
        aabb: AxisAlignedBoundingBox,
    ) -> &GpuMesh {
        self.gpu_cache.gpu_mesh.get_or_init(|| {
            GpuMesh::from_template(
                context,
                &self.positions,
                (!self.normals.is_empty()).then_some(self.normals.as_slice()),
                self.colors.as_deref(),
                aabb,
            )
        })
    }

    pub(super) fn gpu_edges(
        &self,
        context: &three_d::core::Context,
        template: &Rc<EdgeTemplate>,
        local_aabb: Option<(Vec3, Vec3)>,
    ) -> Option<EdgeInstances> {
        self.gpu_cache
            .gpu_edges
            .get_or_init(|| {
                let segments = self.local_edges();
                if segments.is_empty() {
                    return None;
                }
                Some(EdgeInstances::new(context, template, segments, local_aabb))
            })
            .clone()
    }

    pub(super) fn gpu_lines(
        &self,
        context: &three_d::core::Context,
        gl: &WebGl2RenderingContext,
        vertex_shader: &str,
    ) -> Option<WorldLines> {
        self.gpu_cache
            .gpu_lines
            .get_or_init(|| {
                if self.lines.is_empty() {
                    return None;
                }
                let normals = vec![Vec3::new(0.0, 0.0, 1.0); self.lines.len()];
                Some(WorldLines {
                    context: context.clone(),
                    gl: gl.clone(),
                    positions: Rc::new(VertexBuffer::new_with_data(context, &self.lines)),
                    normals: Rc::new(VertexBuffer::new_with_data(context, &normals)),
                    vertex_count: self.lines.len() as u32,
                    aabb: AxisAlignedBoundingBox::new_with_positions(&self.lines),
                    transformation: Mat4::identity(),
                    vertex_shader: vertex_shader.to_owned(),
                })
            })
            .clone()
    }
}

#[derive(Clone)]
pub(super) struct TemplateInstance {
    pub(super) template: Rc<SceneMeshTemplate>,
    pub(super) transform: Mat4,
    pub(super) transform_bits: [[u32; 4]; 4],
    pub(super) has_instance_lines: bool,
}

#[derive(Clone)]
pub(super) struct SceneObject {
    pub(super) id: String,
    pub(super) groups: Vec<String>,
    pub(super) body: Option<BodyPlacement>,
    pub(super) explode: f32,
    pub(super) base_transform: Mat4,
    /// Placed by the accepted board's `pcb_transform` (board, print layers,
    /// selection stroke, models, module bodies); `pcbZShift` moves these.
    pub(super) pcb_placed: bool,
    pub(super) mesh: Rc<CpuMesh>,
    pub(super) raw_mesh: Option<Rc<RawBoardMesh>>,
    pub(super) template: Option<TemplateInstance>,
    pub(super) color: Srgba,
    pub(super) roughness: f32,
    pub(super) metallic: f32,
    pub(super) lines: Vec<Vec3>,
    /// Forwarded `MeshInput.geometryHash`, skipping per-float re-hashing.
    pub(super) geometry_hash: Option<u64>,
    /// Fingerprint of the immutable mesh and material in the board cache.
    pub(super) cached_fingerprint: Option<MeshFingerprint>,
    pub(super) model: Option<ModelPlacement>,
    pub(super) retain_model: bool,
    /// Analytic feature-edge segments (e.g. extruded board body), cached
    /// across canvases so `ensure_edges` only uploads the instances without
    /// triangle-hash extraction.
    pub(super) precomputed_edges: Option<BoardEdges>,
    /// Flat top/bottom cap metadata for single-pass contact shadow rasterization.
    pub(super) shadow_caps: Option<BoardShadowCaps>,
}

impl SceneObject {
    pub(super) fn vertex_count(&self) -> usize {
        if let Some(raw) = &self.raw_mesh {
            return raw.positions.len();
        }
        match &self.template {
            Some(tpl) => tpl.template.positions.len(),
            None => mesh_positions(&self.mesh).len(),
        }
    }

    pub(super) fn line_count(&self) -> usize {
        match &self.template {
            Some(tpl) if !tpl.has_instance_lines => tpl.template.lines.len(),
            _ => self.lines.len(),
        }
    }

    pub(super) fn has_vertex_colors(&self) -> bool {
        if let Some(raw) = &self.raw_mesh {
            return raw.colors.is_some();
        }
        match &self.template {
            Some(tpl) => tpl.template.colors.is_some(),
            None => self.mesh.colors.is_some(),
        }
    }
}

#[derive(Clone)]
pub(super) struct WorldLines {
    pub(super) context: three_d::core::Context,
    pub(super) gl: WebGl2RenderingContext,
    pub(super) positions: Rc<VertexBuffer<Vec3>>,
    pub(super) normals: Rc<VertexBuffer<Vec3>>,
    pub(super) vertex_count: u32,
    pub(super) aabb: AxisAlignedBoundingBox,
    pub(super) transformation: Mat4,
    pub(super) vertex_shader: String,
}

impl WorldLines {
    pub(super) fn update_points(&mut self, points: &[Vec3], aabb: AxisAlignedBoundingBox) {
        if let Some(positions) = Rc::get_mut(&mut self.positions) {
            positions.fill(points);
        } else {
            self.positions = Rc::new(VertexBuffer::new_with_data(&self.context, points));
        }
        self.vertex_count = points.len() as u32;
        self.aabb = aabb;
    }
}

impl<'a> IntoIterator for &'a WorldLines {
    type Item = &'a dyn Geometry;
    type IntoIter = std::iter::Once<&'a dyn Geometry>;

    fn into_iter(self) -> Self::IntoIter {
        std::iter::once(self)
    }
}

impl Geometry for WorldLines {
    fn aabb(&self) -> AxisAlignedBoundingBox {
        self.aabb.transformed(self.transformation)
    }

    fn animate(&mut self, _time: f32) {}

    fn draw(&self, viewer: &dyn Viewer, program: &Program, render_states: RenderStates) {
        if self.vertex_count == 0 {
            return;
        }
        program.use_uniform_if_required("normalMatrix", Mat4::identity());
        program.use_uniform("viewProjection", viewer.projection() * viewer.view());
        program.use_uniform("modelMatrix", self.transformation);
        program.use_vertex_attribute("position", &self.positions);
        if program.requires_attribute("normal") {
            program.use_vertex_attribute("normal", &self.normals);
        }
        program.draw_with(render_states, viewer.viewport(), || {
            self.gl
                .draw_arrays(WebGl2RenderingContext::LINES, 0, self.vertex_count as i32);
        });
    }

    fn vertex_shader_source(&self) -> String {
        self.vertex_shader.clone()
    }

    fn id(&self) -> GeometryId {
        WORLD_LINES_GEOMETRY_ID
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

pub(super) struct RenderObject {
    pub(super) id: String,
    pub(super) groups: Vec<String>,
    pub(super) body: Option<BodyPlacement>,
    pub(super) explode: f32,
    pub(super) fingerprint: MeshFingerprint,
    pub(super) model: Option<ModelPlacement>,
    pub(super) visible: bool,
    pub(super) triangles: RenderTriangles,
    /// Lazily built 64-triangle AABB chunks for objects over 500 triangles.
    pub(super) pick_chunks: std::cell::OnceCell<Vec<PickChunk>>,
    pub(super) shadow_footprint: std::cell::RefCell<Option<crate::contact_shadow::ShadowFootprint>>,
    pub(super) shadow_caps: Option<BoardShadowCaps>,
    pub(super) local_aabb: Option<(Vec3, Vec3)>,
    pub(super) finite_shadow_vertices: bool,
    pub(super) lines: Option<Gm<WorldLines, SectionMaterial>>,
    pub(super) edges: Option<Gm<EdgeInstances, SectionMaterial>>,
    pub(super) edges_pending: bool,
    pub(super) precomputed_edges: Option<BoardEdges>,
    pub(super) object: Gm<GpuMesh, SectionMaterial>,
    /// Accepted board/object placement kept off the vertex buffer so Z-shifts
    /// and board-local mesh caches stay invariant to placement changes.
    pub(super) base_transform: Mat4,
    /// Shared-template local placement when `object`/`edges`/`triangles` remain
    /// in template-local coordinates rather than baking `inst.transform`.
    pub(super) template_transform: Mat4,
    pub(super) shared_template: Option<Rc<SceneMeshTemplate>>,
    pub(super) pcb_placed: bool,
    /// Local pose, kept separate from exploded/state transforms so retained
    /// interactive objects can move without rebuilding their mesh.
    pub(super) pose: Mat4,
    pub(super) handle_length: Option<f32>,
    pub(super) base_color: Srgba,
    /// Accepted scene draw/pick order for deterministic equal-depth pick ties
    /// across standalone objects, batch members, and live-preview overrides.
    pub(super) scene_order: usize,
}

impl RenderObject {
    /// Combined unexploded world transform: live pose over accepted base and
    /// unmaterialized template transforms.
    #[inline]
    pub(super) fn world_transform(&self) -> Mat4 {
        self.pose * self.base_transform * self.template_transform
    }

    pub(super) fn raw_triangle_count(&self) -> usize {
        match &self.triangles {
            RenderTriangles::Ready(triangles) => triangles.len(),
            RenderTriangles::PickOnly(mesh, cell) => match cell.get() {
                Some(triangles) => triangles.len(),
                None => mesh.triangle_count(),
            },
        }
    }

    pub(super) fn has_triangles(&self) -> bool {
        self.raw_triangle_count() > 0
    }

    pub(super) fn shadow_triangle_count_hint(&self) -> usize {
        if let Some(caps) = self.shadow_caps {
            return (caps.cap_indices / 3) * 2;
        }
        self.raw_triangle_count()
    }

    pub(super) fn triangles(&self) -> &[[Vec3; 3]] {
        match &self.triangles {
            RenderTriangles::Ready(triangles) => triangles,
            RenderTriangles::PickOnly(mesh, triangles) => {
                triangles.get_or_init(|| mesh.triangles())
            }
        }
    }
}

#[derive(Clone)]
pub(super) enum PickMesh {
    Cpu(Rc<CpuMesh>),
    Raw(Rc<RawBoardMesh>),
}

impl PickMesh {
    pub(super) fn triangle_count(&self) -> usize {
        match self {
            Self::Cpu(mesh) => mesh_triangle_count(mesh),
            Self::Raw(raw) => raw
                .indices
                .as_ref()
                .map_or(raw.positions.len() / 3, |indices| indices.len() / 3),
        }
    }

    pub(super) fn triangles(&self) -> Vec<[Vec3; 3]> {
        match self {
            Self::Cpu(mesh) => mesh_triangles(mesh),
            Self::Raw(raw) => raw_mesh_triangles(raw),
        }
    }

    pub(super) fn for_each_triangle(&self, visit: impl FnMut([Vec3; 3])) {
        match self {
            Self::Cpu(mesh) => for_each_cpu_mesh_triangle(mesh, visit),
            Self::Raw(raw) => for_each_raw_triangle(&raw.positions, raw.indices.as_deref(), visit),
        }
    }
}

pub(super) enum RenderTriangles {
    Ready(Rc<[[Vec3; 3]]>),
    /// Print layers never cast shadows or draw feature edges. Expand their
    /// indexed triangles only if a pick ray enters their bounds.
    PickOnly(PickMesh, std::cell::OnceCell<Vec<[Vec3; 3]>>),
}

pub(super) struct SectionMaterial {
    pub(super) physical: PhysicalMaterial,
    pub(super) section: Option<Vec4>,
    pub(super) depth_only: bool,
}

// Keep the transparent canvas and the supersample target premultiplied.
pub(super) const SOURCE_OVER_BLEND: Blend = Blend::Enabled {
    rgb_equation: BlendEquationType::Add,
    alpha_equation: BlendEquationType::Add,
    source_rgb_multiplier: BlendMultiplierType::SrcAlpha,
    source_alpha_multiplier: BlendMultiplierType::One,
    destination_rgb_multiplier: BlendMultiplierType::OneMinusSrcAlpha,
    destination_alpha_multiplier: BlendMultiplierType::OneMinusSrcAlpha,
};

impl Material for SectionMaterial {
    fn fragment_shader_source(&self, lights: &[&dyn three_d::Light]) -> String {
        self.physical
            .fragment_shader_source(lights)
            .replace(
                "in vec3 pos;",
                "in vec3 pos;\nuniform vec4 sectionPlane;\nuniform int sectionEnabled;",
            )
            .replace(
                "void main()\n{",
                "void main()\n{\n    if (sectionEnabled == 1 && dot(pos, sectionPlane.xyz) > sectionPlane.w) discard;",
            )
    }

    fn id(&self) -> EffectMaterialId {
        EffectMaterialId::PhysicalMaterialBase
    }

    fn use_uniforms(&self, program: &Program, viewer: &dyn Viewer, lights: &[&dyn three_d::Light]) {
        self.physical.use_uniforms(program, viewer, lights);
        program.use_uniform(
            "sectionPlane",
            self.section.unwrap_or(Vec4::new(0., 0., 0., 0.)),
        );
        program.use_uniform("sectionEnabled", i32::from(self.section.is_some()));
    }

    fn render_states(&self) -> RenderStates {
        let mut states = self.physical.render_states();
        if self.physical.material_type() == MaterialType::Transparent {
            states.blend = SOURCE_OVER_BLEND;
        }
        if self.depth_only {
            states.write_mask = three_d::WriteMask::DEPTH;
        }
        states
    }
    fn material_type(&self) -> MaterialType {
        self.physical.material_type()
    }
}

#[derive(Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct DisplayState {
    pub(super) explode_amount: Option<f32>,
    pub(super) section_plane: String,
    pub(super) section_position: f32,
    /// Optional exact world-Z slice plane (mm) used for `"XY"` layer-aligned
    /// placement slicing, bypassing percentage interpolation over scene bounds.
    pub(super) section_z_mm: Option<f32>,
    pub(super) show_section_plane: bool,
    pub(super) show_hidden: bool,
    pub(super) colors: std::collections::HashMap<String, String>,
    pub(super) hidden: Vec<String>,
    pub(super) selected_layer: String,
    /// Transient viewer selection (part / `keycap:{part}` / model ids). Kept apart
    /// from the user-saved `colors` so highlighting never leaks into `CaseDisplay`.
    pub(super) selected_ids: Vec<String>,
    pub(super) view: String,
    pub(super) mode: String,
    pub(super) theme: String,
    /// Render shell, PCB, plate, and switches translucently while keeping
    /// controllers, connectors, ports, and handles opaque and legible.
    pub(super) translucent_assembly: bool,
    /// Soften/desaturate non-selected scene objects so the active placement part
    /// and its live proxies stand out clearly without losing cavity geometry.
    pub(super) dim_non_selected: bool,
    /// When `Some(false)`, hide companion half objects in a two-half scene.
    pub(super) show_companion_half: Option<bool>,
    /// Transiently force controllers/connectors/ports visible without altering `hidden`.
    pub(super) force_show_hardware: bool,
}

impl DisplayState {
    pub(super) fn exact_section_z_mm(&self) -> Option<f32> {
        self.section_z_mm
            .filter(|z| self.section_plane == "XY" && z.is_finite())
    }

    // Placement handles sit above the part they manipulate. Keep them visible
    // and pickable through its exact layer cut, but respect manual sections.
    pub(super) fn handle_clip(&self, clip: Option<Vec4>) -> Option<Vec4> {
        clip.filter(|_| self.exact_section_z_mm().is_none())
    }

    pub(super) fn is_translucent_assembly(&self) -> bool {
        self.translucent_assembly || self.mode == "translucent"
    }

    pub(super) fn companion_half_visible(&self) -> bool {
        self.show_companion_half.unwrap_or(true)
    }

    /// True when `next` differs only in tint/selection/theme fields that cannot
    /// move, hide or re-pose shadow casters, so shadow rasterization keeps its
    /// cached uploads while colours and edges still refresh.
    pub(super) fn shadow_set_unchanged(&self, next: &Self) -> bool {
        self.view == next.view
            && self.hidden == next.hidden
            && self.show_hidden == next.show_hidden
            && self.explode_amount == next.explode_amount
            && self.mode == next.mode
            && self.section_plane == next.section_plane
            && self.section_position == next.section_position
            && self.section_z_mm == next.section_z_mm
            && self.show_section_plane == next.show_section_plane
            && self.selected_layer == next.selected_layer
            && self.translucent_assembly == next.translucent_assembly
            && self.show_companion_half == next.show_companion_half
            && self.force_show_hardware == next.force_show_hardware
    }
}

#[derive(PartialEq, Eq, Hash, Clone, Copy)]
pub(super) struct MeshFingerprint {
    pub(super) geometry: u64,
    pub(super) attributes: u64,
    pub(super) material: [u32; 3],
}

impl MeshFingerprint {
    pub(super) fn same_upload(self, other: Self) -> bool {
        self.geometry == other.geometry && self.attributes == other.attributes
    }
}

// Renderer-built meshes use F32 positions and U32 indices, or no index
// buffer for triangle soups. Keep this convention at construction.
pub(super) fn mesh_positions(mesh: &CpuMesh) -> &[Vec3] {
    let Positions::F32(positions) = &mesh.positions else {
        unreachable!("scene mesh positions are F32");
    };
    positions
}

pub(super) fn mesh_triangle_count(mesh: &CpuMesh) -> usize {
    match &mesh.indices {
        Indices::None => mesh_positions(mesh).len() / 3,
        Indices::U8(indices) => indices.len() / 3,
        Indices::U16(indices) => indices.len() / 3,
        Indices::U32(indices) => indices.len() / 3,
    }
}

pub(super) fn mesh_triangles(mesh: &CpuMesh) -> Vec<[Vec3; 3]> {
    let mut triangles = Vec::with_capacity(mesh_triangle_count(mesh));
    for_each_cpu_mesh_triangle(mesh, |triangle| triangles.push(triangle));
    triangles
}

pub(super) fn raw_mesh_triangles(raw: &RawBoardMesh) -> Vec<[Vec3; 3]> {
    let count = raw
        .indices
        .as_ref()
        .map_or(raw.positions.len() / 3, |indices| indices.len() / 3);
    let mut triangles = Vec::with_capacity(count);
    for_each_raw_triangle(&raw.positions, raw.indices.as_deref(), |triangle| {
        triangles.push(triangle)
    });
    triangles
}

/// Whether a triangle projects to exactly zero XY area because two vertices
/// share an XY position (vertical wall quads).
#[cfg(test)]
pub(super) fn is_wall_triangle([a, b, c]: &[Vec3; 3]) -> bool {
    let same_xy = |p: &Vec3, q: &Vec3| p.x == q.x && p.y == q.y;
    same_xy(a, b) || same_xy(b, c) || same_xy(a, c)
}

/// `mesh_triangles` minus wall triangles.
#[cfg(test)]
pub(super) fn mesh_triangles_without_walls(mesh: &CpuMesh) -> Vec<[Vec3; 3]> {
    let mut kept = Vec::new();
    for_each_cpu_mesh_triangle(mesh, |triangle| {
        if !is_wall_triangle(&triangle) {
            kept.push(triangle);
        }
    });
    kept
}

pub(super) fn mesh_fingerprint(object: &SceneObject) -> MeshFingerprint {
    if let Some(fingerprint) = object.cached_fingerprint {
        return fingerprint;
    }
    let (geometry, attributes) = if let Some(tpl) = &object.template {
        let mut geom_hash = std::collections::hash_map::DefaultHasher::new();
        tpl.template.geometry_hash.hash(&mut geom_hash);
        tpl.transform_bits.hash(&mut geom_hash);
        let mut attr_hash = std::collections::hash_map::DefaultHasher::new();
        tpl.template.attributes_hash.hash(&mut attr_hash);
        tpl.transform_bits.hash(&mut attr_hash);
        if tpl.has_instance_lines {
            true.hash(&mut attr_hash);
            hash_vectors(&mut attr_hash, &object.lines);
        } else {
            false.hash(&mut attr_hash);
        }
        (geom_hash.finish(), attr_hash.finish())
    } else {
        let geometry = object.geometry_hash.unwrap_or_else(|| {
            let mut hash = std::collections::hash_map::DefaultHasher::new();
            hash_vectors(&mut hash, mesh_positions(&object.mesh));
            if let Indices::U32(indices) = &object.mesh.indices {
                indices.hash(&mut hash);
            }
            hash.finish()
        });
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        hash_vectors(
            &mut hash,
            object.mesh.normals.as_deref().unwrap_or_default(),
        );
        hash_vectors(&mut hash, &object.lines);
        object.mesh.colors.is_some().hash(&mut hash);
        if let Some(colors) = &object.mesh.colors {
            for c in colors {
                hash.write(&[c.r, c.g, c.b, c.a]);
            }
        }
        (geometry, hash.finish())
    };
    let c = object.color;
    MeshFingerprint {
        geometry,
        attributes,
        material: [
            u32::from_le_bytes([c.r, c.g, c.b, c.a]),
            object.roughness.to_bits(),
            object.metallic.to_bits(),
        ],
    }
}

pub(super) fn hash_vectors(hash: &mut impl Hasher, points: &[Vec3]) {
    points.len().hash(hash);
    for p in points {
        // Group each XY pair into one hash write; length is recorded once.
        hash.write_u64(u64::from(p.x.to_bits()) | (u64::from(p.y.to_bits()) << 32));
        hash.write_u32(p.z.to_bits());
    }
}

pub(super) fn edge_segments_from_triangles(triangles: &[[Vec3; 3]]) -> Vec<[[f32; 3]; 2]> {
    let iter = triangles.iter().map(|tri| tri.map(|p| [p.x, p.y, p.z]));
    feature_edges_from_triangles(iter, triangles.len())
}

/// Z lift of one object in the exploded view; assembled views stay at zero.
pub(super) fn exploded_view_offset(view: &str, explode: f32, amount: Option<f32>) -> f32 {
    if view == "exploded" {
        explode * amount.unwrap_or(1.)
    } else {
        0.
    }
}

pub(super) fn hex_rgb(value: &str) -> Option<[u8; 3]> {
    if value.len() != 7 || !value.starts_with('#') {
        return None;
    }
    let rgb = u32::from_str_radix(&value[1..], 16).ok()?;
    Some([(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8])
}

pub(super) fn hex_color(value: &str) -> Option<[f32; 4]> {
    let [red, green, blue] = hex_rgb(value)?;
    Some([
        red as f32 / 255.0,
        green as f32 / 255.0,
        blue as f32 / 255.0,
        1.0,
    ])
}
