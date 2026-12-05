use super::scene::{build_body_object_with_ranks, object_explode_with_ranks, refresh_body_groups};
use super::*;
use std::collections::{HashMap, HashSet};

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
            legends.sync(&self.objects);
        }
    }

    pub(super) fn accept_scene(&mut self, items: BuiltScene) -> Result<bool, JsValue> {
        let Some(reservations) = retained_model_indices(&items.objects, &self.objects) else {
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
        let was_empty = taken_objects.is_empty();
        let mut previous: Vec<Option<RenderObject>> = taken_objects.into_iter().map(Some).collect();
        // Reserve exact rows before fingerprint matching. Render ids can be
        // shared by other objects, so those matches must not consume a row
        // explicitly referenced later in the new draw order.
        let mut retained: HashMap<_, _> = reservations
            .into_iter()
            .filter_map(|(slot, index)| previous[index].take().map(|old| (slot, old)))
            .collect();
        // Index previous uploads by id so reuse is O(1) per object instead
        // of an O(N^2) scan; same-id buckets stay tiny.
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
        self.objects = {
            let _upload_span = PerfSpan::new("bs:accept_upload");
            items
                .objects
                .into_iter()
                .enumerate()
                .map(|(slot, item)| {
                    if let Some(old) = retained.remove(&slot) {
                        return accepted_placement(old, item);
                    }
                    let fingerprint = mesh_fingerprint(&item);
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
                        accepted_placement(old, item)
                    } else {
                        let mut uploaded = self.upload(item, fingerprint);
                        // A changed vertex buffer can still reuse feature edges
                        // when its positions and topology match.
                        if uploaded.edges_pending
                            && let Some(bucket) = previous_by_id.get_mut(uploaded.id.as_str())
                        {
                            let hit = bucket.iter().rposition(|&index| {
                                previous[index].as_ref().is_some_and(|old| {
                                    old.edges.is_some()
                                        && old.fingerprint.geometry == fingerprint.geometry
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

        if let Some(decals) = input.legend_decals {
            self.legends = match self.upload_legends(input.legend_atlas, decals) {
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
        self.objects
            .retain(|item| item.body.is_none() || !removals.contains(&item.id));
        // Index body objects by id once so per-upsert matching is O(1).
        let mut body_index: HashMap<String, usize> = HashMap::with_capacity(self.objects.len());
        for (index, old) in self.objects.iter().enumerate() {
            if old.body.is_some() {
                body_index.entry(old.id.clone()).or_insert(index);
            }
        }
        for item in upserts {
            let fingerprint = mesh_fingerprint(&item);
            if let Some(&index) = body_index.get(item.id.as_str()) {
                let same_upload = {
                    let old = &self.objects[index];
                    old.groups == item.groups && old.fingerprint.same_upload(fingerprint)
                };
                if same_upload {
                    let old = &mut self.objects[index];
                    update_reused_material(&self.context, old, &item, fingerprint);
                    old.body = item.body;
                    continue;
                }
                // Same geometry, changed appearance: the fresh mesh upload
                // still carries the right colours, but the extracted edges
                // move over instead of rebuilding on the next hybrid frame.
                let mut uploaded = self.upload(item, fingerprint);
                let old = &mut self.objects[index];
                if uploaded.edges_pending
                    && old.edges.is_some()
                    && old.fingerprint.geometry == fingerprint.geometry
                {
                    uploaded.edges = old.edges.take();
                    uploaded.edges_pending = false;
                }
                self.objects[index] = uploaded;
            } else {
                self.objects.push(self.upload(item, fingerprint));
            }
        }
        self.revision = input.revision;
        let stack_was_empty = self.mechanical_stack.is_empty();
        let stack_is_empty = input.mechanical_stack.is_empty();
        self.mechanical_stack = input.mechanical_stack;
        self.focused_ids.clear();
        self.clear_live_preview();
        let pcb_index = stack_index_with_ranks(&stack_ranks, "pcb");
        let pcb_explode = explode_offset(pcb_index);
        let mut pcb_z_delta = 0.0_f32;
        if let Some(base) = &mut self.board_base {
            base.explode = pcb_explode;
            let next_z_shift = if let Some(shift) = input.pcb_z_shift.filter(|v| v.is_finite()) {
                shift
            } else if stack_was_empty != stack_is_empty {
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
        let pcb_shift_matrix =
            (pcb_z_delta != 0.0).then(|| Mat4::from_translation(Vec3::new(0.0, 0.0, pcb_z_delta)));
        for object in &mut self.objects {
            if let Some(delta) = pcb_shift_matrix
                && object.pcb_placed
            {
                object.base_transform = object.base_transform * delta;
            }
            if let Some(body) = &object.body {
                refresh_body_groups(&object.id, body, &mut object.groups, &self.mechanical_stack);
            }
            object.explode = object_explode_with_ranks(
                &stack_ranks,
                &object.id,
                &object.groups,
                object.body.as_ref(),
                (pcb_index >= 0).then_some(pcb_explode),
            );
        }
        self.update_scene_bounds();
        self.apply_state();
        self.update_camera();
        Ok(true)
    }

    fn update_scene_bounds(&mut self) {
        let (low, high) = bounds_of(self.objects.iter().flat_map(|o| {
            let base = o.base_transform;
            o.local_aabb.into_iter().flat_map(move |(min, max)| {
                aabb_corners(min, max)
                    .into_iter()
                    .map(move |corner| (base * corner.extend(1.0)).truncate())
            })
        }));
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

    pub(super) fn visible_objects(&self) -> impl Iterator<Item = &RenderObject> {
        visible_scene_objects(&self.objects, self.transient_board.as_deref())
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
        push_data(
            &mut built,
            "pcb",
            board_body_mesh(
                &contour_refs,
                base.thickness,
                base.pcb_transform,
                &base.board_style,
                &self.state.theme,
            )?,
            BOARD_BODY_COLOR,
            0.78,
            0.0,
        );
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
        let (mut low, mut high) = bounds_of(self.visible_objects().flat_map(|object| {
            let world = object.world_transform();
            object.local_aabb.into_iter().flat_map(move |(min, max)| {
                aabb_corners(min, max)
                    .into_iter()
                    .map(move |corner| (world * corner.extend(1.)).truncate())
            })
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
        for item in self
            .objects
            .iter_mut()
            .chain(&mut self.handles)
            .chain(self.transient_board.iter_mut().flatten())
            .chain(&mut self.proxies)
        {
            item.visible = object_visible(item, &self.state, &self.focused_ids);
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

        // Collect casters once into scratch storage; the fingerprints, ground
        // update and directional map below used to re-walk the scene each time.
        let casters = shadow_casters(&self.objects, self.transient_board.as_deref());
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
            let casters = shadow_casters(&self.objects, self.transient_board.as_deref());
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

    pub(super) fn upload(&self, item: SceneObject, fingerprint: MeshFingerprint) -> RenderObject {
        let geometry = GpuMesh::new(&self.context, &item.mesh);
        let print_layer = is_print_layer(&item.groups);
        let has_precomputed_edges = item.precomputed_edges.is_some();
        let mut finite_shadow_vertices = true;
        let (low, high) =
            if (print_layer || has_precomputed_edges) && item.cached_fingerprint.is_some() {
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
        let (triangles, edges_pending) = if print_layer {
            (
                RenderTriangles::PickOnly(item.mesh.clone(), Default::default()),
                false,
            )
        } else if has_precomputed_edges {
            (
                RenderTriangles::PickOnly(item.mesh.clone(), Default::default()),
                true,
            )
        } else {
            let triangles = mesh_triangles(&item.mesh);
            let edges_pending = !triangles.is_empty() && item.lines.is_empty();
            (RenderTriangles::Ready(triangles), edges_pending)
        };
        let lines = if item.lines.is_empty() {
            None
        } else {
            let normals = vec![Vec3::new(0.0, 0.0, 1.0); item.lines.len()];
            let line_material = Self::line_material(&self.context);
            Some(Gm::new(
                WorldLines {
                    context: self.context.clone(),
                    gl: self.gl.clone(),
                    positions: VertexBuffer::new_with_data(&self.context, &item.lines),
                    normals: VertexBuffer::new_with_data(&self.context, &normals),
                    vertex_count: item.lines.len() as u32,
                    aabb: AxisAlignedBoundingBox::new_with_positions(&item.lines),
                    transformation: Mat4::identity(),
                    vertex_shader: self.line_vertex_shader.clone(),
                },
                SectionMaterial {
                    physical: line_material,
                    section: None,
                    depth_only: false,
                },
            ))
        };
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
            shadow_triangles: std::cell::OnceCell::new(),
            shadow_footprint: Default::default(),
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
        }
    }
}

fn solid_material(context: &three_d::core::Context, item: &SceneObject) -> PhysicalMaterial {
    let cpu = CpuMaterial {
        albedo: if item.mesh.colors.is_some() {
            Srgba::WHITE
        } else {
            item.color
        },
        roughness: item.roughness,
        metallic: item.metallic,
        ..CpuMaterial::default()
    };
    let mut material = if item.color.a < 255 {
        PhysicalMaterial::new_transparent(context, &cpu)
    } else {
        PhysicalMaterial::new_opaque(context, &cpu)
    };
    material.render_states.cull = Cull::Back;
    material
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

fn retained_model_indices(
    next: &[SceneObject],
    previous: &[RenderObject],
) -> Option<Vec<(usize, usize)>> {
    if !next.iter().any(|item| item.retain_model) {
        return Some(Vec::new());
    }
    let mut by_row = HashMap::new();
    for (index, item) in previous.iter().enumerate() {
        if let Some(model) = &item.model {
            by_row
                .entry(model.row_id.as_str())
                .and_modify(|slot| *slot = None)
                .or_insert(Some(index));
        }
    }
    next.iter()
        .enumerate()
        .filter(|(_, item)| item.retain_model)
        .map(|(slot, item)| {
            let model = item.model.as_ref()?;
            let index = by_row.remove(model.row_id.as_str())??;
            let old = &previous[index];
            (old.model.as_ref() == Some(model) && old.id == item.id && old.groups == item.groups)
                .then_some((slot, index))
        })
        .collect()
}

fn accepted_placement(mut old: RenderObject, item: SceneObject) -> RenderObject {
    old.explode = item.explode;
    old.body = item.body;
    old.model = item.model;
    old.base_transform = item.base_transform;
    old.pcb_placed = item.pcb_placed;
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
    item.edges_pending = false;
    let generated;
    let segments = match &item.precomputed_edges {
        Some(BoardEdges(segments)) => segments.as_slice(),
        None => {
            generated = edge_segments_from_triangles(item.triangles());
            &generated
        }
    };
    if segments.is_empty() {
        return;
    }
    let edge_material = Renderer::line_material(context);
    item.edges = Some(Gm::new(
        EdgeInstances::new(context, template, segments),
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
    transient: Option<&'a [RenderObject]>,
) -> impl Iterator<Item = &'a RenderObject> + Clone {
    displayed_objects(objects, transient).filter(|o| o.visible)
}

/// Meshes that cast the directional/contact shadows: visible triangle meshes
/// excluding the selection stroke, batched print layers and keycap legends.
fn shadow_casters<'a>(
    objects: &'a [RenderObject],
    transient: Option<&'a [RenderObject]>,
) -> Vec<&'a RenderObject> {
    visible_scene_objects(objects, transient)
        .filter(|o| {
            o.id != "pcb-selection" && !is_print_layer(&o.groups) && !o.triangles().is_empty()
        })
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
    if item.id == "pcb-selection"
        && state.selected_layer != "pcb"
        && !focused_ids.contains(&item.id)
    {
        return false;
    }
    focused_ids.contains(&item.id)
        || !state.hidden.iter().any(|g| {
            g == "Assembly"
                || g == &item.id
                || item.groups.contains(g)
                || (g == "Gaskets"
                    && (item.id.starts_with("gasket:") || item.id.starts_with("gasket-handle:")))
                || (item.id.starts_with("gasket-handle:")
                    && g == &format!("{}:lower", item.id.replacen("gasket-handle:", "gasket:", 1)))
        })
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
    let color = state
        .colors
        .get(&item.id)
        .or_else(|| item.groups.iter().find_map(|group| state.colors.get(group)))
        .or_else(|| {
            item.id
                .starts_with("gasket:")
                .then(|| state.colors.get("Gaskets"))
                .flatten()
        });
    let albedo = color
        .and_then(|value| hex_rgb(value))
        .map(|rgb| Srgba::new(rgb[0], rgb[1], rgb[2], item.base_color.a))
        .unwrap_or(item.base_color);
    let viewer_selected = state
        .selected_ids
        .iter()
        .any(|id| id == &item.id || item.groups.contains(id));
    // Selection tints over (never replaces) the user's saved color so the
    // part stays recognisable; the accent edge below carries the contrast.
    // A live interference tint replaces the albedo outright so red/amber
    // reads unambiguously mid-drag (vertex colours still multiply through).
    item.object.material.physical.albedo = if let Some(tint) = highlight {
        tint
    } else if viewer_selected {
        selection_tint(albedo, &state.theme)
    } else {
        albedo
    };
    let edge_depth_test = if state.show_hidden {
        three_d::DepthTest::Always
    } else {
        three_d::DepthTest::LessOrEqual
    };
    sync_transform(item, state);
    item.object.material.section = clip;
    item.object.material.depth_only = state.mode == "wireframe";
    let selected =
        viewer_selected || item.id == state.selected_layer || focused_ids.contains(&item.id);
    let line_emissive = if selected {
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
    };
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
