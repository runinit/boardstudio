use super::*;

impl Renderer {
    pub(super) fn projected_bounds(
        &self,
        predicate: impl Fn(&RenderObject) -> bool,
    ) -> (Vec3, Vec3) {
        bounds_of(
            self.visible_objects()
                .filter(|object| predicate(object))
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
                }),
        )
    }

    pub(super) fn render_impl(&mut self) -> Result<(), JsValue> {
        let _span = PerfSpan::new(if self.gpu.has_rendered {
            "bs:render"
        } else {
            self.gpu.has_rendered = true;
            "bs:first_draw"
        });
        // Coalesced directional shadow pass: `patchBodies`/`setState` storms
        // only mark it dirty, so at most one 1024px depth render happens here
        // right before the first visible frame that needs it.
        {
            let _span = PerfSpan::new("bs:shadow_pass");
            self.flush_directional_shadow();
        }
        {
            let _span = PerfSpan::new("bs:draw_pass");
            self.prepare_translucent_batches(self.camera_rig.camera.position());
            if !self.render_supersampled() {
                let target = RenderTarget::screen(
                    &self.gpu.context,
                    self.camera_rig.width,
                    self.camera_rig.height,
                );
                self.render_into(&target, &self.camera_rig.camera);
            }
        }
        Ok(())
    }

    pub(super) fn render_supersampled(&self) -> bool {
        if !crate::aa_size::supersample_allowed(self.gpu.supersample_enabled, self.gpu.interactive)
        {
            return false;
        }
        let Some(ss) = self
            .gpu
            .supersample
            .as_ref()
            .filter(|ss| ss.is_active(self.camera_rig.width, self.camera_rig.height))
        else {
            return false;
        };
        let mut ss_camera = self.camera_rig.camera.clone();
        ss_camera.set_viewport(ss.viewport());
        self.render_into(ss.render_target(), &ss_camera);
        ss.blit_to_screen(&self.gpu.context);
        true
    }

    fn prepare_translucent_batches(&mut self, camera_pos: Vec3) {
        let view = &self.scene.state.view;
        let explode_amount = self.scene.state.explode_amount;
        for batch in &mut self.scene.batches {
            batch.sort_translucent_members_for_camera(camera_pos, view, explode_amount);
        }
    }

    fn render_into(&self, target: &RenderTarget<'_>, camera: &Camera) {
        let scissor = camera.viewport().into();
        target.clear_partially(scissor, ClearState::color_and_depth(0., 0., 0., 0., 1.));
        self.lighting
            .ground
            .render(target, camera, self.camera_rig.fov_y_degrees);
        let lights = self.lighting.lights();
        // Live proxies draw with the scene (they are excluded from picks,
        // bounds and focus by living outside `visible_objects`).
        let proxies = self.live_preview.proxies.iter().filter(|o| o.visible);
        let (opaque, mut translucent): (Vec<&RenderObject>, Vec<&RenderObject>) = self
            .visible_objects()
            .chain(proxies.clone())
            .partition(|o| !o.object.material.physical.is_transparent);
        if !opaque.is_empty() {
            target.render_partially(
                scissor,
                camera,
                opaque.into_iter().map(|o| &o.object),
                &lights,
            );
        }
        if !translucent.is_empty() {
            let camera_pos = camera.position();
            let raw_dir = camera.target() - camera_pos;
            let view_dir = if raw_dir.magnitude2() > 1e-8 {
                raw_dir.normalize()
            } else {
                Vec3::new(0.0, 0.0, -1.0)
            };
            translucent.sort_by(|a, b| {
                render::cmp_translucent_order(
                    camera_pos,
                    view_dir,
                    &self.scene.state.view,
                    self.scene.state.explode_amount,
                    &self.scene.assembly_roles,
                    a,
                    b,
                )
            });
            let frustum = Frustum::new(camera.projection() * camera.view());
            let _ = target.write_partially::<std::convert::Infallible>(scissor, || {
                for item in &translucent {
                    if frustum.contains(item.object.aabb()) {
                        item.object.render(camera, &lights);
                    }
                }
                Ok(())
            });
        }
        if shows_all_edges(&self.scene.state) {
            target.render_partially(
                scissor,
                camera,
                self.visible_objects()
                    .filter(|o| !is_print_layer(&o.groups))
                    .filter(|o| render::displays_edges(o, &self.scene.state, true))
                    .chain(
                        proxies
                            .clone()
                            .filter(|o| render::displays_edges(o, &self.scene.state, false)),
                    )
                    .filter_map(|o| o.edges.as_ref()),
                &lights,
            );
        } else {
            target.render_partially(
                scissor,
                camera,
                self.visible_objects()
                    .filter(|o| {
                        !self.scene.state.selected_layer.is_empty()
                            && o.id == self.scene.state.selected_layer
                    })
                    .filter_map(|o| o.edges.as_ref()),
                &lights,
            );
        }
        target.render_partially(
            scissor,
            camera,
            self.visible_objects()
                .chain(proxies)
                .filter_map(|o| o.lines.as_ref()),
            &lights,
        );
        if let (Some(legends), Some(program)) = (&self.scene.legends, &self.gpu.legend_program) {
            legends.render(target, camera, program, self.scene.section_clip);
        }
        if self.scene.state.view == "section" && self.scene.state.show_section_plane {
            target.render_partially(scissor, camera, [&self.gpu.section_plane], &lights);
        }
        // Editing handles are an overlay: bottom-case mounts must remain
        // visible and reachable through the PCB and retained solids.
        // With no visible handles the depth clear and overlay passes are skipped.
        let visible_handles = self.scene.handles.iter().filter(|o| o.visible);
        if visible_handles.clone().next().is_some() {
            target.clear_partially(scissor, ClearState::depth(1.));
            target.render_partially(
                scissor,
                camera,
                visible_handles.clone().map(|o| &o.object),
                &lights,
            );
            if shows_all_edges(&self.scene.state) {
                target.render_partially(
                    scissor,
                    camera,
                    visible_handles.filter_map(|o| o.edges.as_ref()),
                    &lights,
                );
            }
        }
    }
}
