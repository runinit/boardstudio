use super::scene::{
    build_body_object_with_ranks, empty_object_for_batch_restore, object_explode_with_ranks,
    refresh_body_groups,
};
use super::*;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

const MIN_BATCH_MEMBERS: usize = 4;
const MAX_BATCH_VERTICES: usize = 262_144;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum BatchKind {
    KeycapBody,
    ComponentBody,
    LoadedModel,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct BatchKey {
    kind: BatchKind,
    color: [u8; 4],
    roughness_bits: u32,
    metallic_bits: u32,
    has_vertex_colors: bool,
    has_lines: bool,
    has_models_group: bool,
    is_keycap: bool,
    explode_bits: u32,
    pcb_placed: bool,
    base_transform: [[u32; 4]; 4],
}

pub(super) struct BatchMember {
    pub(super) id: String,
    pub(super) groups: Vec<String>,
    pub(super) body: Option<BodyPlacement>,
    pub(super) model: Option<ModelPlacement>,
    pub(super) template: Option<TemplateInstance>,
    pub(super) fingerprint: MeshFingerprint,
    pub(super) local_aabb: Option<(Vec3, Vec3)>,
    pub(super) vertex_range: Range<usize>,
    pub(super) index_range: Range<usize>,
    pub(super) tri_range: Range<usize>,
    pub(super) line_range: Range<usize>,
    pub(super) pose: Mat4,
    pub(super) active: bool,
    pub(super) visible: bool,
    pub(super) excluded: bool,
    pub(super) needs_override: bool,
    pub(super) scene_order: usize,
}

pub(super) struct MeshBatch {
    key: BatchKey,
    geometry_fingerprint: u64,
    base_geometry_hash: u64,
    pub(super) explode: f32,
    pub(super) pcb_placed: bool,
    pub(super) base_transform: Mat4,
    base_color: Srgba,
    roughness: f32,
    metallic: f32,
    has_vertex_colors: bool,
    has_lines: bool,
    pub(super) is_keycap: bool,
    positions: Vec<Vec3>,
    normals: Vec<Vec3>,
    colors: Option<Vec<Srgba>>,
    all_indices: Vec<u32>,
    pub(super) all_triangles: Rc<[[Vec3; 3]]>,
    all_lines: Vec<Vec3>,
    full_aabb: Option<(Vec3, Vec3)>,
    full_lines_aabb: AxisAlignedBoundingBox,
    pub(super) all_edge_segments: Option<Vec<[[f32; 3]; 2]>>,
    edge_ranges: Vec<Range<usize>>,
    pub(super) members: Vec<BatchMember>,
    pub(super) render_object: RenderObject,
    pub(super) overrides: HashMap<usize, RenderObject>,
    masked_members: Vec<usize>,
    triangles_dirty: bool,
    mask_dirty: bool,
    /// True when all active members are visible, unposed, and share the batch material.
    all_default_visible: bool,
}

impl Renderer {
    pub(super) fn prepare_legend_program(&mut self) -> Result<(), JsValue> {
        if self.legend_program.is_none() {
            self.legend_program = Some(LegendBatch::program(&self.context)?);
        }
        Ok(())
    }

    fn upload_legends(
        &mut self,
        atlas: Option<LegendAtlasInput>,
        decals: LegendDecalsInput,
    ) -> Result<Option<LegendBatch>, JsValue> {
        let batch = LegendBatch::upload(&self.context, atlas, decals)?;
        if batch.is_some() {
            self.prepare_legend_program()?;
        }
        Ok(batch)
    }

    fn sync_legends(&mut self) {
        if let Some(legends) = &mut self.legends {
            let state = &self.state;
            let unbatched = self
                .objects
                .iter()
                .filter(|object| object.visible && scene::is_keycap_body_id(&object.id))
                .map(|object| (object.id.as_str(), object.object.geometry.transformation()));
            let batched = self
                .batches
                .iter()
                .filter(|batch| batch.is_keycap)
                .flat_map(|batch| {
                    let explode_z =
                        exploded_view_offset(&state.view, batch.explode, state.explode_amount);
                    let batch_world =
                        Mat4::from_translation(Vec3::new(0., 0., explode_z)) * batch.base_transform;
                    batch
                        .members
                        .iter()
                        .filter(|member| member.visible && scene::is_keycap_body_id(&member.id))
                        .map(move |member| {
                            let transform = if member.pose == Mat4::identity() {
                                batch_world
                            } else {
                                Mat4::from_translation(Vec3::new(0., 0., explode_z))
                                    * member.pose
                                    * batch.base_transform
                            };
                            (member.id.as_str(), transform)
                        })
                });
            legends.sync(unbatched.chain(batched));
        }
    }

    pub(super) fn accept_scene(&mut self, mut items: BuiltScene) -> Result<bool, JsValue> {
        let Some(reservations) =
            retained_model_indices(&items.objects, &self.objects, &self.batches)
        else {
            return Ok(false);
        };
        self.legends = match self
            .upload_legends(items.legend_atlas, items.legend_decals.unwrap_or_default())
        {
            Ok(batch) => batch,
            Err(error) => {
                web_sys::console::warn_2(
                    &JsValue::from_str("Skipping keycap legends after scene upload failure:"),
                    &error,
                );
                None
            }
        };
        self.focused_ids.clear();
        let taken_objects = std::mem::take(&mut self.objects);
        let mut previous_batches = std::mem::take(&mut self.batches);
        let was_empty = taken_objects.is_empty() && previous_batches.is_empty();
        let mut previous: Vec<Option<RenderObject>> = taken_objects.into_iter().map(Some).collect();
        // Resolve retained batch members back into full SceneObjects so they can
        // re-batch (and hit the batch geometry cache when all members match).
        let mut retained: HashMap<usize, RenderObject> = HashMap::new();
        for (slot, target) in reservations {
            match target {
                RetainedTarget::Object(index) => {
                    if let Some(old) = previous[index].take() {
                        retained.insert(slot, old);
                    }
                }
                RetainedTarget::BatchMember(b_idx, m_idx) => {
                    let placeholder = std::mem::replace(
                        &mut items.objects[slot],
                        empty_object_for_batch_restore(),
                    );
                    items.objects[slot] =
                        previous_batches[b_idx].extract_retained_scene_object(m_idx, placeholder);
                }
            }
        }
        // Index previous unbatched uploads by id so reuse is O(1) per object.
        let mut previous_by_id: HashMap<String, Vec<usize>> =
            HashMap::with_capacity(previous.len() * 2);
        for (index, old) in previous.iter().enumerate() {
            if let Some(old) = old {
                previous_by_id
                    .entry(old.id.clone())
                    .or_default()
                    .push(index);
            }
        }

        // Partition incoming objects into unbatched items (including retained
        // objects and unique bodies) and batchable buckets keyed by material/frame.
        let mut bucket_order: Vec<BatchKey> = Vec::new();
        let mut buckets: HashMap<BatchKey, Vec<(usize, SceneObject)>> = HashMap::new();
        let mut unbatched_items: Vec<(usize, SceneObject)> = Vec::new();
        let total_slots = items.objects.len();
        for (slot, item) in items.objects.into_iter().enumerate() {
            if retained.contains_key(&slot) {
                // Keep a slot marker so `retained` renders in its exact slot.
                unbatched_items.push((slot, item));
                continue;
            }
            if let Some(key) = batch_key(&item, &items.mechanical_stack) {
                if !buckets.contains_key(&key) {
                    bucket_order.push(key.clone());
                }
                buckets.entry(key).or_default().push((slot, item));
            } else {
                unbatched_items.push((slot, item));
            }
        }

        let mut next_batches: Vec<MeshBatch> = Vec::new();
        for key in bucket_order {
            let Some(mut group) = buckets.remove(&key) else {
                continue;
            };
            if group.len() < MIN_BATCH_MEMBERS {
                unbatched_items.extend(group);
                continue;
            }
            // Split oversized batches on member boundaries to keep index sizes bounded.
            while !group.is_empty() {
                let mut chunk_verts = 0usize;
                let mut split_at = 0usize;
                for (_, item) in &group {
                    let verts = item.vertex_count();
                    if split_at > 0 && chunk_verts + verts > MAX_BATCH_VERTICES {
                        break;
                    }
                    chunk_verts += verts;
                    split_at += 1;
                }
                let rest = group.split_off(split_at);
                let chunk = std::mem::replace(&mut group, rest);
                if chunk.len() < MIN_BATCH_MEMBERS {
                    unbatched_items.extend(chunk);
                    continue;
                }
                let (chunk_slots, chunk_objects): (Vec<usize>, Vec<SceneObject>) =
                    chunk.into_iter().unzip();
                let fps: Vec<MeshFingerprint> = {
                    let _fp_span = PerfSpan::new("bs:mesh_fingerprint");
                    chunk_objects.iter().map(mesh_fingerprint).collect()
                };
                let geom_fp = compute_batch_geometry_fingerprint(&key, &chunk_objects, &fps);
                if let Some(pos) = previous_batches.iter().position(|old| {
                    old.geometry_fingerprint == geom_fp && old.members.iter().all(|m| m.active)
                }) {
                    let mut reused = previous_batches.swap_remove(pos);
                    reused.reuse_with(&self.context, key.clone(), chunk_slots, chunk_objects, fps);
                    next_batches.push(reused);
                } else {
                    next_batches.push(MeshBatch::upload(
                        &self.context,
                        &self.gl,
                        &self.line_vertex_shader,
                        key.clone(),
                        geom_fp,
                        chunk_slots,
                        chunk_objects,
                        fps,
                    ));
                }
            }
        }
        unbatched_items.sort_unstable_by_key(|(slot, _)| *slot);
        self.next_scene_order = total_slots;
        let unbatched_fps: Vec<MeshFingerprint> = {
            let _fp_span = PerfSpan::new("bs:mesh_fingerprint");
            unbatched_items
                .iter()
                .map(|(slot, item)| {
                    if retained.contains_key(slot) {
                        MeshFingerprint {
                            geometry: 0,
                            attributes: 0,
                            material: [0; 3],
                        }
                    } else {
                        mesh_fingerprint(item)
                    }
                })
                .collect()
        };

        self.objects = {
            let _upload_span = PerfSpan::new("bs:accept_upload");
            unbatched_items
                .into_iter()
                .zip(unbatched_fps)
                .map(|((slot, item), fingerprint)| {
                    if let Some(old) = retained.remove(&slot) {
                        let mut placed = accepted_placement(old, item);
                        placed.scene_order = slot;
                        return placed;
                    }
                    let reuse = previous_by_id.get_mut(item.id.as_str()).and_then(|bucket| {
                        bucket
                            .iter()
                            .rposition(|&index| {
                                previous[index].as_ref().is_some_and(|old| {
                                    old.groups == item.groups
                                        && old.fingerprint.same_upload(fingerprint)
                                })
                            })
                            .map(|position| bucket.swap_remove(position))
                            .and_then(|index| previous[index].take())
                    });
                    if let Some(mut old) = reuse {
                        update_reused_material(&self.context, &mut old, &item, fingerprint);
                        let mut placed = accepted_placement(old, item);
                        placed.scene_order = slot;
                        placed
                    } else {
                        let mut uploaded = self.upload(item, fingerprint);
                        uploaded.scene_order = slot;
                        // A changed vertex buffer can still reuse feature edges
                        // when its positions and topology match.
                        if uploaded.edges_pending
                            && let Some(bucket) = previous_by_id.get_mut(uploaded.id.as_str())
                        {
                            let hit = bucket.iter().rposition(|&index| {
                                previous[index].as_ref().is_some_and(|old| {
                                    old.edges.is_some()
                                        && old.fingerprint.geometry == fingerprint.geometry
                                        && same_precomputed_edges(
                                            &old.precomputed_edges,
                                            &uploaded.precomputed_edges,
                                        )
                                })
                            });
                            if let Some(position) = hit {
                                let index = bucket.swap_remove(position);
                                if let Some(old) = previous[index].take() {
                                    uploaded.edges = old.edges;
                                    uploaded.edges_pending = old.edges_pending;
                                }
                            }
                        }
                        uploaded
                    }
                })
                .collect()
        };
        self.batches = next_batches;
        self.revision = items.revision;
        self.board_base = items.board_base;
        self.mechanical_stack = items.mechanical_stack;
        self.transient_board = None;
        self.transient_board_fingerprint = None;
        // Single clear contract: an accepted scene drops live proxies and
        // tints with the poses (`apply_state` below restores base colours).
        self.proxies.clear();
        self.live_highlights.clear();
        self.live_preview_active = false;
        self.update_scene_bounds();
        self.apply_state();
        // Fit a renderer's first scene even when subsequent updates ask to
        // keep the camera. An explicit pose still takes priority over that
        // default, including the morph from an empty scene.
        if !items.keep_camera || (was_empty && !self.camera_placed) {
            self.fit_camera();
        } else {
            self.update_camera();
        }
        Ok(true)
    }
    pub(super) fn accept_body_patch(&mut self, input: BodyPatchInput) -> Result<bool, JsValue> {
        let mut removals: HashSet<_> = input.remove_ids.into_iter().collect();
        let stack_ranks = precompute_stack_ranks(&input.mechanical_stack);
        let mut upserts = Vec::with_capacity(input.upsert_bodies.len());
        for body in input.upsert_bodies {
            let id = body.id.clone();
            if let Some(item) = build_body_object_with_ranks(
                body,
                &input.theme,
                &input.view,
                &input.selected_layer,
                &input.hidden,
                &input.mechanical_stack,
                &stack_ranks,
            )? {
                upserts.push(item);
            } else {
                removals.insert(id);
            }
        }

        let legends_changed = if let Some(decals) = input.legend_decals {
            self.replace_patch_legends(input.legend_atlas, decals);
            true
        } else {
            false
        };
        let removed_any = self.remove_patched_bodies(&removals);
        let mut touched_ids = self.upsert_patched_bodies(upserts, &input.mechanical_stack);
        let mut batches_dropped = self.drop_inactive_batches();
        self.revision = input.revision;
        let stack_was_empty = self.mechanical_stack.is_empty();
        let stack_is_empty = input.mechanical_stack.is_empty();
        self.mechanical_stack = input.mechanical_stack;
        let was_focused = !self.focused_ids.is_empty();
        let was_live = self.live_preview_active;
        self.focused_ids.clear();
        self.clear_live_preview();

        let pcb_index = stack_index_with_ranks(&stack_ranks, "pcb");
        let pcb_explode = explode_offset(pcb_index);
        let pcb_z_delta = self.shift_patch_board_base(
            pcb_explode,
            input.pcb_z_shift,
            stack_was_empty != stack_is_empty,
        );
        let pcb_shift_matrix =
            (pcb_z_delta != 0.0).then(|| Mat4::from_translation(Vec3::new(0.0, 0.0, pcb_z_delta)));
        let pcb_explode = (pcb_index >= 0).then_some(pcb_explode);
        let mut explode_changed = self.refresh_patched_objects(
            &stack_ranks,
            pcb_explode,
            pcb_shift_matrix,
            &mut touched_ids,
        );
        let (batch_explode_changed, split_batches_dropped) = self.refresh_patched_batches(
            &stack_ranks,
            pcb_explode,
            pcb_shift_matrix,
            &mut touched_ids,
        );
        explode_changed |= batch_explode_changed;
        batches_dropped |= split_batches_dropped;

        let any_batch_mask_dirty = self.batches.iter().any(|b| b.mask_dirty);
        let bodies_changed =
            removed_any || !touched_ids.is_empty() || any_batch_mask_dirty || batches_dropped;
        let geometry_changed = bodies_changed || pcb_z_delta != 0.0;
        if geometry_changed {
            self.update_scene_bounds();
        }
        if pcb_z_delta != 0.0
            || explode_changed
            || was_focused
            || was_live
            || self.state.view == "section"
        {
            self.apply_state();
        } else if bodies_changed {
            self.apply_incremental_body_patch(&touched_ids);
        } else if legends_changed {
            self.sync_legends();
        }
        if geometry_changed || explode_changed {
            self.update_camera();
        }
        Ok(true)
    }

    fn replace_patch_legends(
        &mut self,
        atlas: Option<LegendAtlasInput>,
        decals: LegendDecalsInput,
    ) {
        self.legends = match self.upload_legends(atlas, decals) {
            Ok(batch) => batch,
            Err(error) => {
                web_sys::console::warn_2(
                    &JsValue::from_str("Skipping keycap legends after patch upload failure:"),
                    &error,
                );
                None
            }
        };
    }

    fn remove_patched_bodies(&mut self, removals: &HashSet<String>) -> bool {
        let prev_objects_len = self.objects.len();
        self.objects
            .retain(|item| item.body.is_none() || !removals.contains(&item.id));
        let mut removed_any = self.objects.len() != prev_objects_len;
        for batch in &mut self.batches {
            for member in &mut batch.members {
                if member.active && member.body.is_some() && removals.contains(&member.id) {
                    member.active = false;
                    batch.mask_dirty = true;
                    removed_any = true;
                }
            }
        }
        removed_any
    }

    fn upsert_patched_bodies(
        &mut self,
        upserts: Vec<SceneObject>,
        mechanical_stack: &[StackLayerInput],
    ) -> HashSet<String> {
        // Index body objects by id once so per-upsert matching is O(1).
        let mut body_index: HashMap<String, usize> = HashMap::with_capacity(self.objects.len());
        for (index, old) in self.objects.iter().enumerate() {
            if old.body.is_some() {
                body_index.entry(old.id.clone()).or_insert(index);
            }
        }
        // Index active batched body members by id for O(1) upsert lookup.
        let mut batch_body_index: HashMap<String, (usize, usize)> = HashMap::new();
        for (b_idx, batch) in self.batches.iter().enumerate() {
            for (m_idx, member) in batch.members.iter().enumerate() {
                if member.active && member.body.is_some() {
                    batch_body_index
                        .entry(member.id.clone())
                        .or_insert((b_idx, m_idx));
                }
            }
        }
        let mut touched_ids: HashSet<String> = HashSet::with_capacity(upserts.len());
        for item in upserts {
            let fingerprint = mesh_fingerprint(&item);
            if let Some(&index) = body_index.get(item.id.as_str()) {
                touched_ids.insert(item.id.clone());
                let same_upload = {
                    let old = &self.objects[index];
                    old.groups == item.groups && old.fingerprint.same_upload(fingerprint)
                };
                if same_upload {
                    let old = &mut self.objects[index];
                    update_reused_material(&self.context, old, &item, fingerprint);
                    old.body = item.body;
                    reconcile_precomputed_edges(old, item.precomputed_edges);
                    if item.shadow_caps.is_some() {
                        old.shadow_caps = item.shadow_caps;
                    }
                    continue;
                }
                // Same geometry, changed appearance: the fresh mesh upload
                // still carries the right colours, but the extracted edges
                // move over instead of rebuilding on the next hybrid frame.
                let mut uploaded = self.upload(item, fingerprint);
                let old = &mut self.objects[index];
                uploaded.scene_order = old.scene_order;
                if uploaded.edges_pending
                    && old.edges.is_some()
                    && old.fingerprint.geometry == fingerprint.geometry
                    && same_precomputed_edges(&old.precomputed_edges, &uploaded.precomputed_edges)
                {
                    uploaded.edges = old.edges.take();
                    uploaded.edges_pending = false;
                }
                self.objects[index] = uploaded;
            } else if let Some(&(b_idx, m_idx)) = batch_body_index.get(item.id.as_str()) {
                let can_keep_in_batch = {
                    let batch = &self.batches[b_idx];
                    let member = &batch.members[m_idx];
                    batch_key(&item, mechanical_stack).as_ref() == Some(&batch.key)
                        && member.groups == item.groups
                        && member.fingerprint.same_upload(fingerprint)
                };
                if can_keep_in_batch {
                    let member = &mut self.batches[b_idx].members[m_idx];
                    member.body = item.body;
                } else {
                    let order = self.batches[b_idx].members[m_idx].scene_order;
                    self.batches[b_idx].members[m_idx].active = false;
                    self.batches[b_idx].mask_dirty = true;
                    touched_ids.insert(item.id.clone());
                    let mut uploaded = self.upload(item, fingerprint);
                    uploaded.scene_order = order;
                    self.objects.push(uploaded);
                }
            } else {
                touched_ids.insert(item.id.clone());
                let mut uploaded = self.upload(item, fingerprint);
                uploaded.scene_order = self.next_scene_order;
                self.next_scene_order += 1;
                self.objects.push(uploaded);
            }
        }
        touched_ids
    }

    fn drop_inactive_batches(&mut self) -> bool {
        let before_batches = self.batches.len();
        self.batches
            .retain(|batch| batch.members.iter().any(|m| m.active));
        self.batches.len() != before_batches
    }

    fn shift_patch_board_base(
        &mut self,
        pcb_explode: f32,
        pcb_z_shift: Option<f32>,
        stack_presence_changed: bool,
    ) -> f32 {
        let stack_is_empty = self.mechanical_stack.is_empty();
        let mut pcb_z_delta = 0.0_f32;
        if let Some(base) = &mut self.board_base {
            base.explode = pcb_explode;
            let next_z_shift = if let Some(shift) = pcb_z_shift.filter(|v| v.is_finite()) {
                shift
            } else if stack_presence_changed {
                if stack_is_empty { 0.0 } else { -base.thickness }
            } else {
                base.pcb_z_shift
            };
            if next_z_shift != base.pcb_z_shift {
                pcb_z_delta = next_z_shift - base.pcb_z_shift;
                base.pcb_z_shift = next_z_shift;
                base.pcb_transform =
                    base.pcb_transform * Mat4::from_translation(Vec3::new(0.0, 0.0, pcb_z_delta));
            }
        }
        pcb_z_delta
    }

    fn refresh_patched_objects(
        &mut self,
        stack_ranks: &HashMap<String, i32>,
        pcb_explode: Option<f32>,
        pcb_shift_matrix: Option<Mat4>,
        touched_ids: &mut HashSet<String>,
    ) -> bool {
        let mut explode_changed = false;
        for object in &mut self.objects {
            if let Some(delta) = pcb_shift_matrix
                && object.pcb_placed
            {
                object.base_transform = object.base_transform * delta;
            }
            if let Some(body) = &object.body {
                let prev_groups = object.groups.clone();
                refresh_body_groups(&object.id, body, &mut object.groups, &self.mechanical_stack);
                if object.groups != prev_groups {
                    touched_ids.insert(object.id.clone());
                }
            }
            let next_explode = object_explode_with_ranks(
                stack_ranks,
                &object.id,
                &object.groups,
                object.body.as_ref(),
                pcb_explode,
            );
            if object.explode != next_explode {
                object.explode = next_explode;
                explode_changed = true;
            }
        }
        explode_changed
    }

    fn refresh_patched_batches(
        &mut self,
        stack_ranks: &HashMap<String, i32>,
        pcb_explode: Option<f32>,
        pcb_shift_matrix: Option<Mat4>,
        touched_ids: &mut HashSet<String>,
    ) -> (bool, bool) {
        let mut explode_changed = false;
        let mut promoted_from_batches: Vec<RenderObject> = Vec::new();
        for batch in &mut self.batches {
            if let Some(delta) = pcb_shift_matrix
                && batch.pcb_placed
            {
                batch.base_transform = batch.base_transform * delta;
                batch.render_object.base_transform = batch.base_transform;
            }
            let (batch_target_explode, split_indices) = batch
                .refresh_member_groups_and_plan_splits(
                    &self.mechanical_stack,
                    stack_ranks,
                    pcb_explode,
                );
            if !split_indices.is_empty() {
                let batch_lines = batch.render_object.lines.as_ref().map(|l| &l.geometry);
                for (m_idx, member_explode) in split_indices {
                    let member = &mut batch.members[m_idx];
                    member.active = false;
                    let mut promoted = build_member_override(
                        &self.context,
                        &batch_lines,
                        member,
                        &batch.positions,
                        &batch.normals,
                        batch.colors.as_deref(),
                        &batch.all_indices,
                        &batch.all_triangles,
                        &batch.all_lines,
                        batch.all_edge_segments.as_deref(),
                        batch.edge_ranges.get(m_idx),
                        batch.base_transform,
                        batch.pcb_placed,
                        member_explode,
                        batch.base_color,
                        batch.roughness,
                        batch.metallic,
                        batch.has_vertex_colors,
                    );
                    if member_explode != batch.explode {
                        explode_changed = true;
                    }
                    touched_ids.insert(promoted.id.clone());
                    promoted.visible = object_visible(&promoted, &self.state, &self.focused_ids);
                    promoted_from_batches.push(promoted);
                }
                batch.mask_dirty = true;
            }
            if let Some(next_explode) = batch_target_explode
                && batch.explode != next_explode
            {
                batch.explode = next_explode;
                batch.render_object.explode = next_explode;
                explode_changed = true;
            }
        }
        let batches_dropped = if promoted_from_batches.is_empty() {
            false
        } else {
            self.objects.extend(promoted_from_batches);
            self.drop_inactive_batches()
        };
        (explode_changed, batches_dropped)
    }

    fn apply_incremental_body_patch(&mut self, touched_ids: &HashSet<String>) {
        {
            let _edges_span = PerfSpan::new("bs:apply_state_edges");
            let clip = self.section_clip;
            for item in &mut self.objects {
                if touched_ids.contains(&item.id) {
                    item.visible = object_visible(item, &self.state, &self.focused_ids);
                    ensure_edges(&self.context, &self.edge_template, item, &self.state, true);
                    let highlight = self.live_highlights.get(&item.id).copied();
                    apply_object_state(item, &self.state, &self.focused_ids, clip, highlight);
                }
            }
            for batch in &mut self.batches {
                if batch.mask_dirty {
                    batch.mask_dirty = false;
                    batch.apply_state(
                        &self.context,
                        &self.edge_template,
                        &self.state,
                        &self.focused_ids,
                        clip,
                        &self.live_highlights,
                        true,
                    );
                }
            }
        }
        self.sync_legends();
        {
            let _shadows_span = PerfSpan::new("bs:apply_state_shadows");
            self.update_shadows();
        }
    }

    fn update_scene_bounds(&mut self) {
        let unbatched = self.objects.iter().flat_map(|o| {
            let base = o.base_transform;
            o.local_aabb.into_iter().flat_map(move |(min, max)| {
                aabb_corners(min, max)
                    .into_iter()
                    .map(move |corner| (base * corner.extend(1.0)).truncate())
            })
        });
        let batched = self.batches.iter().flat_map(|b| {
            let base = b.base_transform;
            let all_active = b.members.iter().all(|m| m.active);
            let full = if all_active { b.full_aabb } else { None };
            full.into_iter()
                .flat_map(move |(min, max)| {
                    aabb_corners(min, max)
                        .into_iter()
                        .map(move |corner| (base * corner.extend(1.0)).truncate())
                })
                .chain(
                    (!all_active)
                        .then(|| {
                            b.members.iter().filter(|m| m.active).flat_map(move |m| {
                                m.local_aabb.into_iter().flat_map(move |(min, max)| {
                                    aabb_corners(min, max)
                                        .into_iter()
                                        .map(move |corner| (base * corner.extend(1.0)).truncate())
                                })
                            })
                        })
                        .into_iter()
                        .flatten(),
                )
        });
        let (low, high) = bounds_of(unbatched.chain(batched));
        if low.x.is_finite() {
            self.bounds_center = (low + high) / 2.0;
            self.bounds_radius = ((high - low).magnitude() / 2.0).max(0.1);
        }
    }

    /// The scene objects as currently displayed: while a transient live board is
    /// present it stands in for the accepted board body and its print layers
    /// (copper/mask/silkscreen are clipped to the old outline and would overhang a
    /// shrinking hull). Without one the accepted board, copper, mask and silkscreen
    /// stay as-is; batched print layers have no per-part identity, so they refresh
    /// on the next accepted scene while models and keycaps follow a drag live.
    pub(super) fn scene_objects(&self) -> impl Iterator<Item = &RenderObject> {
        displayed_objects(&self.objects, self.transient_board.as_deref())
    }

    pub(super) fn visible_objects(&self) -> impl Iterator<Item = &RenderObject> + Clone {
        visible_scene_objects(
            &self.objects,
            &self.batches,
            self.transient_board.as_deref(),
        )
    }

    pub(super) fn pickable_objects(&self) -> impl Iterator<Item = &RenderObject> {
        displayed_objects(&self.objects, self.transient_board.as_deref())
            .filter(|o| o.visible && o.id != "pcb-selection")
            .chain(
                self.batches
                    .iter()
                    .flat_map(|b| b.overrides.values())
                    .filter(|o| o.visible),
            )
    }

    pub(super) fn focused_bounds(&self) -> (Vec3, Vec3) {
        let unbatched = self
            .visible_objects()
            .filter(|object| self.focused_ids.contains(&object.id))
            .flat_map(|object| {
                let offset = exploded_view_offset(
                    &self.state.view,
                    object.explode,
                    self.state.explode_amount,
                );
                let world = object.world_transform();
                object.local_aabb.into_iter().flat_map(move |(min, max)| {
                    aabb_corners(min, max).into_iter().map(move |corner| {
                        (world * corner.extend(1.)).truncate() + Vec3::new(0., 0., offset)
                    })
                })
            });
        let batched = self.batches.iter().flat_map(|batch| {
            let offset =
                exploded_view_offset(&self.state.view, batch.explode, self.state.explode_amount);
            let base = batch.base_transform;
            batch
                .members
                .iter()
                .filter(|m| m.visible && !m.needs_override && self.focused_ids.contains(&m.id))
                .flat_map(move |m| {
                    let world = m.pose * base;
                    m.local_aabb.into_iter().flat_map(move |(min, max)| {
                        aabb_corners(min, max).into_iter().map(move |corner| {
                            (world * corner.extend(1.)).truncate() + Vec3::new(0., 0., offset)
                        })
                    })
                })
        });
        bounds_of(unbatched.chain(batched))
    }

    /// Set each scene and proxy object's live pose (`None` returns it to the
    /// accepted/authored placement) and sync only changed transforms.
    pub(super) fn set_object_poses(&mut self, pose_for: impl Fn(&str) -> Option<Mat4>) {
        let mut changed = false;
        for item in self.objects.iter_mut().chain(&mut self.proxies) {
            let next = pose_for(&item.id).unwrap_or_else(Mat4::identity);
            if item.pose != next {
                item.pose = next;
                sync_transform(item, &self.state);
                changed |= scene::is_keycap_body_id(&item.id);
            }
        }
        for batch in &mut self.batches {
            let mut batch_pose_changed = false;
            for member in &mut batch.members {
                if !member.active {
                    continue;
                }
                let next = pose_for(&member.id).unwrap_or_else(Mat4::identity);
                if member.pose != next {
                    member.pose = next;
                    batch_pose_changed = true;
                    changed |= batch.is_keycap && scene::is_keycap_body_id(&member.id);
                }
            }
            if batch_pose_changed {
                batch.apply_state(
                    &self.context,
                    &self.edge_template,
                    &self.state,
                    &self.focused_ids,
                    self.section_clip,
                    &self.live_highlights,
                    false,
                );
            }
        }
        if changed {
            self.sync_legends();
        }
    }

    /// Return every scene object to its accepted placement and drop the
    /// transient board, live proxies and highlight tints together — the
    /// single clear path shared by `null`, `setScene` and `resetView`.
    pub(super) fn clear_live_preview(&mut self) {
        self.set_object_poses(|_| None);
        self.transient_board = None;
        self.transient_board_fingerprint = None;
        self.proxies.clear();
        // Nothing to un-tint when no highlight was ever applied (Layout
        // drags stay at zero tint overhead).
        if !self.live_highlights.is_empty() {
            self.live_highlights.clear();
            self.refresh_live_tints();
        }
        self.live_preview_active = false;
    }

    /// Swap in a validated proxy set, reusing the GPU upload of any proxy
    /// whose mesh fingerprint is unchanged (so resending the gesture's
    /// proxies each frame still uploads once).
    pub(super) fn replace_proxies(&mut self, objects: Vec<SceneObject>) {
        let mut previous = std::mem::take(&mut self.proxies);
        self.proxies = objects
            .into_iter()
            .map(|object| {
                let fingerprint = mesh_fingerprint(&object);
                if let Some(index) = previous
                    .iter()
                    .position(|old| old.id == object.id && old.fingerprint == fingerprint)
                {
                    let mut old = previous.swap_remove(index);
                    old.explode = object.explode;
                    old
                } else {
                    let mut uploaded = self.upload(object, fingerprint);
                    uploaded.groups = vec!["LiveProxies".into()];
                    uploaded
                }
            })
            .collect();
        for item in &mut self.proxies {
            item.visible = object_visible(item, &self.state, &self.focused_ids);
            ensure_edges(&self.context, &self.edge_template, item, &self.state, false);
            let highlight = self.live_highlights.get(&item.id).copied();
            apply_object_state(
                item,
                &self.state,
                &self.focused_ids,
                self.section_clip,
                highlight,
            );
        }
    }

    /// Apply current display state only to interactive editing handles without
    /// scanning scene objects, updating section planes, or rebuilding shadows.
    pub(super) fn apply_handle_state(&mut self) {
        for item in &mut self.handles {
            item.visible = object_visible(item, &self.state, &self.focused_ids);
            ensure_edges(&self.context, &self.edge_template, item, &self.state, false);
            let highlight = self.live_highlights.get(&item.id).copied();
            apply_object_state(
                item,
                &self.state,
                &self.focused_ids,
                self.section_clip,
                highlight,
            );
        }
    }

    /// Re-apply colours/clip/transforms under the current tint set without
    /// rescanning the scene for the section plane (per-frame tint updates).
    pub(super) fn refresh_live_tints(&mut self) {
        for item in self
            .objects
            .iter_mut()
            .chain(self.transient_board.iter_mut().flatten())
            .chain(&mut self.proxies)
        {
            let highlight = self.live_highlights.get(&item.id).copied();
            apply_object_state(
                item,
                &self.state,
                &self.focused_ids,
                self.section_clip,
                highlight,
            );
        }
        for batch in &mut self.batches {
            batch.apply_state(
                &self.context,
                &self.edge_template,
                &self.state,
                &self.focused_ids,
                self.section_clip,
                &self.live_highlights,
                false,
            );
        }
    }

    /// Re-tessellate the board body and selection stroke for a live outline,
    /// reusing them while the outline is unchanged.
    pub(super) fn set_transient_board(
        &mut self,
        outline: TransientBoardOutlineInput,
    ) -> Result<(), JsValue> {
        let Some(base) = self.board_base.as_ref() else {
            self.transient_board = None;
            self.transient_board_fingerprint = None;
            return Ok(());
        };
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        self.state.theme.hash(&mut hash);
        outline.keep_holes.hash(&mut hash);
        for contour in &outline.contours {
            contour.hole.hash(&mut hash);
            contour.points.len().hash(&mut hash);
            for point in &contour.points {
                point.map(f32::to_bits).hash(&mut hash);
            }
        }
        let fingerprint = hash.finish();
        if self.transient_board_fingerprint == Some(fingerprint) {
            return Ok(());
        }
        let mut contour_refs = outline
            .contours
            .iter()
            .map(ContourInput::as_board_contour)
            .collect::<Vec<_>>();
        if outline.keep_holes {
            boardstudio_board_mesh::append_retained_drills(&mut contour_refs, &base.holes);
        }
        let mut built = BuiltScene::empty();
        let (body_mesh, cap_index_count) = board_body_mesh(
            &contour_refs,
            base.thickness,
            base.pcb_transform,
            &base.board_style,
            &self.state.theme,
        )?;
        push_data(&mut built, "pcb", body_mesh, BOARD_BODY_COLOR, 0.78, 0.0);
        if let Some(body) = built.objects.last_mut() {
            body.shadow_caps = BoardShadowCaps::from_cpu_mesh(&body.mesh, cap_index_count);
        }
        for stroke in board_selection_meshes(&outline.contours, base.thickness, base.pcb_transform)?
        {
            push_data(
                &mut built,
                "pcb-selection",
                stroke,
                board_selection_color(&self.state.theme),
                0.45,
                0.15,
            );
        }
        let explode = base.explode;
        let mut objects = built
            .objects
            .into_iter()
            .map(|mut object| {
                object.groups.push("PCB".into());
                object.explode = explode;
                let fingerprint = mesh_fingerprint(&object);
                self.upload(object, fingerprint)
            })
            .collect::<Vec<_>>();
        for item in &mut objects {
            item.visible = object_visible(item, &self.state, &self.focused_ids);
            ensure_edges(&self.context, &self.edge_template, item, &self.state, true);
            let highlight = self.live_highlights.get(&item.id).copied();
            apply_object_state(
                item,
                &self.state,
                &self.focused_ids,
                self.section_clip,
                highlight,
            );
        }
        self.transient_board = Some(objects);
        self.transient_board_fingerprint = Some(fingerprint);
        Ok(())
    }

    pub(super) fn section_equation(&self) -> (Vec4, Vec3, f32) {
        let standalone = displayed_objects(&self.objects, self.transient_board.as_deref())
            .filter(|o| o.visible)
            .filter_map(|object| Some((object.world_transform(), object.local_aabb?)));
        let batched = self.batches.iter().flat_map(|batch| {
            let base = batch.base_transform;
            batch
                .members
                .iter()
                .filter(|member| member.visible)
                .filter_map(move |member| Some((member.pose * base, member.local_aabb?)))
        });
        let (mut low, mut high) =
            bounds_of(standalone.chain(batched).flat_map(|(world, (min, max))| {
                aabb_corners(min, max)
                    .into_iter()
                    .map(move |corner| (world * corner.extend(1.)).truncate())
            }));
        if !low.x.is_finite() {
            low = Vec3::new(-1., -1., -1.);
            high = -low;
        }
        let (equation, center) = section_location(
            [low.x, low.y, low.z],
            [high.x, high.y, high.z],
            &self.state.section_plane,
            self.state.section_position,
        );
        (
            Vec4::new(equation[0], equation[1], equation[2], equation[3]),
            Vec3::new(center[0], center[1], center[2]),
            (high - low).magnitude() * 0.6,
        )
    }
    pub(super) fn apply_state(&mut self) {
        self.apply_state_inner(true);
    }

    /// Same visibility/colour/edge refresh as `apply_state` without touching
    /// shadow maps: selection- and colour-only `setState` packets keep cached
    /// uploads.
    pub(super) fn apply_state_no_shadows(&mut self) {
        self.apply_state_inner(false);
    }

    fn has_any_renderables(&self) -> bool {
        !self.objects.is_empty()
            || !self.batches.is_empty()
            || !self.handles.is_empty()
            || self.transient_board.is_some()
            || !self.proxies.is_empty()
    }

    fn apply_state_inner(&mut self, update_shadows: bool) {
        let dark = self.state.theme == "dark";
        self.ambient.intensity = if dark { 0.28 } else { 0.36 };
        self.light.intensity = if dark { 1.95 } else { 2.35 };
        self.fill.intensity = if dark { 0.48 } else { 0.58 };
        self.rim.intensity = if dark { 0.58 } else { 0.45 };
        self.ground.apply_theme(
            &self.state.theme,
            &self.state.view,
            self.state.explode_amount,
        );
        if !self.has_any_renderables() {
            self.section_clip = None;
            self.sync_legends();
            if update_shadows {
                self.state_dirty = false;
                if self.directional_shadow_key.is_some()
                    || self.desired_directional_shadow_key.is_some()
                    || self.ground.has_scene_shadow()
                {
                    self.update_shadows();
                }
            }
            return;
        }
        if update_shadows {
            self.state_dirty = false;
        }
        for item in self
            .objects
            .iter_mut()
            .chain(&mut self.handles)
            .chain(self.transient_board.iter_mut().flatten())
            .chain(&mut self.proxies)
        {
            item.visible = object_visible(item, &self.state, &self.focused_ids);
        }
        for batch in &mut self.batches {
            batch.update_member_visibility(&self.state, &self.focused_ids);
        }
        let clip = if self.state.view == "section" {
            let (equation, center, radius) = self.section_equation();
            let rotation = match self.state.section_plane.as_str() {
                "XY" => Mat4::identity(),
                "XZ" => Mat4::from_angle_x(three_d::degrees(90.)),
                _ => Mat4::from_angle_y(three_d::degrees(90.)),
            };
            self.section_plane.geometry.set_transformation(
                Mat4::from_translation(center) * rotation * Mat4::from_scale(radius),
            );
            Some(equation)
        } else {
            None
        };
        self.section_clip = clip;
        {
            let _edges_span = PerfSpan::new("bs:apply_state_edges");
            for item in self
                .objects
                .iter_mut()
                .chain(self.transient_board.iter_mut().flatten())
            {
                ensure_edges(&self.context, &self.edge_template, item, &self.state, true);
                let highlight = self.live_highlights.get(&item.id).copied();
                apply_object_state(item, &self.state, &self.focused_ids, clip, highlight);
            }
            for batch in &mut self.batches {
                batch.apply_state(
                    &self.context,
                    &self.edge_template,
                    &self.state,
                    &self.focused_ids,
                    clip,
                    &self.live_highlights,
                    false,
                );
            }
            for item in self.handles.iter_mut().chain(&mut self.proxies) {
                ensure_edges(&self.context, &self.edge_template, item, &self.state, false);
                let highlight = self.live_highlights.get(&item.id).copied();
                apply_object_state(item, &self.state, &self.focused_ids, clip, highlight);
            }
        }
        self.sync_legends();
        if update_shadows {
            let _shadows_span = PerfSpan::new("bs:apply_state_shadows");
            self.update_shadows();
        }
    }

    pub(super) fn update_shadows(&mut self) {
        // The light's depth material has no section clip, so it would include
        // geometry removed by the section plane.
        let shadows_visible = !self.live_preview_active
            && self.state.view != "section"
            && self.state.mode != "wireframe";
        self.ground.set_shadow_visible(shadows_visible);
        if self.live_preview_active {
            self.light.clear_shadow_map();
            self.directional_shadow_key = None;
            self.desired_directional_shadow_key = None;
            self.directional_shadow_dirty = false;
            return;
        }
        for batch in &mut self.batches {
            if batch.triangles_dirty {
                batch.sync_active_triangles();
            }
        }

        // Collect casters once into scratch storage; the fingerprints, ground
        // update and directional map below used to re-walk the scene each time.
        let casters = shadow_casters(
            &self.objects,
            &self.batches,
            self.transient_board.as_deref(),
        );
        let world_key = caster_fingerprint(casters.iter().copied());
        let contact_key = contact_shadow_fingerprint(casters.iter().copied());
        // The contact-shadow raster stays synchronous (its rebuild counter is
        // pinned by renderer tests); only the 1024px directional depth pass
        // defers to the next `render()` so `patchBodies` never blocks on it.
        self.ground.update(
            casters.iter().copied(),
            world_key,
            contact_key,
            shadows_visible,
        );

        let key = (shadows_visible && !casters.is_empty()).then(|| {
            let direction: [f32; 3] = self.light.direction.into();
            let mut hash = std::collections::hash_map::DefaultHasher::new();
            (world_key, direction.map(f32::to_bits)).hash(&mut hash);
            hash.finish()
        });
        self.desired_directional_shadow_key = key;
        if key != self.directional_shadow_key {
            self.light.clear_shadow_map();
            self.directional_shadow_key = None;
            self.directional_shadow_dirty = key.is_some();
        }
    }

    /// Depth pass deferred out of `update_shadows`: at most one 1024px shadow
    /// render per visible frame, coalescing `resetView + setScene + fit +
    /// setState` storms that used to block `patchBodies` for ~537 ms.
    pub(super) fn flush_directional_shadow(&mut self) {
        if !self.directional_shadow_dirty {
            return;
        }
        self.directional_shadow_dirty = false;
        let desired = self.desired_directional_shadow_key;
        if desired == self.directional_shadow_key {
            return;
        }
        // Converge the GPU map to the desired key: `resetView` clears to no
        // map, scene/state packets regenerate exactly one 1024px depth pass.
        self.light.clear_shadow_map();
        self.directional_shadow_key = desired;
        if desired.is_some() {
            for batch in &mut self.batches {
                if batch.triangles_dirty {
                    batch.sync_active_triangles();
                }
            }
            let casters = shadow_casters(
                &self.objects,
                &self.batches,
                self.transient_board.as_deref(),
            );
            let _ = self
                .light
                .generate_shadow_map(1024, casters.iter().map(|o| &o.object.geometry));
        }
    }
    pub(super) fn ray(&self, x: f32, y: f32) -> (Vec3, Vec3) {
        let inverse = (self.camera.projection() * self.camera.view())
            .invert()
            .unwrap_or_else(Mat4::identity);
        let point = |z| {
            let p = inverse
                * Vec4::new(
                    2. * x / self.width as f32 - 1.,
                    1. - 2. * y / self.height as f32,
                    z,
                    1.,
                );
            p.truncate() / p.w
        };
        let start = point(-1.);
        (start, (point(1.) - start).normalize())
    }
    pub(super) fn update_camera(&mut self) {
        let horizontal = self.pitch.cos();
        let direction = Vec3::new(
            self.yaw.cos() * horizontal,
            self.yaw.sin() * horizontal,
            self.pitch.sin(),
        );
        let [ux, uy, uz] = crate::math::camera_up_for_angles(self.yaw, self.pitch);
        let up = Vec3::new(ux, uy, uz);
        let radius = self.bounds_radius.max(0.1);
        let extent = radius * 1.5 + (self.target - self.bounds_center).magnitude();
        let near = (self.distance - extent).max(radius * 0.001).max(0.01);
        let far = (self.distance + extent).max(near + radius);
        self.camera = Camera::new_perspective(
            Viewport::new_at_origo(self.width, self.height),
            self.target + direction * self.distance,
            self.target,
            up,
            three_d::radians(self.fov_y_degrees.to_radians()),
            near,
            far,
        );
    }

    /// Dark line material shared by edge and wire overlays.
    fn line_material(context: &three_d::core::Context) -> PhysicalMaterial {
        let mut material = PhysicalMaterial::new_opaque(
            context,
            &CpuMaterial {
                albedo: Srgba::new(30, 42, 48, 255),
                roughness: 1.0,
                ..CpuMaterial::default()
            },
        );
        material.render_states.cull = Cull::None;
        material
    }

    pub(super) fn upload(
        &self,
        mut item: SceneObject,
        fingerprint: MeshFingerprint,
    ) -> RenderObject {
        item.materialize_template_mesh();
        let geometry = if let Some(raw) = &item.raw_mesh {
            GpuMesh::from_raw(&self.context, raw)
        } else {
            GpuMesh::new(&self.context, &item.mesh)
        };
        let print_layer = is_print_layer(&item.groups);
        let has_precomputed_edges = item.precomputed_edges.is_some();
        let mut finite_shadow_vertices = true;
        let (low, high) = if item.raw_mesh.is_some() && item.cached_fingerprint.is_some() {
            // Cached board bodies, selection strokes, and print layers have finite
            // generated vertices and no CAD lines; reuse the precomputed AABB.
            let bounds = geometry.aabb();
            (bounds.min(), bounds.max())
        } else if let Some(raw) = &item.raw_mesh {
            bounds_of(
                raw.positions
                    .iter()
                    .copied()
                    .map(Vec3::from)
                    .chain(item.lines.iter().copied())
                    .inspect(|point| {
                        finite_shadow_vertices &=
                            point.x.is_finite() && point.y.is_finite() && point.z.is_finite();
                    }),
            )
        } else if (print_layer || has_precomputed_edges) && item.cached_fingerprint.is_some() {
            // Cached PCB print layers and board bodies have finite generated
            // vertices and no CAD lines; reuse the bounds three-d just computed.
            let bounds = geometry.aabb();
            (bounds.min(), bounds.max())
        } else {
            // AABB min/max can ignore NaN, so certify finiteness during the same walk.
            bounds_of(
                mesh_positions(&item.mesh)
                    .iter()
                    .chain(&item.lines)
                    .copied()
                    .inspect(|point| {
                        finite_shadow_vertices &=
                            point.x.is_finite() && point.y.is_finite() && point.z.is_finite();
                    }),
            )
        };
        let local_aabb = low.x.is_finite().then_some((low, high));
        // CAD lines already outline the object in every mode. Print layers
        // and keycap ink have no feature outlines. Objects with analytic
        // precomputed edges only need CPU triangles on ray-pick, not on upload.
        let (triangles, edges_pending) = if let Some(raw) = &item.raw_mesh {
            if print_layer {
                (
                    RenderTriangles::PickOnly(PickMesh::Raw(Rc::clone(raw)), Default::default()),
                    false,
                )
            } else if has_precomputed_edges {
                (
                    RenderTriangles::PickOnly(PickMesh::Raw(Rc::clone(raw)), Default::default()),
                    item.lines.is_empty(),
                )
            } else {
                let triangles = raw_mesh_triangles(raw);
                let edges_pending = !triangles.is_empty() && item.lines.is_empty();
                (RenderTriangles::Ready(Rc::from(triangles)), edges_pending)
            }
        } else if print_layer {
            (
                RenderTriangles::PickOnly(PickMesh::Cpu(item.mesh.clone()), Default::default()),
                false,
            )
        } else if has_precomputed_edges {
            (
                RenderTriangles::PickOnly(PickMesh::Cpu(item.mesh.clone()), Default::default()),
                item.lines.is_empty(),
            )
        } else {
            let triangles = mesh_triangles(&item.mesh);
            let edges_pending = !triangles.is_empty() && item.lines.is_empty();
            (RenderTriangles::Ready(Rc::from(triangles)), edges_pending)
        };
        let lines = (!item.lines.is_empty()).then(|| {
            make_world_lines(
                &self.context,
                &self.gl,
                &self.line_vertex_shader,
                &item.lines,
                AxisAlignedBoundingBox::new_with_positions(&item.lines),
            )
        });
        let physical = solid_material(&self.context, &item);
        let base_color = physical.albedo;
        let material = SectionMaterial {
            physical,
            section: None,
            depth_only: false,
        };
        RenderObject {
            id: item.id,
            groups: item.groups,
            body: item.body,
            explode: item.explode,
            fingerprint,
            model: item.model,
            visible: true,
            triangles,
            pick_chunks: std::cell::OnceCell::new(),
            shadow_footprint: Default::default(),
            shadow_caps: item.shadow_caps,
            local_aabb,
            finite_shadow_vertices,
            lines,
            edges: None,
            edges_pending,
            precomputed_edges: item.precomputed_edges,
            object: Gm::new(geometry, material),
            base_transform: item.base_transform,
            pcb_placed: item.pcb_placed,
            pose: Mat4::identity(),
            handle_length: None,
            base_color,
            scene_order: 0,
        }
    }
}

fn solid_material(context: &three_d::core::Context, item: &SceneObject) -> PhysicalMaterial {
    material_from_parts(
        context,
        item.color,
        item.roughness,
        item.metallic,
        item.has_vertex_colors(),
    )
}

fn update_reused_material(
    context: &three_d::core::Context,
    old: &mut RenderObject,
    item: &SceneObject,
    fingerprint: MeshFingerprint,
) {
    if old.fingerprint.material != fingerprint.material {
        let material = solid_material(context, item);
        old.base_color = material.albedo;
        old.object.material.physical = material;
        old.fingerprint = fingerprint;
    }
}

#[derive(Clone, Copy)]
enum RetainedTarget {
    Object(usize),
    BatchMember(usize, usize),
}

fn retained_model_indices(
    next: &[SceneObject],
    previous: &[RenderObject],
    previous_batches: &[MeshBatch],
) -> Option<Vec<(usize, RetainedTarget)>> {
    if !next.iter().any(|item| item.retain_model) {
        return Some(Vec::new());
    }
    let mut by_row: HashMap<&str, Option<RetainedTarget>> = HashMap::new();
    for (index, item) in previous.iter().enumerate() {
        if let Some(model) = &item.model {
            by_row
                .entry(model.row_id.as_str())
                .and_modify(|slot| *slot = None)
                .or_insert(Some(RetainedTarget::Object(index)));
        }
    }
    for (b_idx, batch) in previous_batches.iter().enumerate() {
        for (m_idx, member) in batch.members.iter().enumerate() {
            if member.active
                && let Some(model) = &member.model
            {
                by_row
                    .entry(model.row_id.as_str())
                    .and_modify(|slot| *slot = None)
                    .or_insert(Some(RetainedTarget::BatchMember(b_idx, m_idx)));
            }
        }
    }
    next.iter()
        .enumerate()
        .filter(|(_, item)| item.retain_model)
        .map(|(slot, item)| {
            let model = item.model.as_ref()?;
            let target = by_row.remove(model.row_id.as_str())??;
            let matches = match target {
                RetainedTarget::Object(index) => {
                    let old = &previous[index];
                    old.model.as_ref() == Some(model)
                        && old.id == item.id
                        && old.groups == item.groups
                }
                RetainedTarget::BatchMember(b_idx, m_idx) => {
                    let old = &previous_batches[b_idx].members[m_idx];
                    old.model.as_ref() == Some(model)
                        && old.id == item.id
                        && old.groups == item.groups
                }
            };
            matches.then_some((slot, target))
        })
        .collect()
}

fn reconcile_precomputed_edges(old: &mut RenderObject, next: Option<BoardEdges>) {
    if !same_precomputed_edges(&old.precomputed_edges, &next) {
        old.precomputed_edges = next;
        old.edges = None;
        old.edges_pending =
            old.lines.is_none() && (old.precomputed_edges.is_some() || old.has_triangles());
    }
}

fn accepted_placement(mut old: RenderObject, item: SceneObject) -> RenderObject {
    old.explode = item.explode;
    old.body = item.body;
    old.model = item.model;
    old.base_transform = item.base_transform;
    old.pcb_placed = item.pcb_placed;
    reconcile_precomputed_edges(&mut old, item.precomputed_edges);
    if item.shadow_caps.is_some() {
        old.shadow_caps = item.shadow_caps;
    }
    // A new scene is the accepted placement; live poses never carry over.
    old.pose = Mat4::identity();
    old
}

pub(super) fn shows_all_edges(state: &DisplayState) -> bool {
    matches!(state.mode.as_str(), "hybrid" | "wireframe") || state.show_hidden
}

pub(super) fn displays_edges(
    item: &RenderObject,
    state: &DisplayState,
    is_scene_object: bool,
) -> bool {
    // Wireframe always shows edges; an explicitly selected body shows its own.
    if state.mode == "wireframe" {
        return true;
    }
    if is_scene_object && !state.selected_layer.is_empty() && item.id == state.selected_layer {
        return true;
    }
    // Curved sculpted keycap bodies have no meaningful crease edges: skip
    // their extraction in hybrid mode (42 Cherry keycaps dominate edge time).
    if state.mode == "hybrid"
        && (super::scene::is_keycap_body_id(&item.id) || item.groups.iter().any(|g| g == "Keycaps"))
    {
        return false;
    }
    shows_all_edges(state)
}

fn ensure_edges(
    context: &three_d::core::Context,
    template: &Rc<EdgeTemplate>,
    item: &mut RenderObject,
    state: &DisplayState,
    is_scene_object: bool,
) {
    if !item.visible || !item.edges_pending || !displays_edges(item, state, is_scene_object) {
        return;
    }
    let _edges_span = PerfSpan::new("bs:body_edges");
    item.edges_pending = false;
    let edge_instances = match &item.precomputed_edges {
        Some(edges) => {
            if edges.starts.is_empty() {
                return;
            }
            EdgeInstances::from_split(
                context,
                template,
                &edges.starts,
                &edges.ends,
                edges.bounds.or(item.local_aabb),
            )
        }
        None => {
            let generated = edge_segments_from_triangles(item.triangles());
            if generated.is_empty() {
                return;
            }
            EdgeInstances::new(context, template, &generated, item.local_aabb)
        }
    };
    let edge_material = Renderer::line_material(context);
    item.edges = Some(Gm::new(
        edge_instances,
        SectionMaterial {
            physical: edge_material,
            section: None,
            depth_only: false,
        },
    ));
}

fn displayed_objects<'a>(
    objects: &'a [RenderObject],
    transient: Option<&'a [RenderObject]>,
) -> impl Iterator<Item = &'a RenderObject> + Clone {
    objects
        .iter()
        .filter(move |o| {
            transient.is_none() || !(is_board_body(&o.id, &o.groups) || is_print_layer(&o.groups))
        })
        .chain(transient.into_iter().flatten())
}

fn visible_scene_objects<'a>(
    objects: &'a [RenderObject],
    batches: &'a [MeshBatch],
    transient: Option<&'a [RenderObject]>,
) -> impl Iterator<Item = &'a RenderObject> + Clone {
    displayed_objects(objects, transient)
        .filter(|o| o.visible)
        .chain(
            batches
                .iter()
                .filter(|b| b.render_object.visible)
                .map(|b| &b.render_object),
        )
        .chain(
            batches
                .iter()
                .flat_map(|b| b.overrides.values())
                .filter(|o| o.visible),
        )
}

/// Meshes that cast the directional/contact shadows: visible triangle meshes
/// excluding the selection stroke, batched print layers and keycap legends.
fn shadow_casters<'a>(
    objects: &'a [RenderObject],
    batches: &'a [MeshBatch],
    transient: Option<&'a [RenderObject]>,
) -> Vec<&'a RenderObject> {
    visible_scene_objects(objects, batches, transient)
        .filter(|o| o.id != "pcb-selection" && !is_print_layer(&o.groups) && o.has_triangles())
        .collect()
}

fn caster_fingerprint<'a>(casters: impl Iterator<Item = &'a RenderObject>) -> u64 {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    for caster in casters {
        caster.fingerprint.geometry.hash(&mut hash);
        let transform: [[f32; 4]; 4] = caster.object.geometry.transformation().into();
        transform.map(|col| col.map(f32::to_bits)).hash(&mut hash);
    }
    hash.finish()
}

/// Fingerprint of caster geometry and unexploded poses, invariant to `explodeAmount`
/// Z shifts so contact-shadow rasterization does not rerun on slider ticks.
fn contact_shadow_fingerprint<'a>(casters: impl Iterator<Item = &'a RenderObject>) -> u64 {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    for caster in casters {
        caster.fingerprint.geometry.hash(&mut hash);
        let pose: [[f32; 4]; 4] = caster.world_transform().into();
        pose.map(|col| col.map(f32::to_bits)).hash(&mut hash);
    }
    hash.finish()
}

/// Place `item` at its exploded-view offset times its live pose and base transform.
fn sync_transform(item: &mut RenderObject, state: &DisplayState) {
    let transform = Mat4::from_translation(Vec3::new(
        0.,
        0.,
        exploded_view_offset(&state.view, item.explode, state.explode_amount),
    )) * item.world_transform();
    item.object.geometry.set_transformation(transform);
    if let Some(edges) = &mut item.edges {
        edges.geometry.set_transformation(transform);
    }
    if let Some(lines) = &mut item.lines {
        lines.geometry.transformation = transform;
    }
}

fn object_visible(item: &RenderObject, state: &DisplayState, focused_ids: &[String]) -> bool {
    member_visible(&item.id, &item.groups, state, focused_ids)
}

fn member_visible(
    id: &str,
    groups: &[String],
    state: &DisplayState,
    focused_ids: &[String],
) -> bool {
    if id == "pcb-selection"
        && state.selected_layer != "pcb"
        && !focused_ids.iter().any(|f| f == id)
    {
        return false;
    }
    focused_ids.iter().any(|f| f == id)
        || !state.hidden.iter().any(|g| {
            g == "Assembly"
                || g == id
                || groups.contains(g)
                || (g == "Gaskets"
                    && (id.starts_with("gasket:") || id.starts_with("gasket-handle:")))
                || (id.starts_with("gasket-handle:")
                    && g == &format!("{}:lower", id.replacen("gasket-handle:", "gasket:", 1)))
        })
}

fn resolve_albedo(
    id: &str,
    groups: &[String],
    base_color: Srgba,
    state: &DisplayState,
    highlight: Option<Srgba>,
) -> (Srgba, bool) {
    let color = if state.colors.is_empty() {
        None
    } else {
        state
            .colors
            .get(id)
            .or_else(|| groups.iter().find_map(|group| state.colors.get(group)))
            .or_else(|| {
                id.starts_with("gasket:")
                    .then(|| state.colors.get("Gaskets"))
                    .flatten()
            })
    };
    let albedo = color
        .and_then(|value| hex_rgb(value))
        .map(|rgb| Srgba::new(rgb[0], rgb[1], rgb[2], base_color.a))
        .unwrap_or(base_color);
    let viewer_selected = !state.selected_ids.is_empty()
        && state
            .selected_ids
            .iter()
            .any(|sel| sel == id || groups.iter().any(|g| g == sel));
    let final_albedo = if let Some(tint) = highlight {
        tint
    } else if viewer_selected {
        selection_tint(albedo, &state.theme)
    } else {
        albedo
    };
    (final_albedo, viewer_selected)
}

fn batch_key(item: &SceneObject, mechanical_stack: &[StackLayerInput]) -> Option<BatchKey> {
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
    let kind = if item.body.is_some() && scene::is_keycap_body_id(&item.id) {
        BatchKind::KeycapBody
    } else if item.body.is_some()
        && !item.id.starts_with("gasket:")
        && !mechanical_stack.iter().any(|layer| layer.id == item.id)
    {
        BatchKind::ComponentBody
    } else if item.model.is_some() {
        BatchKind::LoadedModel
    } else {
        return None;
    };
    let c = item.color;
    let cols: [[f32; 4]; 4] = item.base_transform.into();
    Some(BatchKey {
        kind,
        color: [c.r, c.g, c.b, c.a],
        roughness_bits: item.roughness.to_bits(),
        metallic_bits: item.metallic.to_bits(),
        has_vertex_colors: item.has_vertex_colors(),
        has_lines: item.line_count() > 0,
        has_models_group: item.groups.iter().any(|g| g == "Models"),
        is_keycap: scene::is_keycap_body_id(&item.id) || item.groups.iter().any(|g| g == "Keycaps"),
        explode_bits: item.explode.to_bits(),
        pcb_placed: item.pcb_placed,
        base_transform: cols.map(|col| col.map(f32::to_bits)),
    })
}

fn compute_batch_geometry_fingerprint(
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

fn material_from_parts(
    context: &three_d::core::Context,
    color: Srgba,
    roughness: f32,
    metallic: f32,
    has_vertex_colors: bool,
) -> PhysicalMaterial {
    let cpu = CpuMaterial {
        albedo: if has_vertex_colors {
            Srgba::WHITE
        } else {
            color
        },
        roughness,
        metallic,
        ..CpuMaterial::default()
    };
    let mut material = if color.a < 255 {
        PhysicalMaterial::new_transparent(context, &cpu)
    } else {
        PhysicalMaterial::new_opaque(context, &cpu)
    };
    material.render_states.cull = Cull::Back;
    material
}

fn make_world_lines(
    context: &three_d::core::Context,
    gl: &WebGl2RenderingContext,
    vertex_shader: &str,
    points: &[Vec3],
    aabb: AxisAlignedBoundingBox,
) -> Gm<WorldLines, SectionMaterial> {
    let normals = vec![Vec3::new(0.0, 0.0, 1.0); points.len()];
    let line_material = Renderer::line_material(context);
    Gm::new(
        WorldLines {
            context: context.clone(),
            gl: gl.clone(),
            positions: VertexBuffer::new_with_data(context, points),
            normals: VertexBuffer::new_with_data(context, &normals),
            vertex_count: points.len() as u32,
            aabb,
            transformation: Mat4::identity(),
            vertex_shader: vertex_shader.to_owned(),
        },
        SectionMaterial {
            physical: line_material,
            section: None,
            depth_only: false,
        },
    )
}

pub(super) fn is_rigid_or_uniform_scale(transform: Mat4) -> bool {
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
        BatchMember {
            id: item.id,
            groups: item.groups,
            body: item.body,
            model: item.model,
            template: member_template,
            fingerprint: fp,
            local_aabb,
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
        let pure_translation = !identity && super::scene::is_pure_translation(transform);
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

impl MeshBatch {
    #[allow(clippy::too_many_arguments)]
    fn upload(
        context: &three_d::core::Context,
        gl: &WebGl2RenderingContext,
        line_vertex_shader: &str,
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

        let total_verts: usize = objects.iter().map(SceneObject::vertex_count).sum();
        let total_lines: usize = objects.iter().map(SceneObject::line_count).sum();
        let mut mesh = BatchMeshData::with_capacity(total_verts, total_lines, has_vertex_colors);
        let mut members = Vec::with_capacity(objects.len());
        for ((scene_order, item), fp) in slots.into_iter().zip(objects).zip(fps) {
            members.push(mesh.append_member(scene_order, item, fp));
        }
        let BatchMeshData {
            positions,
            normals,
            colors,
            all_indices,
            all_triangles,
            all_lines,
            finite_shadow_vertices,
        } = mesh;

        let (low, high) = bounds_of(
            members
                .iter()
                .filter_map(|m| m.local_aabb)
                .flat_map(|(a, b)| [a, b]),
        );
        let full_aabb = low.x.is_finite().then_some((low, high));
        let gpu_aabb = full_aabb
            .map(|(lo, hi)| AxisAlignedBoundingBox::new_with_positions(&[lo, hi]))
            .unwrap_or(AxisAlignedBoundingBox::EMPTY);
        let geometry = GpuMesh::from_parts(
            context,
            &positions,
            Some(&normals),
            colors.as_deref(),
            &all_indices,
            gpu_aabb,
        );
        let full_lines_aabb = if all_lines.is_empty() {
            AxisAlignedBoundingBox::EMPTY
        } else {
            AxisAlignedBoundingBox::new_with_positions(&all_lines)
        };
        let lines = (!all_lines.is_empty()).then(|| {
            make_world_lines(context, gl, line_vertex_shader, &all_lines, full_lines_aabb)
        });
        let physical =
            material_from_parts(context, raw_color, roughness, metallic, has_vertex_colors);
        let base_color = physical.albedo;
        let mut groups = Vec::new();
        if key.has_models_group {
            groups.push("Models".to_owned());
        }
        if is_keycap {
            groups.push("Keycaps".to_owned());
        }
        let edges_pending = !all_triangles.is_empty() && !has_lines;
        let all_triangles: Rc<[[Vec3; 3]]> = Rc::from(all_triangles);
        let render_object = RenderObject {
            id: String::new(),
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
            finite_shadow_vertices,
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
            pcb_placed,
            pose: Mat4::identity(),
            handle_length: None,
            base_color,
            scene_order: 0,
        };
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
        }
    }

    fn refresh_member_groups_and_plan_splits(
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

    fn reuse_with(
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
                lines.geometry.positions.fill(&self.all_lines);
                lines.geometry.vertex_count = self.all_lines.len() as u32;
                lines.geometry.aabb = self.full_lines_aabb;
            }
            if let Some(edges) = &mut self.render_object.edges
                && let Some(segments) = &self.all_edge_segments
            {
                edges.geometry.update_segments(segments);
            }
            self.render_object.fingerprint.geometry = self.base_geometry_hash;
            self.render_object.shadow_footprint.borrow_mut().take();
            self.render_object.pick_chunks = std::cell::OnceCell::new();
            self.render_object.triangles = RenderTriangles::Ready(Rc::clone(&self.all_triangles));
            self.triangles_dirty = false;
        }
        self.all_default_visible = true;
    }

    fn extract_retained_scene_object(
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

    fn update_member_visibility(&mut self, state: &DisplayState, focused_ids: &[String]) {
        for m in &mut self.members {
            m.visible = m.active && member_visible(&m.id, &m.groups, state, focused_ids);
        }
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
            let mut segments = Vec::new();
            let mut ranges = Vec::with_capacity(self.members.len());
            for m in &self.members {
                let start = segments.len();
                if let Some(tpl) = &m.template
                    && is_rigid_or_uniform_scale(tpl.transform)
                {
                    let local_edges = tpl.template.local_edges();
                    if super::scene::is_pure_translation(tpl.transform) {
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

    #[allow(clippy::too_many_arguments)]
    fn apply_state(
        &mut self,
        context: &three_d::core::Context,
        edge_template: &Rc<EdgeTemplate>,
        state: &DisplayState,
        focused_ids: &[String],
        clip: Option<Vec4>,
        live_highlights: &HashMap<String, Srgba>,
        rebuild_triangles: bool,
    ) {
        let fast_uniform = state.hidden.is_empty()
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
                .all(|m| m.active && m.pose == Mat4::identity());

        if fast_uniform {
            self.render_object.visible = true;
            self.render_object.base_transform = self.base_transform;
            self.render_object.explode = self.explode;
            self.ensure_batch_edges(context, edge_template, state);
            apply_object_state(&mut self.render_object, state, focused_ids, clip, None);
            self.overrides.clear();
            return;
        }

        // General path: evaluate per-member visibility, color/selection, and pose.
        self.all_default_visible = false;
        let mut shared_groups: Vec<String> = Vec::new();
        if self.key.has_models_group {
            shared_groups.push("Models".to_owned());
        }
        if self.is_keycap {
            shared_groups.push("Keycaps".to_owned());
        }
        let (batch_albedo, batch_selected) =
            resolve_albedo("", &shared_groups, self.base_color, state, None);

        let mut next_masked = Vec::new();
        let mut any_visible = false;
        let mut all_default = true;
        for (idx, m) in self.members.iter_mut().enumerate() {
            m.visible = m.active && member_visible(&m.id, &m.groups, state, focused_ids);
            if !m.visible {
                m.excluded = true;
                m.needs_override = false;
                next_masked.push(idx);
                all_default = false;
                continue;
            }
            any_visible = true;
            let highlight = live_highlights.get(&m.id).copied();
            let (m_albedo, m_viewer_selected) =
                resolve_albedo(&m.id, &m.groups, self.base_color, state, highlight);
            let m_layer_selected = !state.selected_layer.is_empty() && m.id == state.selected_layer;
            let m_selected =
                m_viewer_selected || m_layer_selected || focused_ids.iter().any(|f| f == &m.id);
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

        if !any_visible || next_masked.len() == self.members.len() {
            self.render_object.visible = false;
            self.masked_members = next_masked;
        } else {
            self.render_object.visible = true;
            if next_masked != self.masked_members {
                self.rebuild_masked_buffers(&next_masked);
                self.masked_members = next_masked;
            }
            if rebuild_triangles && self.triangles_dirty {
                self.sync_active_triangles();
            }
            self.render_object.base_transform = self.base_transform;
            self.render_object.explode = self.explode;
            self.ensure_batch_edges(context, edge_template, state);
            apply_batch_render_object_state(
                &mut self.render_object,
                batch_albedo,
                batch_selected,
                state,
                clip,
            );
        }

        // Sync per-member overrides (only for visible moved/tinted/selected members).
        self.overrides
            .retain(|&idx, _| self.members[idx].needs_override);
        for (idx, m) in self.members.iter().enumerate() {
            if !m.needs_override {
                continue;
            }
            let ov = self.overrides.entry(idx).or_insert_with(|| {
                build_member_override(
                    context,
                    &self.render_object.lines.as_ref().map(|l| &l.geometry),
                    m,
                    &self.positions,
                    &self.normals,
                    self.colors.as_deref(),
                    &self.all_indices,
                    &self.all_triangles,
                    &self.all_lines,
                    self.all_edge_segments.as_deref(),
                    self.edge_ranges.get(idx),
                    self.base_transform,
                    self.pcb_placed,
                    self.explode,
                    self.base_color,
                    self.roughness,
                    self.metallic,
                    self.has_vertex_colors,
                )
            });
            ov.visible = true;
            ov.pose = m.pose;
            ov.base_transform = self.base_transform;
            ov.explode = self.explode;
            ensure_edges(context, edge_template, ov, state, true);
            let highlight = live_highlights.get(&ov.id).copied();
            apply_object_state(ov, state, focused_ids, clip, highlight);
        }
    }

    fn rebuild_masked_buffers(&mut self, next_masked: &[usize]) {
        if next_masked.is_empty() {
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
                lines.geometry.positions.fill(&self.all_lines);
                lines.geometry.vertex_count = self.all_lines.len() as u32;
                lines.geometry.aabb = self.full_lines_aabb;
            }
            if let Some(edges) = &mut self.render_object.edges
                && let Some(segments) = &self.all_edge_segments
            {
                edges.geometry.update_segments(segments);
            }
        } else {
            let mut active_indices = Vec::with_capacity(self.all_indices.len());
            let mut active_lines = self
                .has_lines
                .then(|| Vec::with_capacity(self.all_lines.len()));
            let mut active_segments = (self.render_object.edges.is_some()
                && self.all_edge_segments.is_some())
            .then(Vec::new);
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
                lines.geometry.positions.fill(&pts);
                lines.geometry.vertex_count = pts.len() as u32;
                lines.geometry.aabb = if pts.is_empty() {
                    AxisAlignedBoundingBox::EMPTY
                } else {
                    AxisAlignedBoundingBox::new_with_positions(&pts)
                };
            }
            if let (Some(edges), Some(segs)) = (&mut self.render_object.edges, active_segments) {
                edges.geometry.update_segments(&segs);
            }
        }
        if next_masked.is_empty() {
            self.render_object.fingerprint.geometry = self.base_geometry_hash;
        } else {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            self.base_geometry_hash.hash(&mut hasher);
            next_masked.hash(&mut hasher);
            self.render_object.fingerprint.geometry = hasher.finish();
        }
        self.render_object.shadow_footprint.borrow_mut().take();
        self.triangles_dirty = true;
    }

    fn sync_active_triangles(&mut self) {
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

#[allow(clippy::too_many_arguments)]
fn build_member_override(
    context: &three_d::core::Context,
    batch_lines: &Option<&WorldLines>,
    m: &BatchMember,
    positions: &[Vec3],
    normals: &[Vec3],
    colors: Option<&[Srgba]>,
    all_indices: &[u32],
    all_triangles: &[[Vec3; 3]],
    all_lines: &[Vec3],
    all_edge_segments: Option<&[[[f32; 3]; 2]]>,
    edge_range: Option<&Range<usize>>,
    base_transform: Mat4,
    pcb_placed: bool,
    explode: f32,
    base_color: Srgba,
    roughness: f32,
    metallic: f32,
    has_vertex_colors: bool,
) -> RenderObject {
    let v_start = m.vertex_range.start as u32;
    let local_indices: Vec<u32> = all_indices[m.index_range.clone()]
        .iter()
        .map(|&idx| idx - v_start)
        .collect();
    let gpu_aabb = m
        .local_aabb
        .map(|(lo, hi)| AxisAlignedBoundingBox::new_with_positions(&[lo, hi]))
        .unwrap_or(AxisAlignedBoundingBox::EMPTY);
    let geometry = GpuMesh::from_parts(
        context,
        &positions[m.vertex_range.clone()],
        Some(&normals[m.vertex_range.clone()]),
        colors.map(|c| &c[m.vertex_range.clone()]),
        &local_indices,
        gpu_aabb,
    );
    let lines = if m.line_range.is_empty() {
        None
    } else if let Some(template_lines) = batch_lines {
        let pts = &all_lines[m.line_range.clone()];
        let line_aabb = AxisAlignedBoundingBox::new_with_positions(pts);
        Some(make_world_lines(
            context,
            &template_lines.gl,
            &template_lines.vertex_shader,
            pts,
            line_aabb,
        ))
    } else {
        None
    };
    let tris = all_triangles[m.tri_range.clone()].to_vec();
    let edges_pending = !tris.is_empty() && m.line_range.is_empty();
    let precomputed_edges = all_edge_segments.and_then(|segs| {
        edge_range.map(|r| {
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
    let physical = material_from_parts(context, base_color, roughness, metallic, has_vertex_colors);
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
        base_transform,
        pcb_placed,
        pose: m.pose,
        handle_length: None,
        base_color,
        scene_order: m.scene_order,
    }
}

fn apply_batch_render_object_state(
    item: &mut RenderObject,
    albedo: Srgba,
    selected: bool,
    state: &DisplayState,
    clip: Option<Vec4>,
) {
    item.object.material.physical.albedo = albedo;
    let edge_depth_test = if state.show_hidden {
        three_d::DepthTest::Always
    } else {
        three_d::DepthTest::LessOrEqual
    };
    sync_transform(item, state);
    item.object.material.section = clip;
    item.object.material.depth_only = state.mode == "wireframe";
    if item.edges.is_none() && item.lines.is_none() {
        return;
    }
    let line_emissive = line_emissive_color(selected, state);
    if let Some(edges) = &mut item.edges {
        edges.material.physical.render_states.depth_test = edge_depth_test;
        edges.material.physical.render_states.write_mask = three_d::WriteMask::COLOR;
        edges.material.section = clip;
        edges.material.physical.albedo = Srgba::BLACK;
        edges.material.physical.emissive = line_emissive;
    }
    if let Some(lines) = &mut item.lines {
        lines.material.section = clip;
        lines.material.physical.render_states.depth_test = edge_depth_test;
        lines.material.physical.render_states.write_mask = three_d::WriteMask::COLOR;
        lines.material.physical.albedo = Srgba::BLACK;
        lines.material.physical.emissive = line_emissive;
    }
}

fn line_emissive_color(selected: bool, state: &DisplayState) -> Srgba {
    if selected {
        if state.theme == "dark" {
            Srgba::new(154, 173, 255, 255)
        } else {
            Srgba::new(56, 88, 214, 255)
        }
    } else if state.mode == "wireframe" {
        if state.theme == "dark" {
            Srgba::new(180, 205, 215, 255)
        } else {
            Srgba::new(48, 62, 76, 255)
        }
    } else if state.theme == "dark" {
        Srgba::new(72, 82, 98, 255)
    } else {
        Srgba::new(136, 150, 166, 255)
    }
}

/// Colour, selection, live highlight tint, section clip and placement of one
/// object under the current display state. A live tint wins over selection,
/// which wins over the saved colour.
fn apply_object_state(
    item: &mut RenderObject,
    state: &DisplayState,
    focused_ids: &[String],
    clip: Option<Vec4>,
    highlight: Option<Srgba>,
) {
    let (final_albedo, viewer_selected) =
        resolve_albedo(&item.id, &item.groups, item.base_color, state, highlight);
    let selected = viewer_selected
        || (!state.selected_layer.is_empty() && item.id == state.selected_layer)
        || focused_ids.contains(&item.id);
    apply_batch_render_object_state(item, final_albedo, selected, state, clip);
}

/// Blend `base` toward the 2D workbench blue selection accent (`--primary` /
/// `--geometry-key`: `#3858D6` light, `#9AADFF` dark) so selected parts read
/// crisply against both light and dark studio backgrounds.
/// Validate a live frame's tint set into per-id colours (last entry wins).
/// Rejects wrong-length or non-finite RGBA so the caller can keep the last
/// good frame untouched; finite components clamp into `0.0..=1.0`.
pub(super) fn validate_live_highlights(
    highlights: &[LiveHighlightInput],
) -> Result<std::collections::HashMap<String, Srgba>, JsValue> {
    let mut tints = std::collections::HashMap::with_capacity(highlights.len());
    for highlight in highlights {
        if highlight.color.len() != 4 {
            return Err(JsValue::from_str(
                "Live highlight color needs 4 RGBA values per id",
            ));
        }
        if highlight.color.iter().any(|value| !value.is_finite()) {
            return Err(JsValue::from_str("Live highlight colors must be finite"));
        }
        let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        tints.insert(
            highlight.id.clone(),
            Srgba::new(
                channel(highlight.color[0]),
                channel(highlight.color[1]),
                channel(highlight.color[2]),
                channel(highlight.color[3]),
            ),
        );
    }
    Ok(tints)
}

/// Build (but do not upload) a live frame's replacement proxy meshes,
/// rejecting empty ids and non-finite or mismatched-length buffers so the
/// caller can keep the last good frame untouched. Duplicate ids keep the
/// last mesh. Runs entirely before any renderer state changes.
pub(super) fn build_live_proxies(
    proxies: Vec<LiveProxyInput>,
    theme: &str,
    mechanical_stack: &[StackLayerInput],
) -> Result<Vec<SceneObject>, JsValue> {
    let mut built = BuiltScene::empty();
    let proxy_ranks = precompute_stack_ranks(mechanical_stack);
    for proxy in proxies {
        if proxy.id.is_empty() {
            return Err(JsValue::from_str("Live proxy id must not be empty"));
        }
        let LiveProxyInput {
            id,
            color,
            explosion_group,
            explosion_layer,
            mesh,
            lines,
        } = proxy;
        if mesh.positions.is_empty() {
            return Err(JsValue::from_str("Live proxy mesh must not be empty"));
        }
        let buffers_finite = mesh.positions.iter().all(|v| v.is_finite())
            && mesh.normals.iter().all(|v| v.is_finite())
            && mesh
                .colors
                .as_ref()
                .is_none_or(|colors| colors.iter().all(|v| v.is_finite()));
        if !buffers_finite {
            return Err(JsValue::from_str("Live proxy mesh values must be finite"));
        }
        if !mesh.normals.is_empty() && mesh.normals.len() != mesh.positions.len() {
            return Err(JsValue::from_str("Live proxy normals must match positions"));
        }
        let color = color
            .as_deref()
            .and_then(hex_color)
            .unwrap_or_else(|| body_base_color(theme, &id));
        built.objects.retain(|object| object.id != id);
        push_mesh(&mut built, &id, mesh, Mat4::identity(), color, 0.68, 0.03)?;
        let object = built
            .objects
            .last_mut()
            .ok_or_else(|| JsValue::from_str("Live proxy mesh was not built"))?;
        object.explode = body_explode_offset_with_ranks(
            &proxy_ranks,
            explosion_layer.as_deref().unwrap_or(&id),
            explosion_group.as_deref(),
        );
        if let Some(lines) = lines {
            push_transformed_lines(&mut object.lines, lines, Mat4::identity())?;
        }
    }
    Ok(built.objects)
}

fn selection_tint(base: Srgba, theme: &str) -> Srgba {
    let (accent, weight): ([u8; 3], f32) = if theme == "dark" {
        ([154, 173, 255], 0.36)
    } else {
        ([76, 110, 238], 0.30)
    };
    let keep = 1.0 - weight;
    let mix = |from: u8, to: u8| (f32::from(from) * keep + f32::from(to) * weight).round() as u8;
    Srgba::new(
        mix(base.r, accent[0]),
        mix(base.g, accent[1]),
        mix(base.b, accent[2]),
        base.a,
    )
}
