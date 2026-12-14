use super::super::scene::{
    build_body_object_with_ranks, empty_object_for_batch_restore, object_explode_with_ranks,
    refresh_body_groups,
};
use super::super::*;
use super::batching::{
    BatchKey, BatchUploadEnv, MAX_BATCH_VERTICES, MIN_BATCH_MEMBERS, MeshBatch, batch_key,
    build_member_override, compute_batch_geometry_fingerprint,
};
use super::materials::{
    BatchStateEnv, make_world_lines, object_visible, solid_material,
    sync_item_visibility_edges_and_state, update_reused_material,
};
use std::collections::{HashMap, HashSet};

struct PreviousScene {
    was_empty: bool,
    previous: Vec<Option<RenderObject>>,
    batches: Vec<MeshBatch>,
    retained: HashMap<usize, RenderObject>,
    by_id: HashMap<String, Vec<usize>>,
}

impl PreviousScene {
    fn take(
        renderer: &mut Renderer,
        reservations: Vec<(usize, RetainedTarget)>,
        incoming: &mut [SceneObject],
    ) -> Self {
        let taken_objects = std::mem::take(&mut renderer.scene.objects);
        let batches = std::mem::take(&mut renderer.scene.batches);
        let was_empty = taken_objects.is_empty() && batches.is_empty();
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
                    let placeholder =
                        std::mem::replace(&mut incoming[slot], empty_object_for_batch_restore());
                    incoming[slot] =
                        batches[b_idx].extract_retained_scene_object(m_idx, placeholder);
                }
            }
        }
        // Index previous unbatched uploads by id so reuse is O(1) per object.
        let mut by_id: HashMap<String, Vec<usize>> = HashMap::with_capacity(previous.len() * 2);
        for (index, old) in previous.iter().enumerate() {
            if let Some(old) = old {
                by_id.entry(old.id.clone()).or_default().push(index);
            }
        }
        Self {
            was_empty,
            previous,
            batches,
            retained,
            by_id,
        }
    }
}

impl Renderer {
    pub(in crate::wasm) fn prepare_legend_program(&mut self) -> Result<(), JsValue> {
        if self.gpu.legend_program.is_none() {
            self.gpu.legend_program = Some(LegendBatch::program(&self.gpu.context)?);
        }
        Ok(())
    }

    fn upload_legends(
        &mut self,
        atlas: Option<LegendAtlasInput>,
        decals: LegendDecalsInput,
    ) -> Result<Option<LegendBatch>, JsValue> {
        let batch = LegendBatch::upload(&self.gpu.context, atlas, decals)?;
        if batch.is_some() {
            self.prepare_legend_program()?;
        }
        Ok(batch)
    }

    fn replace_legends_with_warning(
        &mut self,
        atlas: Option<LegendAtlasInput>,
        decals: LegendDecalsInput,
        warning: &'static str,
    ) {
        self.scene.legends = match self.upload_legends(atlas, decals) {
            Ok(batch) => batch,
            Err(error) => {
                web_sys::console::warn_2(&JsValue::from_str(warning), &error);
                None
            }
        };
    }

    pub(super) fn sync_legends(&mut self) {
        if let Some(legends) = &mut self.scene.legends {
            let state = &self.scene.state;
            let unbatched = self
                .scene
                .objects
                .iter()
                .filter(|object| {
                    object.visible && super::super::scene::is_keycap_body_id(&object.id)
                })
                .map(|object| (object.id.as_str(), object.object.geometry.transformation()));
            let batched = self
                .scene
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
                        .filter(|member| {
                            member.visible && super::super::scene::is_keycap_body_id(&member.id)
                        })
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

    pub(in crate::wasm) fn accept_scene(&mut self, mut items: BuiltScene) -> Result<bool, JsValue> {
        let Some(reservations) =
            retained_model_indices(&items.objects, &self.scene.objects, &self.scene.batches)
        else {
            return Ok(false);
        };
        self.replace_legends_with_warning(
            items.legend_atlas,
            items.legend_decals.unwrap_or_default(),
            "Skipping keycap legends after scene upload failure:",
        );
        self.scene.focused_ids.clear();
        let mut prev = PreviousScene::take(self, reservations, &mut items.objects);
        let total_slots = items.objects.len();
        let (unbatched_items, next_batches) = self.partition_and_build_batches(
            items.objects,
            &items.mechanical_stack,
            &self.scene.assembly_roles,
            &prev.retained,
            &mut prev.batches,
        );
        self.scene.next_scene_order = total_slots;
        self.scene.objects = self.upload_unbatched_objects(unbatched_items, &mut prev);
        self.scene.batches = next_batches;
        self.scene.revision = items.revision;
        self.scene.board_base = items.board_base;
        self.scene.mechanical_stack = items.mechanical_stack;
        self.live_preview.clear_transient_board();
        // Single clear contract: an accepted scene drops live proxies and
        // tints with the poses (`apply_state` below restores base colours).
        self.live_preview.proxies.clear();
        self.live_preview.live_highlights.clear();
        self.live_preview.live_preview_active = false;
        self.update_scene_bounds();
        self.apply_state();
        // Fit a renderer's first scene even when subsequent updates ask to
        // keep the camera. An explicit pose still takes priority over that
        // default, including the morph from an empty scene.
        if !items.keep_camera || (prev.was_empty && !self.camera_rig.camera_placed) {
            self.fit_camera();
        } else {
            self.camera_rig.update();
        }
        Ok(true)
    }

    fn partition_and_build_batches(
        &self,
        objects: Vec<SceneObject>,
        mechanical_stack: &[StackLayerInput],
        roles: &HashMap<String, super::translucent::AssemblyClass>,
        retained: &HashMap<usize, RenderObject>,
        previous_batches: &mut Vec<MeshBatch>,
    ) -> (Vec<(usize, SceneObject)>, Vec<MeshBatch>) {
        // Partition incoming objects into unbatched items (including retained
        // objects and unique bodies) and batchable buckets keyed by material/frame.
        let mut bucket_order: Vec<BatchKey> = Vec::new();
        let mut buckets: HashMap<BatchKey, Vec<(usize, SceneObject)>> = HashMap::new();
        let mut unbatched_items: Vec<(usize, SceneObject)> = Vec::new();
        for (slot, item) in objects.into_iter().enumerate() {
            if retained.contains_key(&slot) {
                // Keep a slot marker so `retained` renders in its exact slot.
                unbatched_items.push((slot, item));
                continue;
            }
            if let Some(key) = batch_key(&item, mechanical_stack, roles) {
                if !buckets.contains_key(&key) {
                    bucket_order.push(key.clone());
                }
                buckets.entry(key).or_default().push((slot, item));
            } else {
                unbatched_items.push((slot, item));
            }
        }

        let upload_env = BatchUploadEnv {
            context: &self.gpu.context,
            gl: &self.gpu.gl,
            line_vertex_shader: &self.gpu.line_vertex_shader,
        };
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
                    reused.reuse_with(
                        &self.gpu.context,
                        key.clone(),
                        chunk_slots,
                        chunk_objects,
                        fps,
                    );
                    next_batches.push(reused);
                } else {
                    next_batches.push(MeshBatch::upload(
                        &upload_env,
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
        (unbatched_items, next_batches)
    }

    fn upload_unbatched_objects(
        &self,
        unbatched_items: Vec<(usize, SceneObject)>,
        prev: &mut PreviousScene,
    ) -> Vec<RenderObject> {
        let unbatched_fps: Vec<MeshFingerprint> = {
            let _fp_span = PerfSpan::new("bs:mesh_fingerprint");
            unbatched_items
                .iter()
                .map(|(slot, item)| {
                    if prev.retained.contains_key(slot) {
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

        let _upload_span = PerfSpan::new("bs:accept_upload");
        unbatched_items
            .into_iter()
            .zip(unbatched_fps)
            .map(|((slot, item), fingerprint)| {
                if let Some(old) = prev.retained.remove(&slot) {
                    let mut placed = accepted_placement(old, item);
                    placed.scene_order = slot;
                    return placed;
                }
                let reuse = prev.by_id.get_mut(item.id.as_str()).and_then(|bucket| {
                    bucket
                        .iter()
                        .rposition(|&index| {
                            prev.previous[index].as_ref().is_some_and(|old| {
                                old.groups == item.groups
                                    && old.fingerprint.same_upload(fingerprint)
                            })
                        })
                        .map(|position| bucket.swap_remove(position))
                        .and_then(|index| prev.previous[index].take())
                });
                if let Some(mut old) = reuse {
                    update_reused_material(&self.gpu.context, &mut old, &item, fingerprint);
                    let mut placed = accepted_placement(old, item);
                    placed.scene_order = slot;
                    placed
                } else {
                    let mut uploaded = self.upload(item, fingerprint);
                    uploaded.scene_order = slot;
                    // A changed vertex buffer can still reuse feature edges
                    // when its positions and topology match.
                    if uploaded.edges_pending
                        && let Some(bucket) = prev.by_id.get_mut(uploaded.id.as_str())
                    {
                        let hit = bucket.iter().rposition(|&index| {
                            prev.previous[index]
                                .as_ref()
                                .is_some_and(|old| can_reuse_edges(old, &uploaded, fingerprint))
                        });
                        if let Some(position) = hit {
                            let index = bucket.swap_remove(position);
                            if let Some(old) = prev.previous[index].take() {
                                uploaded.edges = old.edges;
                                uploaded.edges_pending = old.edges_pending;
                            }
                        }
                    }
                    uploaded
                }
            })
            .collect()
    }

    pub(in crate::wasm) fn accept_body_patch(
        &mut self,
        input: BodyPatchInput,
    ) -> Result<bool, JsValue> {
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
            self.replace_legends_with_warning(
                input.legend_atlas,
                decals,
                "Skipping keycap legends after patch upload failure:",
            );
            true
        } else {
            false
        };
        let removed_any = self.remove_patched_bodies(&removals);
        let mut touched_ids = self.upsert_patched_bodies(upserts, &input.mechanical_stack);
        let mut batches_dropped = self.drop_inactive_batches();
        self.scene.revision = input.revision;
        let stack_was_empty = self.scene.mechanical_stack.is_empty();
        let stack_is_empty = input.mechanical_stack.is_empty();
        self.scene.mechanical_stack = input.mechanical_stack;
        let was_focused = !self.scene.focused_ids.is_empty();
        let was_live = self.live_preview.live_preview_active;
        self.scene.focused_ids.clear();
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

        let any_batch_mask_dirty = self.scene.batches.iter().any(|b| b.mask_dirty);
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
            || self.scene.state.view == "section"
        {
            self.apply_state();
        } else if bodies_changed {
            self.apply_incremental_body_patch(&touched_ids);
        } else if legends_changed {
            self.sync_legends();
        }
        if geometry_changed || explode_changed {
            self.camera_rig.update();
        }
        Ok(true)
    }

    fn remove_patched_bodies(&mut self, removals: &HashSet<String>) -> bool {
        let prev_objects_len = self.scene.objects.len();
        self.scene
            .objects
            .retain(|item| item.body.is_none() || !removals.contains(&item.id));
        let mut removed_any = self.scene.objects.len() != prev_objects_len;
        for batch in &mut self.scene.batches {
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
        let mut body_index: HashMap<String, usize> =
            HashMap::with_capacity(self.scene.objects.len());
        for (index, old) in self.scene.objects.iter().enumerate() {
            if old.body.is_some() {
                body_index.entry(old.id.clone()).or_insert(index);
            }
        }
        // Index active batched body members by id for O(1) upsert lookup.
        let mut batch_body_index: HashMap<String, (usize, usize)> = HashMap::new();
        for (b_idx, batch) in self.scene.batches.iter().enumerate() {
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
                    let old = &self.scene.objects[index];
                    old.groups == item.groups && old.fingerprint.same_upload(fingerprint)
                };
                if same_upload {
                    let old = &mut self.scene.objects[index];
                    update_reused_material(&self.gpu.context, old, &item, fingerprint);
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
                let old = &mut self.scene.objects[index];
                uploaded.scene_order = old.scene_order;
                if uploaded.edges_pending && can_reuse_edges(old, &uploaded, fingerprint) {
                    uploaded.edges = old.edges.take();
                    uploaded.edges_pending = false;
                }
                self.scene.objects[index] = uploaded;
            } else if let Some(&(b_idx, m_idx)) = batch_body_index.get(item.id.as_str()) {
                let can_keep_in_batch = {
                    let batch = &self.scene.batches[b_idx];
                    let member = &batch.members[m_idx];
                    batch_key(&item, mechanical_stack, &self.scene.assembly_roles).as_ref()
                        == Some(&batch.key)
                        && member.groups == item.groups
                        && member.fingerprint.same_upload(fingerprint)
                };
                if can_keep_in_batch {
                    let member = &mut self.scene.batches[b_idx].members[m_idx];
                    member.body = item.body;
                } else {
                    let order = self.scene.batches[b_idx].members[m_idx].scene_order;
                    self.scene.batches[b_idx].members[m_idx].active = false;
                    self.scene.batches[b_idx].mask_dirty = true;
                    touched_ids.insert(item.id.clone());
                    let mut uploaded = self.upload(item, fingerprint);
                    uploaded.scene_order = order;
                    self.scene.objects.push(uploaded);
                }
            } else {
                touched_ids.insert(item.id.clone());
                let mut uploaded = self.upload(item, fingerprint);
                uploaded.scene_order = self.scene.next_scene_order;
                self.scene.next_scene_order += 1;
                self.scene.objects.push(uploaded);
            }
        }
        touched_ids
    }

    fn drop_inactive_batches(&mut self) -> bool {
        let before_batches = self.scene.batches.len();
        self.scene
            .batches
            .retain(|batch| batch.members.iter().any(|m| m.active));
        self.scene.batches.len() != before_batches
    }

    fn shift_patch_board_base(
        &mut self,
        pcb_explode: f32,
        pcb_z_shift: Option<f32>,
        stack_presence_changed: bool,
    ) -> f32 {
        let stack_is_empty = self.scene.mechanical_stack.is_empty();
        let mut pcb_z_delta = 0.0_f32;
        if let Some(base) = &mut self.scene.board_base {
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
        for object in &mut self.scene.objects {
            if let Some(delta) = pcb_shift_matrix
                && object.pcb_placed
            {
                object.base_transform = object.base_transform * delta;
            }
            if let Some(body) = &object.body {
                let prev_groups = object.groups.clone();
                refresh_body_groups(
                    &object.id,
                    body,
                    &mut object.groups,
                    &self.scene.mechanical_stack,
                );
                if object.groups != prev_groups {
                    touched_ids.insert(object.id.clone());
                }
            }
            let next_explode = object_explode_with_ranks(
                stack_ranks,
                &object.id,
                &object.groups,
                object.body.as_ref(),
                object.model.as_ref(),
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
        for batch in &mut self.scene.batches {
            if let Some(delta) = pcb_shift_matrix
                && batch.pcb_placed
            {
                batch.base_transform = batch.base_transform * delta;
                batch.render_object.base_transform = batch.base_transform;
            }
            let (batch_target_explode, split_indices) = batch
                .refresh_member_groups_and_plan_splits(
                    &self.scene.mechanical_stack,
                    stack_ranks,
                    pcb_explode,
                );
            if !split_indices.is_empty() {
                let source = batch.override_source(&self.gpu.context);
                for &(m_idx, member_explode) in &split_indices {
                    let member = &batch.members[m_idx];
                    let mut promoted =
                        build_member_override(&source, m_idx, member, member_explode);
                    if member_explode != batch.explode {
                        explode_changed = true;
                    }
                    touched_ids.insert(promoted.id.clone());
                    promoted.visible = object_visible(
                        &promoted,
                        &self.scene.state,
                        &self.scene.focused_ids,
                        &self.scene.assembly_roles,
                    );
                    promoted_from_batches.push(promoted);
                }
                for (m_idx, _) in split_indices {
                    batch.members[m_idx].active = false;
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
            self.scene.objects.extend(promoted_from_batches);
            self.drop_inactive_batches()
        };
        (explode_changed, batches_dropped)
    }

    fn apply_incremental_body_patch(&mut self, touched_ids: &HashSet<String>) {
        {
            let _edges_span = PerfSpan::new("bs:apply_state_edges");
            let env = BatchStateEnv::from_parts(
                &self.gpu,
                &self.scene.state,
                &self.scene.focused_ids,
                &self.live_preview.live_highlights,
                &self.scene.assembly_roles,
                self.scene.section_clip,
            );
            for item in &mut self.scene.objects {
                if touched_ids.contains(&item.id) {
                    sync_item_visibility_edges_and_state(item, &env, true);
                }
            }
            for batch in &mut self.scene.batches {
                if batch.mask_dirty {
                    batch.mask_dirty = false;
                    batch.apply_state(&env, true);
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
        let unbatched = self.scene.objects.iter().flat_map(|o| {
            let base = o.base_transform * o.template_transform;
            o.local_aabb.into_iter().flat_map(move |(min, max)| {
                aabb_corners(min, max)
                    .into_iter()
                    .map(move |corner| (base * corner.extend(1.0)).truncate())
            })
        });
        let batched = self.scene.batches.iter().flat_map(|b| {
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
        self.camera_rig.set_bounds(low, high);
    }

    /// The scene objects as currently displayed: while a transient live board is
    /// present it stands in for the accepted board body and its print layers
    /// (copper/mask/silkscreen are clipped to the old outline and would overhang a
    /// shrinking hull). Without one the accepted board, copper, mask and silkscreen
    /// stay as-is; batched print layers have no per-part identity, so they refresh
    /// on the next accepted scene while models and keycaps follow a drag live.
    pub(in crate::wasm) fn scene_objects(&self) -> impl Iterator<Item = &RenderObject> {
        displayed_objects(
            &self.scene.objects,
            self.live_preview.transient_board.as_deref(),
        )
    }

    pub(in crate::wasm) fn visible_objects(&self) -> impl Iterator<Item = &RenderObject> + Clone {
        visible_scene_objects(
            &self.scene.objects,
            &self.scene.batches,
            self.live_preview.transient_board.as_deref(),
        )
    }

    pub(in crate::wasm) fn pickable_objects(&self) -> impl Iterator<Item = &RenderObject> {
        displayed_objects(
            &self.scene.objects,
            self.live_preview.transient_board.as_deref(),
        )
        .filter(|o| o.visible && o.id != "pcb-selection")
        .chain(
            self.scene
                .batches
                .iter()
                .flat_map(|b| b.overrides.values())
                .filter(|o| o.visible),
        )
    }

    pub(in crate::wasm) fn focused_bounds(&self) -> (Vec3, Vec3) {
        let unbatched = self
            .visible_objects()
            .filter(|object| self.scene.focused_ids.contains(&object.id))
            .flat_map(|object| {
                let offset = exploded_view_offset(
                    &self.scene.state.view,
                    object.explode,
                    self.scene.state.explode_amount,
                );
                let world = object.world_transform();
                object.local_aabb.into_iter().flat_map(move |(min, max)| {
                    aabb_corners(min, max).into_iter().map(move |corner| {
                        (world * corner.extend(1.)).truncate() + Vec3::new(0., 0., offset)
                    })
                })
            });
        let batched = self.scene.batches.iter().flat_map(|batch| {
            let offset = exploded_view_offset(
                &self.scene.state.view,
                batch.explode,
                self.scene.state.explode_amount,
            );
            let base = batch.base_transform;
            batch
                .members
                .iter()
                .filter(|m| {
                    m.visible && !m.needs_override && self.scene.focused_ids.contains(&m.id)
                })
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

    pub(super) fn section_equation(&self) -> (Vec4, Vec3, f32) {
        let standalone = displayed_objects(
            &self.scene.objects,
            self.live_preview.transient_board.as_deref(),
        )
        .filter(|o| o.visible)
        .filter_map(|object| Some((object.world_transform(), object.local_aabb?)));
        let batched = self.scene.batches.iter().flat_map(|batch| {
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
        let (equation, center) = if let Some(z) = self.scene.state.exact_section_z_mm() {
            (
                [0., 0., 1., z],
                [(low.x + high.x) / 2., (low.y + high.y) / 2., z],
            )
        } else {
            section_location(
                [low.x, low.y, low.z],
                [high.x, high.y, high.z],
                &self.scene.state.section_plane,
                self.scene.state.section_position,
            )
        };
        (
            Vec4::new(equation[0], equation[1], equation[2], equation[3]),
            Vec3::new(center[0], center[1], center[2]),
            (high - low).magnitude() * 0.6,
        )
    }

    pub(in crate::wasm) fn upload(
        &self,
        mut item: SceneObject,
        fingerprint: MeshFingerprint,
    ) -> RenderObject {
        let print_layer = is_print_layer(&item.groups);
        let has_precomputed_edges = item.precomputed_edges.is_some();
        let (
            geometry,
            local_aabb,
            finite_shadow_vertices,
            triangles,
            edges_pending,
            lines,
            template_transform,
            shared_template,
        ) = if item.raw_mesh.is_none()
            && let Some(inst) = item.template.as_ref().filter(|inst| {
                !inst.has_instance_lines && is_positive_rigid_transform(inst.transform)
            }) {
            let tpl = Rc::clone(&inst.template);
            let template_transform = inst.transform;
            let (local_aabb, finite_shadow_vertices) = tpl.local_bounds();
            let gpu_aabb = match local_aabb {
                Some((low, high)) => AxisAlignedBoundingBox::new_with_positions(&[low, high]),
                None => AxisAlignedBoundingBox::EMPTY,
            };
            let mut geometry = tpl.gpu_mesh(&self.gpu.context, gpu_aabb).clone();
            let initial_world = item.base_transform * template_transform;
            geometry.set_transformation(initial_world);
            let tpl_tris = tpl.triangles_rc();
            let edges_pending = if print_layer {
                false
            } else if has_precomputed_edges {
                tpl.lines.is_empty()
            } else {
                !tpl_tris.is_empty() && tpl.lines.is_empty()
            };
            let triangles = RenderTriangles::Ready(Rc::clone(tpl_tris));
            let lines = tpl
                .gpu_lines(
                    &self.gpu.context,
                    &self.gpu.gl,
                    &self.gpu.line_vertex_shader,
                )
                .map(|mut world_lines| {
                    world_lines.transformation = initial_world;
                    Gm::new(
                        world_lines,
                        SectionMaterial {
                            physical: Renderer::line_material(&self.gpu.context),
                            section: None,
                            depth_only: false,
                        },
                    )
                });
            (
                geometry,
                local_aabb,
                finite_shadow_vertices,
                triangles,
                edges_pending,
                lines,
                template_transform,
                Some(tpl),
            )
        } else {
            item.materialize_template_mesh();
            let geometry = if let Some(raw) = &item.raw_mesh {
                GpuMesh::from_raw(&self.gpu.context, raw)
            } else {
                GpuMesh::new(&self.gpu.context, &item.mesh)
            };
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
                        RenderTriangles::PickOnly(
                            PickMesh::Raw(Rc::clone(raw)),
                            Default::default(),
                        ),
                        false,
                    )
                } else if has_precomputed_edges {
                    (
                        RenderTriangles::PickOnly(
                            PickMesh::Raw(Rc::clone(raw)),
                            Default::default(),
                        ),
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
                    &self.gpu.context,
                    &self.gpu.gl,
                    &self.gpu.line_vertex_shader,
                    &item.lines,
                    AxisAlignedBoundingBox::new_with_positions(&item.lines),
                )
            });
            (
                geometry,
                local_aabb,
                finite_shadow_vertices,
                triangles,
                edges_pending,
                lines,
                Mat4::identity(),
                None,
            )
        };
        let physical = solid_material(&self.gpu.context, &item);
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
            template_transform,
            shared_template,
            pcb_placed: item.pcb_placed,
            pose: Mat4::identity(),
            handle_length: None,
            base_color,
            scene_order: 0,
        }
    }
}

fn is_positive_rigid_transform(transform: Mat4) -> bool {
    let scale2 = transform.x.truncate().magnitude2();
    (scale2 - 1.0).abs() <= 1e-4
        && super::batching::is_rigid_or_uniform_scale(transform)
        && transform.determinant() > 0.0
        && transform.w == Vec4::new(transform.w.x, transform.w.y, transform.w.z, 1.0)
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
            // Retained stubs carry no mesh or grouping (host sends only
            // `id` + `retain`); match on placement identity and let
            // `accepted_placement` preserve the accepted explosion group
            // and MCU lift.
            let placement_matches = |old: Option<&ModelPlacement>| {
                old.is_some_and(|old| {
                    old.row_id == model.row_id
                        && old.transform == model.transform
                        && old.color == model.color
                        && (model.explosion_group.is_none()
                            || old.explosion_group == model.explosion_group)
                })
            };
            let matches = match target {
                RetainedTarget::Object(index) => {
                    let old = &previous[index];
                    placement_matches(old.model.as_ref())
                        && old.id == item.id
                        && old.groups == item.groups
                }
                RetainedTarget::BatchMember(b_idx, m_idx) => {
                    let old = &previous_batches[b_idx].members[m_idx];
                    placement_matches(old.model.as_ref())
                        && old.id == item.id
                        && old.groups == item.groups
                }
            };
            matches.then_some((slot, target))
        })
        .collect()
}

fn can_reuse_edges(
    old: &RenderObject,
    uploaded: &RenderObject,
    fingerprint: MeshFingerprint,
) -> bool {
    old.edges.is_some()
        && old.fingerprint.geometry == fingerprint.geometry
        && same_precomputed_edges(&old.precomputed_edges, &uploaded.precomputed_edges)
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
    // Retained stubs send no grouping; keep the accepted side so a reused
    // socket row stays with its PCB or owning MCU instead of dropping to
    // an ungrouped placement. The accepted lift travels with the accepted
    // group (a stub's transform already matched, so its side is unchanged);
    // explicit full rows replace both, refreshing remapped same-bytes rows.
    match (old.model.as_mut(), item.model) {
        (Some(old_model), Some(mut next_model)) if next_model.explosion_group.is_none() => {
            next_model.explosion_group = old_model.explosion_group.clone();
            next_model.mcu_lift = old_model.mcu_lift;
            *old_model = next_model;
        }
        (_, next_model) => {
            old.model = next_model;
        }
    }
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

pub(super) fn displayed_objects<'a>(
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

pub(super) fn visible_scene_objects<'a>(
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
