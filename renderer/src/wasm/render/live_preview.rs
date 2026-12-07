use super::super::*;
use super::materials::{
    BatchStateEnv, apply_object_state, sync_item_visibility_edges_and_state, sync_transform,
};

impl Renderer {
    /// Set each scene and proxy object's live pose (`None` returns it to the
    /// accepted/authored placement) and sync only changed transforms.
    pub(in crate::wasm) fn set_object_poses(&mut self, pose_for: impl Fn(&str) -> Option<Mat4>) {
        let mut changed = false;
        for item in self
            .scene
            .objects
            .iter_mut()
            .chain(&mut self.live_preview.proxies)
        {
            let next = pose_for(&item.id).unwrap_or_else(Mat4::identity);
            if item.pose != next {
                item.pose = next;
                sync_transform(item, &self.scene.state);
                changed |= scene::is_keycap_body_id(&item.id);
            }
        }
        {
            let env = BatchStateEnv::from_parts(
                &self.gpu,
                &self.scene.state,
                &self.scene.focused_ids,
                &self.live_preview.live_highlights,
                &self.scene.assembly_roles,
                self.scene.section_clip,
            );
            for batch in &mut self.scene.batches {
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
                    batch.apply_state(&env, false);
                }
            }
        }
        if changed {
            self.sync_legends();
        }
    }

    /// Return every scene object to its accepted placement and drop the
    /// transient board, live proxies and highlight tints together — the
    /// single clear path shared by `null`, `setScene` and `resetView`.
    pub(in crate::wasm) fn clear_live_preview(&mut self) {
        self.set_object_poses(|_| None);
        self.live_preview.clear_transient_board();
        self.live_preview.proxies.clear();
        // Nothing to un-tint when no highlight was ever applied (Layout
        // drags stay at zero tint overhead).
        if !self.live_preview.live_highlights.is_empty() {
            self.live_preview.live_highlights.clear();
            self.refresh_live_tints();
        }
        self.live_preview.live_preview_active = false;
    }

    /// Swap in a validated proxy set, reusing the GPU upload of any proxy
    /// whose mesh fingerprint is unchanged (so resending the gesture's
    /// proxies each frame still uploads once).
    pub(in crate::wasm) fn replace_proxies(&mut self, objects: Vec<SceneObject>) {
        let mut previous = std::mem::take(&mut self.live_preview.proxies);
        self.live_preview.proxies = objects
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
        let env = BatchStateEnv::from_parts(
            &self.gpu,
            &self.scene.state,
            &self.scene.focused_ids,
            &self.live_preview.live_highlights,
            &self.scene.assembly_roles,
            self.scene.section_clip,
        );
        for item in &mut self.live_preview.proxies {
            sync_item_visibility_edges_and_state(item, &env, false);
        }
    }

    /// Re-apply colours/clip/transforms under the current tint set without
    /// rescanning the scene for the section plane (per-frame tint updates).
    pub(in crate::wasm) fn refresh_live_tints(&mut self) {
        for item in self
            .scene
            .objects
            .iter_mut()
            .chain(self.live_preview.transient_board.iter_mut().flatten())
            .chain(&mut self.live_preview.proxies)
        {
            let highlight = self.live_preview.live_highlights.get(&item.id).copied();
            apply_object_state(
                item,
                &self.scene.state,
                &self.scene.focused_ids,
                &self.scene.assembly_roles,
                self.scene.section_clip,
                highlight,
            );
        }
        let env = BatchStateEnv::from_parts(
            &self.gpu,
            &self.scene.state,
            &self.scene.focused_ids,
            &self.live_preview.live_highlights,
            &self.scene.assembly_roles,
            self.scene.section_clip,
        );
        for batch in &mut self.scene.batches {
            batch.apply_state(&env, false);
        }
    }

    /// Re-tessellate the board body and selection stroke for a live outline,
    /// reusing them while the outline is unchanged.
    pub(in crate::wasm) fn set_transient_board(
        &mut self,
        outline: TransientBoardOutlineInput,
    ) -> Result<(), JsValue> {
        let Some(base) = self.scene.board_base.as_ref() else {
            self.live_preview.clear_transient_board();
            return Ok(());
        };
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        self.scene.state.theme.hash(&mut hash);
        outline.keep_holes.hash(&mut hash);
        for contour in &outline.contours {
            contour.hole.hash(&mut hash);
            contour.points.len().hash(&mut hash);
            for point in &contour.points {
                point.map(f32::to_bits).hash(&mut hash);
            }
        }
        let fingerprint = hash.finish();
        if self.live_preview.transient_board_fingerprint == Some(fingerprint) {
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
            &self.scene.state.theme,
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
                board_selection_color(&self.scene.state.theme),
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
        let env = BatchStateEnv::from_parts(
            &self.gpu,
            &self.scene.state,
            &self.scene.focused_ids,
            &self.live_preview.live_highlights,
            &self.scene.assembly_roles,
            self.scene.section_clip,
        );
        for item in &mut objects {
            sync_item_visibility_edges_and_state(item, &env, true);
        }
        self.live_preview.transient_board = Some(objects);
        self.live_preview.transient_board_fingerprint = Some(fingerprint);
        Ok(())
    }
}

/// Validate a live frame's tint set into per-id colours (last entry wins).
/// Rejects wrong-length or non-finite RGBA so the caller can keep the last
/// good frame untouched; finite components clamp into `0.0..=1.0`.
pub(in crate::wasm) fn validate_live_highlights(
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
pub(in crate::wasm) fn build_live_proxies(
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
