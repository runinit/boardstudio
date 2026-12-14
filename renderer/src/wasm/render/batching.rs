use super::super::scene::{object_explode_with_ranks, refresh_body_groups};
use super::super::*;
use super::materials::{
    BatchStateEnv, apply_batch_render_object_state, apply_object_state, displays_edges,
    ensure_edges, make_world_lines, material_from_parts, member_visible, resolve_effective_albedo,
};
use super::translucent::{AssemblyClass, classify_object, object_half_id, strip_half_prefix};
use std::collections::HashMap;
use std::ops::Range;
use three_d::MetricSpace;

pub(super) const MIN_BATCH_MEMBERS: usize = 4;
pub(super) const MAX_BATCH_VERTICES: usize = 262_144;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum BatchKind {
    KeycapBody,
    ComponentBody,
    LoadedModel,
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct BatchKey {
    kind: BatchKind,
    pub(super) color: [u8; 4],
    pub(super) roughness_bits: u32,
    pub(super) metallic_bits: u32,
    pub(super) has_vertex_colors: bool,
    pub(super) has_lines: bool,
    pub(super) has_models_group: bool,
    pub(super) is_keycap: bool,
    pub(super) assembly_class: AssemblyClass,
    pub(super) half_id: Option<String>,
    explode_bits: u32,
    pcb_placed: bool,
    base_transform: [[u32; 4]; 4],
}

pub(in crate::wasm) struct BatchMember {
    pub(in crate::wasm) id: String,
    pub(in crate::wasm) groups: Vec<String>,
    pub(in crate::wasm) body: Option<BodyPlacement>,
    pub(in crate::wasm) model: Option<ModelPlacement>,
    pub(in crate::wasm) template: Option<TemplateInstance>,
    pub(in crate::wasm) fingerprint: MeshFingerprint,
    pub(in crate::wasm) local_aabb: Option<(Vec3, Vec3)>,
    pub(in crate::wasm) centroid: Vec3,
    pub(in crate::wasm) vertex_range: Range<usize>,
    pub(in crate::wasm) index_range: Range<usize>,
    pub(in crate::wasm) tri_range: Range<usize>,
    pub(in crate::wasm) line_range: Range<usize>,
    pub(in crate::wasm) pose: Mat4,
    pub(in crate::wasm) active: bool,
    pub(in crate::wasm) visible: bool,
    pub(in crate::wasm) excluded: bool,
    pub(in crate::wasm) needs_override: bool,
    pub(in crate::wasm) scene_order: usize,
}

pub(in crate::wasm) struct MeshBatch {
    pub(super) key: BatchKey,
    pub(super) geometry_fingerprint: u64,
    base_geometry_hash: u64,
    pub(in crate::wasm) explode: f32,
    pub(in crate::wasm) pcb_placed: bool,
    pub(in crate::wasm) base_transform: Mat4,
    base_color: Srgba,
    roughness: f32,
    metallic: f32,
    has_vertex_colors: bool,
    has_lines: bool,
    pub(in crate::wasm) is_keycap: bool,
    pub(in crate::wasm) assembly_class: AssemblyClass,
    positions: Vec<Vec3>,
    normals: Vec<Vec3>,
    colors: Option<Vec<Srgba>>,
    all_indices: Vec<u32>,
    pub(in crate::wasm) all_triangles: Rc<[[Vec3; 3]]>,
    all_lines: Vec<Vec3>,
    pub(super) full_aabb: Option<(Vec3, Vec3)>,
    full_lines_aabb: AxisAlignedBoundingBox,
    pub(in crate::wasm) all_edge_segments: Option<Vec<[[f32; 3]; 2]>>,
    edge_ranges: Vec<Range<usize>>,
    pub(in crate::wasm) members: Vec<BatchMember>,
    pub(in crate::wasm) render_object: RenderObject,
    pub(in crate::wasm) overrides: HashMap<usize, RenderObject>,
    masked_members: Vec<usize>,
    pub(super) triangles_dirty: bool,
    pub(super) mask_dirty: bool,
    /// True when all active members are visible, unposed, and share the batch material.
    all_default_visible: bool,
    /// True after `sort_translucent_members_for_camera` reordered triangle indices.
    indices_reordered: bool,
    /// Camera coordinates used for the last translucent member sort.
    last_sort_camera: Option<[u32; 3]>,
}

pub(super) struct BatchUploadEnv<'a> {
    pub(super) context: &'a three_d::core::Context,
    pub(super) gl: &'a WebGl2RenderingContext,
    pub(super) line_vertex_shader: &'a str,
}

pub(super) struct BatchOverrideSource<'a> {
    context: &'a three_d::core::Context,
    batch_lines: Option<&'a WorldLines>,
    positions: &'a [Vec3],
    normals: &'a [Vec3],
    colors: Option<&'a [Srgba]>,
    all_indices: &'a [u32],
    all_triangles: &'a [[Vec3; 3]],
    all_lines: &'a [Vec3],
    all_edge_segments: Option<&'a [[[f32; 3]; 2]]>,
    edge_ranges: &'a [Range<usize>],
    base_transform: Mat4,
    pcb_placed: bool,
    base_color: Srgba,
    roughness: f32,
    metallic: f32,
    has_vertex_colors: bool,
}

pub(super) fn batch_key(
    item: &SceneObject,
    mechanical_stack: &[StackLayerInput],
    roles: &HashMap<String, AssemblyClass>,
) -> Option<BatchKey> {
    if item.precomputed_edges.is_some()
        || is_print_layer(&item.groups)
        || is_board_body(&item.id, &item.groups)
        || item
            .body
            .as_ref()
            .is_some_and(|b| b.explosion_group.is_some())
        || item.vertex_count() == 0
    {
        return None;
    }
    let bare = strip_half_prefix(&item.id);
    let kind = if item.body.is_some() && super::super::scene::is_keycap_body_id(bare) {
        BatchKind::KeycapBody
    } else if item.body.is_some()
        && !bare.starts_with("gasket:")
        && !mechanical_stack.iter().any(|layer| layer.id == bare)
    {
        BatchKind::ComponentBody
    } else if item.model.is_some() {
        BatchKind::LoadedModel
    } else {
        return None;
    };
    let c = item.color;
    let cols: [[f32; 4]; 4] = item.base_transform.into();
    let assembly_class = classify_object(&item.id, &item.groups, roles);
    Some(BatchKey {
        kind,
        color: [c.r, c.g, c.b, c.a],
        roughness_bits: item.roughness.to_bits(),
        metallic_bits: item.metallic.to_bits(),
        has_vertex_colors: item.has_vertex_colors(),
        has_lines: item.line_count() > 0,
        has_models_group: item.groups.iter().any(|g| g == "Models"),
        is_keycap: super::super::scene::is_keycap_body_id(bare)
            || item.groups.iter().any(|g| g == "Keycaps"),
        assembly_class,
        half_id: object_half_id(&item.id).map(str::to_owned),
        explode_bits: item.explode.to_bits(),
        pcb_placed: item.pcb_placed,
        base_transform: cols.map(|col| col.map(f32::to_bits)),
    })
}

pub(super) fn compute_batch_geometry_fingerprint(
    key: &BatchKey,
    objects: &[SceneObject],
    fps: &[MeshFingerprint],
) -> u64 {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (
        key.kind,
        key.has_vertex_colors,
        key.has_lines,
        key.has_models_group,
        key.is_keycap,
        objects.len(),
    )
        .hash(&mut hash);
    for (item, fp) in objects.iter().zip(fps) {
        item.id.hash(&mut hash);
        item.groups.hash(&mut hash);
        fp.geometry.hash(&mut hash);
        fp.attributes.hash(&mut hash);
    }
    hash.finish()
}

pub(in crate::wasm) fn is_rigid_or_uniform_scale(transform: Mat4) -> bool {
    let c0 = transform.x.truncate();
    let c1 = transform.y.truncate();
    let c2 = transform.z.truncate();
    let l0 = c0.magnitude2();
    let l1 = c1.magnitude2();
    let l2 = c2.magnitude2();
    if !l0.is_finite() || !l1.is_finite() || !l2.is_finite() || l0 < 1e-6 {
        return false;
    }
    let tol = 1e-4 * l0;
    (l1 - l0).abs() <= tol
        && (l2 - l0).abs() <= tol
        && c0.dot(c1).abs() <= tol
        && c1.dot(c2).abs() <= tol
        && c0.dot(c2).abs() <= tol
}

fn transform_is_finite(transform: Mat4) -> bool {
    let cols: [[f32; 4]; 4] = transform.into();
    cols.iter().flatten().all(|v| v.is_finite())
}

struct BatchMeshData {
    positions: Vec<Vec3>,
    normals: Vec<Vec3>,
    colors: Option<Vec<Srgba>>,
    all_indices: Vec<u32>,
    all_triangles: Vec<[Vec3; 3]>,
    all_lines: Vec<Vec3>,
    finite_shadow_vertices: bool,
}

impl BatchMeshData {
    fn with_capacity(total_verts: usize, total_lines: usize, has_vertex_colors: bool) -> Self {
        Self {
            positions: Vec::with_capacity(total_verts),
            normals: Vec::with_capacity(total_verts),
            colors: has_vertex_colors.then(|| Vec::with_capacity(total_verts)),
            all_indices: Vec::with_capacity(total_verts),
            all_triangles: Vec::with_capacity(total_verts / 3),
            all_lines: Vec::with_capacity(total_lines),
            finite_shadow_vertices: true,
        }
    }

    fn append_member(
        &mut self,
        scene_order: usize,
        item: SceneObject,
        fp: MeshFingerprint,
    ) -> BatchMember {
        let v_start = self.positions.len();
        let i_start = self.all_indices.len();
        let t_start = self.all_triangles.len();
        let l_start = self.all_lines.len();
        let member_template = item.template;
        if let Some(template) = &member_template {
            self.append_template(template, &item.lines, v_start);
        } else {
            self.append_mesh(&item.mesh, &item.lines, v_start);
        }

        let points = self.positions[v_start..]
            .iter()
            .chain(&self.all_lines[l_start..])
            .copied();
        let (m_low, m_high) = if member_template.is_some() && self.finite_shadow_vertices {
            bounds_of(points)
        } else {
            bounds_of(points.inspect(|point| {
                self.finite_shadow_vertices &=
                    point.x.is_finite() && point.y.is_finite() && point.z.is_finite();
            }))
        };
        let local_aabb = m_low.x.is_finite().then_some((m_low, m_high));
        let centroid = local_aabb.map_or(Vec3::new(0.0, 0.0, 0.0), |(lo, hi)| (lo + hi) * 0.5);
        BatchMember {
            id: item.id,
            groups: item.groups,
            body: item.body,
            model: item.model,
            template: member_template,
            fingerprint: fp,
            local_aabb,
            centroid,
            vertex_range: v_start..self.positions.len(),
            index_range: i_start..self.all_indices.len(),
            tri_range: t_start..self.all_triangles.len(),
            line_range: l_start..self.all_lines.len(),
            pose: Mat4::identity(),
            active: true,
            visible: true,
            excluded: false,
            needs_override: false,
            scene_order,
        }
    }

    fn append_template(&mut self, instance: &TemplateInstance, lines: &[Vec3], v_start: usize) {
        let tpl = &instance.template;
        let transform = instance.transform;
        let identity = transform == Mat4::identity();
        let pure_translation = !identity && super::super::scene::is_pure_translation(transform);
        let append_points = |destination: &mut Vec<Vec3>, points: &[Vec3]| {
            if identity {
                destination.extend_from_slice(points);
            } else if pure_translation {
                let offset = transform.w.truncate();
                destination.extend(points.iter().map(|&p| p + offset));
            } else {
                destination.extend(
                    points
                        .iter()
                        .map(|&p| (transform * p.extend(1.0)).truncate()),
                );
            }
        };
        append_points(&mut self.positions, &tpl.positions);
        if !tpl.has_explicit_normals && !(identity || pure_translation) {
            for [a, b, c] in self.positions[v_start..].as_chunks::<3>().0 {
                let n = (*b - *a).cross(*c - *a).normalize();
                self.normals.extend_from_slice(&[n, n, n]);
            }
        } else if identity || pure_translation {
            self.normals.extend_from_slice(&tpl.normals);
        } else {
            let normal_matrix = transform
                .invert()
                .unwrap_or_else(Mat4::identity)
                .transpose();
            self.normals.extend(
                tpl.normals
                    .iter()
                    .map(|&n| (normal_matrix * n.extend(0.0)).truncate().normalize()),
            );
        }
        self.append_colors(tpl.colors.as_deref());
        self.append_unindexed_triangles(v_start);
        if instance.has_instance_lines {
            self.all_lines.extend_from_slice(lines);
        } else if !tpl.lines.is_empty() {
            append_points(&mut self.all_lines, &tpl.lines);
        }
        self.finite_shadow_vertices &= tpl.finite_vertices && transform_is_finite(transform);
    }

    fn append_mesh(&mut self, mesh: &CpuMesh, lines: &[Vec3], v_start: usize) {
        let item_positions = mesh_positions(mesh);
        let item_normals = mesh.normals.as_deref().unwrap_or_default();
        self.positions.extend_from_slice(item_positions);
        if item_normals.len() == item_positions.len() {
            self.normals.extend_from_slice(item_normals);
        } else {
            self.normals
                .resize(self.positions.len(), Vec3::new(0.0, 0.0, 1.0));
        }
        self.append_colors(mesh.colors.as_deref());
        match &mesh.indices {
            Indices::None => self.append_unindexed_triangles(v_start),
            Indices::U8(indices) => self.append_indexed_triangles(v_start, item_positions, indices),
            Indices::U16(indices) => {
                self.append_indexed_triangles(v_start, item_positions, indices)
            }
            Indices::U32(indices) => {
                self.append_indexed_triangles(v_start, item_positions, indices)
            }
        }
        self.all_lines.extend_from_slice(lines);
    }

    fn append_colors(&mut self, source: Option<&[Srgba]>) {
        if let Some(colors) = &mut self.colors {
            if let Some(source) = source {
                colors.extend_from_slice(source);
            } else {
                colors.resize(self.positions.len(), Srgba::WHITE);
            }
        }
    }

    fn append_unindexed_triangles(&mut self, v_start: usize) {
        let positions = &self.positions[v_start..];
        let base_v = v_start as u32;
        for i in 0..positions.len() as u32 {
            self.all_indices.push(base_v + i);
        }
        for tri in positions.as_chunks::<3>().0 {
            self.all_triangles.push(*tri);
        }
    }

    fn append_indexed_triangles<I: Copy + Into<u32>>(
        &mut self,
        v_start: usize,
        positions: &[Vec3],
        indices: &[I],
    ) {
        let base_v = v_start as u32;
        for &idx in indices {
            self.all_indices.push(base_v + idx.into());
        }
        for tri in indices.as_chunks::<3>().0 {
            self.all_triangles
                .push(tri.map(|idx| positions[idx.into() as usize]));
        }
    }
}

fn collect_batch_members(
    slots: Vec<usize>,
    objects: Vec<SceneObject>,
    fps: Vec<MeshFingerprint>,
    has_vertex_colors: bool,
) -> (BatchMeshData, Vec<BatchMember>) {
    let total_verts: usize = objects.iter().map(SceneObject::vertex_count).sum();
    let total_lines: usize = objects.iter().map(SceneObject::line_count).sum();
    let mut mesh = BatchMeshData::with_capacity(total_verts, total_lines, has_vertex_colors);
    let mut members = Vec::with_capacity(objects.len());
    for ((scene_order, item), fp) in slots.into_iter().zip(objects).zip(fps) {
        members.push(mesh.append_member(scene_order, item, fp));
    }
    (mesh, members)
}

fn batch_local_bounds(members: &[BatchMember]) -> Option<(Vec3, Vec3)> {
    let (low, high) = bounds_of(
        members
            .iter()
            .filter_map(|m| m.local_aabb)
            .flat_map(|(a, b)| [a, b]),
    );
    low.x.is_finite().then_some((low, high))
}

fn upload_batch_gpu_geometry(
    env: &BatchUploadEnv<'_>,
    mesh: &BatchMeshData,
    full_aabb: Option<(Vec3, Vec3)>,
    full_lines_aabb: AxisAlignedBoundingBox,
) -> (GpuMesh, Option<Gm<WorldLines, SectionMaterial>>) {
    let gpu_aabb = full_aabb
        .map(|(lo, hi)| AxisAlignedBoundingBox::new_with_positions(&[lo, hi]))
        .unwrap_or(AxisAlignedBoundingBox::EMPTY);
    let geometry = GpuMesh::from_parts(
        env.context,
        &mesh.positions,
        Some(&mesh.normals),
        mesh.colors.as_deref(),
        &mesh.all_indices,
        gpu_aabb,
    );
    let lines = (!mesh.all_lines.is_empty()).then(|| {
        make_world_lines(
            env.context,
            env.gl,
            env.line_vertex_shader,
            &mesh.all_lines,
            full_lines_aabb,
        )
    });
    (geometry, lines)
}

impl MeshBatch {
    pub(super) fn upload(
        env: &BatchUploadEnv<'_>,
        key: BatchKey,
        geometry_fingerprint: u64,
        slots: Vec<usize>,
        objects: Vec<SceneObject>,
        fps: Vec<MeshFingerprint>,
    ) -> Self {
        let _upload_span = PerfSpan::new("bs:accept_upload");
        let first = &objects[0];
        let explode = first.explode;
        let pcb_placed = first.pcb_placed;
        let base_transform = first.base_transform;
        let raw_color = first.color;
        let roughness = first.roughness;
        let metallic = first.metallic;
        let has_vertex_colors = key.has_vertex_colors;
        let has_lines = key.has_lines;
        let is_keycap = key.is_keycap;

        let (mut mesh, members) = collect_batch_members(slots, objects, fps, has_vertex_colors);
        let full_aabb = batch_local_bounds(&members);
        let full_lines_aabb = if mesh.all_lines.is_empty() {
            AxisAlignedBoundingBox::EMPTY
        } else {
            AxisAlignedBoundingBox::new_with_positions(&mesh.all_lines)
        };
        let all_triangles: Rc<[[Vec3; 3]]> = Rc::from(std::mem::take(&mut mesh.all_triangles));
        let (geometry, lines) = upload_batch_gpu_geometry(env, &mesh, full_aabb, full_lines_aabb);
        let physical = material_from_parts(
            env.context,
            raw_color,
            roughness,
            metallic,
            has_vertex_colors,
        );
        let base_color = physical.albedo;
        let mut groups = Vec::new();
        if key.has_models_group {
            groups.push("Models".to_owned());
        }
        if is_keycap {
            groups.push("Keycaps".to_owned());
        }
        if let Some(half_id) = &key.half_id {
            groups.push(format!("half:{half_id}"));
            groups.push("__companion_half__".to_owned());
        }
        let assembly_class = key.assembly_class;
        let edges_pending = !all_triangles.is_empty() && !has_lines;
        let render_object = RenderObject {
            id: key
                .half_id
                .as_ref()
                .map_or_else(String::new, |half_id| format!("half:{half_id}:")),
            groups,
            body: None,
            explode,
            fingerprint: MeshFingerprint {
                geometry: geometry_fingerprint,
                attributes: 0,
                material: [
                    u32::from_le_bytes([raw_color.r, raw_color.g, raw_color.b, raw_color.a]),
                    roughness.to_bits(),
                    metallic.to_bits(),
                ],
            },
            model: None,
            visible: true,
            triangles: RenderTriangles::Ready(Rc::clone(&all_triangles)),
            pick_chunks: std::cell::OnceCell::new(),
            shadow_footprint: Default::default(),
            shadow_caps: None,
            local_aabb: full_aabb,
            finite_shadow_vertices: mesh.finite_shadow_vertices,
            lines,
            edges: None,
            edges_pending,
            precomputed_edges: None,
            object: Gm::new(
                geometry,
                SectionMaterial {
                    physical,
                    section: None,
                    depth_only: false,
                },
            ),
            base_transform,
            template_transform: Mat4::identity(),
            shared_template: None,
            pcb_placed,
            pose: Mat4::identity(),
            handle_length: None,
            base_color,
            scene_order: 0,
        };
        let BatchMeshData {
            positions,
            normals,
            colors,
            all_indices,
            all_lines,
            ..
        } = mesh;
        Self {
            key,
            geometry_fingerprint,
            base_geometry_hash: geometry_fingerprint,
            explode,
            pcb_placed,
            base_transform,
            base_color,
            roughness,
            metallic,
            has_vertex_colors,
            has_lines,
            is_keycap,
            assembly_class,
            positions,
            normals,
            colors,
            all_indices,
            all_triangles,
            all_lines,
            full_aabb,
            full_lines_aabb,
            all_edge_segments: None,
            edge_ranges: Vec::new(),
            members,
            render_object,
            overrides: HashMap::new(),
            masked_members: Vec::new(),
            triangles_dirty: false,
            mask_dirty: false,
            all_default_visible: true,
            indices_reordered: false,
            last_sort_camera: None,
        }
    }

    pub(super) fn override_source<'a>(
        &'a self,
        context: &'a three_d::core::Context,
    ) -> BatchOverrideSource<'a> {
        BatchOverrideSource {
            context,
            batch_lines: self.render_object.lines.as_ref().map(|l| &l.geometry),
            positions: &self.positions,
            normals: &self.normals,
            colors: self.colors.as_deref(),
            all_indices: &self.all_indices,
            all_triangles: &self.all_triangles,
            all_lines: &self.all_lines,
            all_edge_segments: self.all_edge_segments.as_deref(),
            edge_ranges: &self.edge_ranges,
            base_transform: self.base_transform,
            pcb_placed: self.pcb_placed,
            base_color: self.base_color,
            roughness: self.roughness,
            metallic: self.metallic,
            has_vertex_colors: self.has_vertex_colors,
        }
    }

    pub(super) fn refresh_member_groups_and_plan_splits(
        &mut self,
        mechanical_stack: &[StackLayerInput],
        stack_ranks: &HashMap<String, i32>,
        pcb_explode: Option<f32>,
    ) -> (Option<f32>, Vec<(usize, f32)>) {
        let mut batch_target_explode: Option<f32> = None;
        let mut split_indices = Vec::new();
        for (m_idx, member) in self.members.iter_mut().enumerate() {
            if !member.active {
                continue;
            }
            let mut groups_diverged = false;
            if let Some(body) = &member.body {
                let prev_groups = member.groups.clone();
                refresh_body_groups(&member.id, body, &mut member.groups, mechanical_stack);
                groups_diverged = member.groups != prev_groups
                    || (self.key.kind == BatchKind::ComponentBody
                        && mechanical_stack.iter().any(|layer| layer.id == member.id));
            }
            let next_explode = object_explode_with_ranks(
                stack_ranks,
                &member.id,
                &member.groups,
                member.body.as_ref(),
                member.model.as_ref(),
                pcb_explode,
            );
            if groups_diverged {
                split_indices.push((m_idx, next_explode));
                continue;
            }
            match batch_target_explode {
                None => batch_target_explode = Some(next_explode),
                Some(target) if target != next_explode => {
                    split_indices.push((m_idx, next_explode));
                }
                Some(_) => {}
            }
        }
        (batch_target_explode, split_indices)
    }

    fn restore_full_geometry_buffers(&mut self) {
        self.render_object
            .object
            .geometry
            .set_indices(&self.all_indices);
        self.render_object.local_aabb = self.full_aabb;
        let gpu_aabb = self
            .full_aabb
            .map(|(lo, hi)| AxisAlignedBoundingBox::new_with_positions(&[lo, hi]))
            .unwrap_or(AxisAlignedBoundingBox::EMPTY);
        self.render_object.object.geometry.set_aabb(gpu_aabb);
        if let Some(lines) = &mut self.render_object.lines {
            lines
                .geometry
                .update_points(&self.all_lines, self.full_lines_aabb);
        }
        if let Some(edges) = &mut self.render_object.edges
            && let Some(segments) = &self.all_edge_segments
        {
            edges.geometry.update_segments(segments);
        }
    }

    pub(super) fn reuse_with(
        &mut self,
        context: &three_d::core::Context,
        key: BatchKey,
        slots: Vec<usize>,
        objects: Vec<SceneObject>,
        fps: Vec<MeshFingerprint>,
    ) {
        let first = &objects[0];
        let material_changed = self.key.color != key.color
            || self.key.roughness_bits != key.roughness_bits
            || self.key.metallic_bits != key.metallic_bits;
        self.key = key;
        self.explode = first.explode;
        self.pcb_placed = first.pcb_placed;
        self.base_transform = first.base_transform;
        self.roughness = first.roughness;
        self.metallic = first.metallic;
        if material_changed {
            let physical = material_from_parts(
                context,
                first.color,
                first.roughness,
                first.metallic,
                self.has_vertex_colors,
            );
            self.base_color = physical.albedo;
            self.render_object.base_color = physical.albedo;
            self.render_object.object.material.physical = physical;
        }
        self.render_object.explode = self.explode;
        self.render_object.base_transform = self.base_transform;
        self.render_object.pcb_placed = self.pcb_placed;
        self.render_object.pose = Mat4::identity();
        for (((member, scene_order), item), fp) in
            self.members.iter_mut().zip(slots).zip(objects).zip(fps)
        {
            member.body = item.body;
            member.model = item.model;
            member.template = item.template;
            member.fingerprint = fp;
            member.pose = Mat4::identity();
            member.active = true;
            member.visible = true;
            member.excluded = false;
            member.needs_override = false;
            member.scene_order = scene_order;
        }
        self.overrides.clear();
        if !self.masked_members.is_empty() {
            self.masked_members.clear();
            self.restore_full_geometry_buffers();
            self.render_object.fingerprint.geometry = self.base_geometry_hash;
            self.render_object.shadow_footprint.borrow_mut().take();
            self.render_object.pick_chunks = std::cell::OnceCell::new();
            self.render_object.triangles = RenderTriangles::Ready(Rc::clone(&self.all_triangles));
            self.triangles_dirty = false;
        }
        self.all_default_visible = true;
        self.indices_reordered = false;
        self.last_sort_camera = None;
    }

    pub(super) fn extract_retained_scene_object(
        &self,
        member_idx: usize,
        mut placeholder: SceneObject,
    ) -> SceneObject {
        let m = &self.members[member_idx];
        let v_start = m.vertex_range.start as u32;
        let mesh = CpuMesh {
            positions: Positions::F32(self.positions[m.vertex_range.clone()].to_vec()),
            normals: Some(self.normals[m.vertex_range.clone()].to_vec()),
            colors: self
                .colors
                .as_ref()
                .map(|c| c[m.vertex_range.clone()].to_vec()),
            indices: Indices::U32(
                self.all_indices[m.index_range.clone()]
                    .iter()
                    .map(|&idx| idx - v_start)
                    .collect(),
            ),
            ..CpuMesh::default()
        };
        *Rc::make_mut(&mut placeholder.mesh) = mesh;
        placeholder.lines = self.all_lines[m.line_range.clone()].to_vec();
        placeholder.template = m.template.clone();
        placeholder.cached_fingerprint = Some(m.fingerprint);
        placeholder.geometry_hash = Some(m.fingerprint.geometry);
        placeholder
    }

    pub(super) fn update_member_visibility(
        &mut self,
        state: &DisplayState,
        focused_ids: &[String],
        roles: &HashMap<String, AssemblyClass>,
    ) {
        for m in &mut self.members {
            let class = classify_object(&m.id, &m.groups, roles);
            m.visible = m.active && member_visible(&m.id, &m.groups, state, focused_ids, class);
        }
    }

    fn build_all_edge_segments(&mut self) {
        let mut segments = Vec::new();
        let mut ranges = Vec::with_capacity(self.members.len());
        for m in &self.members {
            let start = segments.len();
            if let Some(tpl) = &m.template
                && is_rigid_or_uniform_scale(tpl.transform)
            {
                let local_edges = tpl.template.local_edges();
                if super::super::scene::is_pure_translation(tpl.transform) {
                    let offset = tpl.transform.w.truncate();
                    segments.extend(local_edges.iter().map(|&[a, b]| {
                        [
                            [a[0] + offset.x, a[1] + offset.y, a[2] + offset.z],
                            [b[0] + offset.x, b[1] + offset.y, b[2] + offset.z],
                        ]
                    }));
                } else {
                    segments.extend(local_edges.iter().map(|&[a, b]| {
                        let ta = (tpl.transform * Vec3::from(a).extend(1.0)).truncate();
                        let tb = (tpl.transform * Vec3::from(b).extend(1.0)).truncate();
                        [[ta.x, ta.y, ta.z], [tb.x, tb.y, tb.z]]
                    }));
                }
            } else {
                segments.extend(edge_segments_from_triangles(
                    &self.all_triangles[m.tri_range.clone()],
                ));
            }
            ranges.push(start..segments.len());
        }
        self.all_edge_segments = Some(segments);
        self.edge_ranges = ranges;
    }

    fn ensure_batch_edges(
        &mut self,
        context: &three_d::core::Context,
        template: &Rc<EdgeTemplate>,
        state: &DisplayState,
    ) {
        if !self.render_object.visible
            || !self.render_object.edges_pending
            || !displays_edges(&self.render_object, state, true)
        {
            return;
        }
        let _edges_span = PerfSpan::new("bs:batch_edges");
        self.render_object.edges_pending = false;
        if self.all_edge_segments.is_none() {
            self.build_all_edge_segments();
        }
        let Some(all_segments) = &self.all_edge_segments else {
            return;
        };
        if all_segments.is_empty() {
            return;
        }
        let active_segments;
        let segments = if self.masked_members.is_empty() {
            all_segments.as_slice()
        } else {
            active_segments = self
                .members
                .iter()
                .zip(&self.edge_ranges)
                .filter(|(m, _)| !m.excluded)
                .flat_map(|(_, range)| &all_segments[range.clone()])
                .copied()
                .collect::<Vec<_>>();
            &active_segments
        };
        let edge_material = Renderer::line_material(context);
        self.render_object.edges = Some(Gm::new(
            EdgeInstances::new(context, template, segments, self.render_object.local_aabb),
            SectionMaterial {
                physical: edge_material,
                section: None,
                depth_only: false,
            },
        ));
    }

    fn is_fast_uniform(
        &self,
        state: &DisplayState,
        focused_ids: &[String],
        live_highlights: &HashMap<String, Srgba>,
    ) -> bool {
        !state.is_translucent_assembly()
            && (state.companion_half_visible()
                || !self
                    .render_object
                    .groups
                    .iter()
                    .any(|g| g == "__companion_half__"))
            && state.hidden.is_empty()
            && focused_ids.is_empty()
            && state.colors.is_empty()
            && state.selected_ids.is_empty()
            && state.selected_layer.is_empty()
            && live_highlights.is_empty()
            && self.masked_members.is_empty()
            && self.all_default_visible
            && self
                .members
                .iter()
                .all(|m| m.active && m.pose == Mat4::identity())
    }

    fn resolve_batch_albedo(&self, state: &DisplayState) -> (Srgba, bool) {
        let shared_groups = self.render_object.groups.as_slice();
        resolve_effective_albedo(
            &self.render_object.id,
            shared_groups,
            self.base_color,
            state,
            None,
            self.assembly_class,
        )
    }

    fn evaluate_members_for_state(
        &mut self,
        env: &BatchStateEnv<'_>,
        batch_albedo: Srgba,
        batch_selected: bool,
    ) -> (bool, Vec<usize>) {
        let mut next_masked = Vec::new();
        let mut any_visible = false;
        let mut all_default = true;
        for (idx, m) in self.members.iter_mut().enumerate() {
            let class = classify_object(&m.id, &m.groups, env.assembly_roles);
            m.visible =
                m.active && member_visible(&m.id, &m.groups, env.state, env.focused_ids, class);
            if !m.visible {
                m.excluded = true;
                m.needs_override = false;
                next_masked.push(idx);
                all_default = false;
                continue;
            }
            any_visible = true;
            let highlight = env.live_highlights.get(&m.id).copied();
            let (m_albedo, m_viewer_selected) = resolve_effective_albedo(
                &m.id,
                &m.groups,
                self.base_color,
                env.state,
                highlight,
                class,
            );
            let m_layer_selected =
                !env.state.selected_layer.is_empty() && m.id == env.state.selected_layer;
            let m_selected =
                m_viewer_selected || m_layer_selected || env.focused_ids.iter().any(|f| f == &m.id);
            let needs_override = m.pose != Mat4::identity()
                || m_albedo != batch_albedo
                || m_layer_selected
                || m_selected != batch_selected;
            m.needs_override = needs_override;
            m.excluded = needs_override;
            if needs_override {
                next_masked.push(idx);
                all_default = false;
            }
        }
        self.all_default_visible = all_default;
        (any_visible, next_masked)
    }

    fn sync_member_overrides(&mut self, env: &BatchStateEnv<'_>) {
        let Self {
            members,
            overrides,
            positions,
            normals,
            colors,
            all_indices,
            all_triangles,
            all_lines,
            all_edge_segments,
            edge_ranges,
            render_object,
            base_transform,
            pcb_placed,
            explode,
            base_color,
            roughness,
            metallic,
            has_vertex_colors,
            ..
        } = self;
        overrides.retain(|&idx, _| members[idx].needs_override);
        let source = BatchOverrideSource {
            context: env.context,
            batch_lines: render_object.lines.as_ref().map(|l| &l.geometry),
            positions,
            normals,
            colors: colors.as_deref(),
            all_indices,
            all_triangles,
            all_lines,
            all_edge_segments: all_edge_segments.as_deref(),
            edge_ranges,
            base_transform: *base_transform,
            pcb_placed: *pcb_placed,
            base_color: *base_color,
            roughness: *roughness,
            metallic: *metallic,
            has_vertex_colors: *has_vertex_colors,
        };
        for (idx, m) in members.iter().enumerate() {
            if !m.needs_override {
                continue;
            }
            let ov = overrides
                .entry(idx)
                .or_insert_with(|| build_member_override(&source, idx, m, *explode));
            ov.visible = true;
            ov.pose = m.pose;
            ov.base_transform = *base_transform;
            ov.explode = *explode;
            ensure_edges(env.context, env.edge_template, ov, env.state, true);
            let highlight = env.live_highlights.get(&ov.id).copied();
            apply_object_state(
                ov,
                env.state,
                env.focused_ids,
                env.assembly_roles,
                env.clip,
                highlight,
            );
        }
    }

    /// Sort active member triangle index slices back-to-front relative to `camera_pos`
    /// whenever the merged batch renders transparently, ensuring accurate instanced
    /// depth ordering without splitting into per-instance draw calls.
    pub(in crate::wasm) fn sort_translucent_members_for_camera(
        &mut self,
        camera_pos: Vec3,
        view: &str,
        explode_amount: Option<f32>,
    ) {
        if !self.render_object.visible
            || !self.render_object.object.material.physical.is_transparent
            || self.members.len() <= 1
        {
            return;
        }
        let cam_key = [
            camera_pos.x.to_bits(),
            camera_pos.y.to_bits(),
            camera_pos.z.to_bits(),
        ];
        if self.last_sort_camera == Some(cam_key) {
            return;
        }
        let transform = Mat4::from_translation(Vec3::new(
            0.0,
            0.0,
            exploded_view_offset(view, self.render_object.explode, explode_amount),
        )) * self.render_object.world_transform();
        let mut active: Vec<(usize, f32, usize)> = self
            .members
            .iter()
            .enumerate()
            .filter(|(_, m)| m.active && !m.excluded)
            .map(|(idx, m)| {
                let world_center = (transform * m.centroid.extend(1.0)).truncate();
                (idx, camera_pos.distance2(world_center), m.scene_order)
            })
            .collect();
        if active.len() <= 1 {
            self.last_sort_camera = Some(cam_key);
            return;
        }
        active.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.2.cmp(&b.2)));
        let mut sorted_indices = Vec::with_capacity(self.all_indices.len());
        for (idx, _, _) in active {
            sorted_indices
                .extend_from_slice(&self.all_indices[self.members[idx].index_range.clone()]);
        }
        self.render_object
            .object
            .geometry
            .set_indices(&sorted_indices);
        self.indices_reordered = true;
        self.last_sort_camera = Some(cam_key);
    }

    pub(super) fn apply_state(&mut self, env: &BatchStateEnv<'_>, rebuild_triangles: bool) {
        if self.is_fast_uniform(env.state, env.focused_ids, env.live_highlights) {
            self.render_object.visible = true;
            self.render_object.base_transform = self.base_transform;
            self.render_object.explode = self.explode;
            self.ensure_batch_edges(env.context, env.edge_template, env.state);
            apply_object_state(
                &mut self.render_object,
                env.state,
                env.focused_ids,
                env.assembly_roles,
                env.clip,
                None,
            );
            if !self.render_object.object.material.physical.is_transparent && self.indices_reordered
            {
                if self.masked_members.is_empty() {
                    self.restore_full_geometry_buffers();
                } else {
                    self.rebuild_partial_geometry_buffers();
                }
                self.indices_reordered = false;
            }
            self.last_sort_camera = None;
            self.overrides.clear();
            return;
        }

        // General path: evaluate per-member visibility, color/selection, and pose.
        self.all_default_visible = false;
        let (batch_albedo, batch_selected) = self.resolve_batch_albedo(env.state);
        let (any_visible, next_masked) =
            self.evaluate_members_for_state(env, batch_albedo, batch_selected);

        if !any_visible || next_masked.len() == self.members.len() {
            self.render_object.visible = false;
            self.masked_members = next_masked;
        } else {
            self.render_object.visible = true;
            let mask_rebuilt = next_masked != self.masked_members;
            if mask_rebuilt {
                self.rebuild_masked_buffers(&next_masked);
                self.masked_members = next_masked;
            }
            if rebuild_triangles && self.triangles_dirty {
                self.sync_active_triangles();
            }
            self.render_object.base_transform = self.base_transform;
            self.render_object.explode = self.explode;
            self.ensure_batch_edges(env.context, env.edge_template, env.state);
            apply_batch_render_object_state(
                &mut self.render_object,
                batch_albedo,
                batch_selected,
                env.state,
                env.clip,
            );
            if !mask_rebuilt
                && !self.render_object.object.material.physical.is_transparent
                && self.indices_reordered
            {
                if self.masked_members.is_empty() {
                    self.restore_full_geometry_buffers();
                } else {
                    self.rebuild_partial_geometry_buffers();
                }
                self.indices_reordered = false;
            } else if mask_rebuilt {
                self.indices_reordered = false;
            }
            self.last_sort_camera = None;
        }

        // Sync per-member overrides (only for visible moved/tinted/selected members).
        self.sync_member_overrides(env);
    }

    fn rebuild_partial_geometry_buffers(&mut self) {
        let mut active_indices = Vec::with_capacity(self.all_indices.len());
        let mut active_lines = self
            .has_lines
            .then(|| Vec::with_capacity(self.all_lines.len()));
        let mut active_segments =
            (self.render_object.edges.is_some() && self.all_edge_segments.is_some()).then(Vec::new);
        let mut low = Vec3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
        let mut high = -low;
        for (idx, m) in self.members.iter().enumerate() {
            if m.excluded {
                continue;
            }
            active_indices.extend_from_slice(&self.all_indices[m.index_range.clone()]);
            if let Some(lines) = &mut active_lines {
                lines.extend_from_slice(&self.all_lines[m.line_range.clone()]);
            }
            if let (Some(segs_dst), Some(segs_src), Some(range)) = (
                &mut active_segments,
                &self.all_edge_segments,
                self.edge_ranges.get(idx),
            ) {
                segs_dst.extend_from_slice(&segs_src[range.clone()]);
            }
            if let Some((a, b)) = m.local_aabb {
                low.x = low.x.min(a.x);
                low.y = low.y.min(a.y);
                low.z = low.z.min(a.z);
                high.x = high.x.max(b.x);
                high.y = high.y.max(b.y);
                high.z = high.z.max(b.z);
            }
        }
        self.render_object
            .object
            .geometry
            .set_indices(&active_indices);
        let next_aabb = low.x.is_finite().then_some((low, high));
        self.render_object.local_aabb = next_aabb;
        let gpu_aabb = next_aabb
            .map(|(lo, hi)| AxisAlignedBoundingBox::new_with_positions(&[lo, hi]))
            .unwrap_or(AxisAlignedBoundingBox::EMPTY);
        self.render_object.object.geometry.set_aabb(gpu_aabb);
        if let (Some(lines), Some(pts)) = (&mut self.render_object.lines, active_lines) {
            let aabb = if pts.is_empty() {
                AxisAlignedBoundingBox::EMPTY
            } else {
                AxisAlignedBoundingBox::new_with_positions(&pts)
            };
            lines.geometry.update_points(&pts, aabb);
        }
        if let (Some(edges), Some(segs)) = (&mut self.render_object.edges, active_segments) {
            edges.geometry.update_segments(&segs);
        }
    }

    fn rebuild_masked_buffers(&mut self, next_masked: &[usize]) {
        if next_masked.is_empty() {
            self.restore_full_geometry_buffers();
            self.render_object.fingerprint.geometry = self.base_geometry_hash;
        } else {
            self.rebuild_partial_geometry_buffers();
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            self.base_geometry_hash.hash(&mut hasher);
            next_masked.hash(&mut hasher);
            self.render_object.fingerprint.geometry = hasher.finish();
        }
        self.render_object.shadow_footprint.borrow_mut().take();
        self.triangles_dirty = true;
    }

    pub(super) fn sync_active_triangles(&mut self) {
        if self.masked_members.is_empty() {
            self.render_object.triangles = RenderTriangles::Ready(Rc::clone(&self.all_triangles));
        } else {
            let mut tris = Vec::with_capacity(self.all_triangles.len());
            for m in &self.members {
                if !m.excluded {
                    tris.extend_from_slice(&self.all_triangles[m.tri_range.clone()]);
                }
            }
            self.render_object.triangles = RenderTriangles::Ready(Rc::from(tris));
        }
        self.render_object.pick_chunks = std::cell::OnceCell::new();
        self.triangles_dirty = false;
    }
}

pub(super) fn build_member_override(
    source: &BatchOverrideSource<'_>,
    member_idx: usize,
    m: &BatchMember,
    explode: f32,
) -> RenderObject {
    let v_start = m.vertex_range.start as u32;
    let local_indices: Vec<u32> = source.all_indices[m.index_range.clone()]
        .iter()
        .map(|&idx| idx - v_start)
        .collect();
    let gpu_aabb = m
        .local_aabb
        .map(|(lo, hi)| AxisAlignedBoundingBox::new_with_positions(&[lo, hi]))
        .unwrap_or(AxisAlignedBoundingBox::EMPTY);
    let geometry = GpuMesh::from_parts(
        source.context,
        &source.positions[m.vertex_range.clone()],
        Some(&source.normals[m.vertex_range.clone()]),
        source.colors.map(|c| &c[m.vertex_range.clone()]),
        &local_indices,
        gpu_aabb,
    );
    let lines = if m.line_range.is_empty() {
        None
    } else if let Some(template_lines) = source.batch_lines {
        let pts = &source.all_lines[m.line_range.clone()];
        let line_aabb = AxisAlignedBoundingBox::new_with_positions(pts);
        Some(make_world_lines(
            source.context,
            &template_lines.gl,
            &template_lines.vertex_shader,
            pts,
            line_aabb,
        ))
    } else {
        None
    };
    let tris = source.all_triangles[m.tri_range.clone()].to_vec();
    let edges_pending = !tris.is_empty() && m.line_range.is_empty();
    let precomputed_edges = source.all_edge_segments.and_then(|segs| {
        source.edge_ranges.get(member_idx).map(|r| {
            let slice = &segs[r.clone()];
            let mut starts = Vec::with_capacity(slice.len());
            let mut ends = Vec::with_capacity(slice.len());
            for &[a, b] in slice {
                starts.push(a);
                ends.push(b);
            }
            BoardEdges::from_split(starts, ends)
        })
    });
    let physical = material_from_parts(
        source.context,
        source.base_color,
        source.roughness,
        source.metallic,
        source.has_vertex_colors,
    );
    RenderObject {
        id: m.id.clone(),
        groups: m.groups.clone(),
        body: m.body.clone(),
        explode,
        fingerprint: m.fingerprint,
        model: m.model.clone(),
        visible: m.visible,
        triangles: RenderTriangles::Ready(Rc::from(tris)),
        pick_chunks: std::cell::OnceCell::new(),
        shadow_footprint: Default::default(),
        shadow_caps: None,
        local_aabb: m.local_aabb,
        finite_shadow_vertices: true,
        lines,
        edges: None,
        edges_pending,
        precomputed_edges,
        object: Gm::new(
            geometry,
            SectionMaterial {
                physical,
                section: None,
                depth_only: false,
            },
        ),
        base_transform: source.base_transform,
        template_transform: Mat4::identity(),
        shared_template: None,
        pcb_placed: source.pcb_placed,
        pose: m.pose,
        handle_length: None,
        base_color: source.base_color,
        scene_order: m.scene_order,
    }
}
