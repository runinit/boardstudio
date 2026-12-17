use super::*;

/// Steps of `warmProgramsStep`; each compiles at most a couple of programs.
pub(super) const WARM_PROGRAM_STEPS: u32 = 13;

impl Renderer {
    #[cfg(test)]
    pub(super) fn warm_programs_impl(&mut self) -> Result<(), JsValue> {
        for step in 0..WARM_PROGRAM_STEPS {
            self.warm_programs_step_impl(step)?;
        }
        Ok(())
    }

    pub(super) fn warm_programs_step_impl(&mut self, step: u32) -> Result<bool, JsValue> {
        let _span = PerfSpan::new("bs:warm_programs");
        match step {
            0 => self.warm_stage_scene()?,
            // Steps 1..=4 run before `flush_directional_shadow`, so `self.lighting.light`
            // has no shadow map and compiles the no-shadow variants used by
            // live preview, section view and wireframe; steps 7..=10 warm the
            // shadowed programs after the depth map exists.
            1 | 7 => self.warm_draw_solids(true),
            2 | 8 => self.warm_draw_solids(false),
            3 | 9 => self.warm_draw(
                self.scene
                    .objects
                    .iter()
                    .filter_map(|o| o.edges.as_ref())
                    .take(1),
            ),
            4 | 10 => self.warm_draw(self.scene.objects.iter().filter_map(|o| o.lines.as_ref())),
            5 => self.flush_directional_shadow(),
            6 => {
                let target = RenderTarget::screen(
                    &self.gpu.context,
                    self.camera_rig.width,
                    self.camera_rig.height,
                );
                let scissor = self.camera_rig.camera.viewport().into();
                target.clear_partially(scissor, ClearState::color_and_depth(0., 0., 0., 0., 1.));
                self.lighting.ground.render(
                    &target,
                    &self.camera_rig.camera,
                    self.camera_rig.fov_y_degrees,
                );
            }
            11 => self.prepare_legend_program()?,
            _ => self.warm_finish(),
        }
        Ok(step + 1 < WARM_PROGRAM_STEPS)
    }

    fn warm_draw_solids(&self, has_colors: bool) {
        let solids = self
            .scene
            .objects
            .iter()
            .filter(|o| o.object.geometry.has_colors() == has_colors)
            .map(|o| &o.object);
        self.warm_draw(solids);
    }

    /// Draw `objects` once into the canvas with the scene lights.
    fn warm_draw<'a>(&self, objects: impl IntoIterator<Item = impl three_d::Object + 'a>) {
        let lights = self.lighting.lights();
        let target = RenderTarget::screen(
            &self.gpu.context,
            self.camera_rig.width,
            self.camera_rig.height,
        );
        let scissor = self.camera_rig.camera.viewport().into();
        target.render_partially(scissor, &self.camera_rig.camera, objects, &lights);
    }

    fn warm_stage_scene(&mut self) -> Result<(), JsValue> {
        self.resize(8, 8);
        let tri_pos = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        ];
        let tri_norm = vec![Vec3::new(0.0, 0.0, 1.0); 3];
        let tri_idx = Indices::U32(vec![0, 1, 2]);
        let make_obj = |id: &str, color: Srgba, vertex_colors: bool, with_lines: bool| {
            let mut mesh = CpuMesh {
                positions: Positions::F32(tri_pos.clone()),
                normals: Some(tri_norm.clone()),
                indices: tri_idx.clone(),
                ..CpuMesh::default()
            };
            if vertex_colors {
                mesh.colors = Some(vec![color; 3]);
            }
            SceneObject {
                id: id.to_owned(),
                groups: vec![id.to_owned()],
                body: None,
                explode: 0.0,
                base_transform: Mat4::identity(),
                pcb_placed: false,
                mesh: Rc::new(mesh),
                raw_mesh: None,
                template: None,
                color,
                roughness: 0.78,
                metallic: 0.0,
                lines: if with_lines {
                    vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0)]
                } else {
                    Vec::new()
                },
                geometry_hash: None,
                cached_fingerprint: None,
                model: None,
                retain_model: false,
                precomputed_edges: None,
                shadow_caps: None,
            }
        };
        let mut synthetic = BuiltScene::empty();
        for (id, color, vertex_colors, with_lines) in [
            ("warm-board", Srgba::new(40, 110, 70, 255), true, false),
            ("warm-opaque", Srgba::new(180, 180, 180, 255), false, false),
            (
                "warm-transparent",
                Srgba::new(180, 180, 180, 128),
                false,
                false,
            ),
            ("warm-lines", Srgba::new(180, 180, 180, 255), false, true),
        ] {
            synthetic
                .objects
                .push(make_obj(id, color, vertex_colors, with_lines));
        }
        self.scene.state = DisplayState {
            mode: "hybrid".into(),
            view: "assembled".into(),
            theme: "dark".into(),
            ..DisplayState::default()
        };
        self.accept_scene(synthetic)?;
        Ok(())
    }

    /// Compile the supersample blit, then reset back to an empty, unrendered
    /// state so the first real scene behaves like a brand-new renderer.
    fn warm_finish(&mut self) {
        self.render_supersampled();
        self.reset_warm_scene_impl();
    }

    pub(super) fn reset_warm_scene_impl(&mut self) {
        self.scene.objects.clear();
        self.scene.batches.clear();
        self.scene.legends = None;
        self.camera_rig.reset_warm_bounds();
        self.scene.board_base = None;
        self.live_preview.clear_transient_board();
        self.scene.focused_ids.clear();
        self.lighting.clear_shadows();
        self.lighting.ground.clear_scene();
        self.scene.state = DisplayState::default();
        self.gpu.has_rendered = false;
    }
}
