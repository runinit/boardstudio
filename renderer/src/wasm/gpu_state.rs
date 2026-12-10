use super::*;

pub(super) struct GpuResources {
    pub(super) context: three_d::core::Context,
    pub(super) gl: WebGl2RenderingContext,
    pub(super) section_plane: Gm<Mesh, SectionMaterial>,
    pub(super) legend_program: Option<Program>,
    pub(super) supersample: Option<SupersamplePass>,
    /// Whether the 2x2 supersample pass may allocate/run. Coarse-pointer
    /// (mobile) hosts and the `setSupersampleEnabled` API turn it off.
    pub(super) supersample_enabled: bool,
    /// Set while a camera gesture is active; the supersample pass is skipped so
    /// drag frames render straight to the native MSAA framebuffer.
    pub(super) interactive: bool,
    pub(super) max_texture_size: Option<u32>,
    /// Cached vertex shader for `WorldLines`, built once so uploads never allocate a dummy mesh.
    pub(super) line_vertex_shader: String,
    /// Corner/index buffers shared by every instanced edge object.
    pub(super) edge_template: Rc<EdgeTemplate>,
    /// Tracks whether the first `render()` call has completed (for `bs:first_draw`).
    pub(super) has_rendered: bool,
}

impl GpuResources {
    pub(super) fn new(canvas: HtmlCanvasElement) -> Result<(Self, GroundStage), JsValue> {
        let options = Object::new();
        Reflect::set(&options, &JsValue::from_str("alpha"), &JsValue::TRUE)?;
        Reflect::set(&options, &JsValue::from_str("antialias"), &JsValue::TRUE)?;
        Reflect::set(&options, &JsValue::from_str("depth"), &JsValue::TRUE)?;
        let gl = canvas
            .get_context_with_context_options("webgl2", options.as_ref())?
            .ok_or_else(|| JsValue::from_str("WebGL2 is unavailable"))?
            .dyn_into::<WebGl2RenderingContext>()
            .map_err(|_| JsValue::from_str("WebGL2 is unavailable"))?;
        let max_texture_size = gl
            .get_parameter(WebGl2RenderingContext::MAX_TEXTURE_SIZE)
            .ok()
            .and_then(|value| value.as_f64())
            .map(|size| size as u32);
        let low_level = three_d::context::Context::from_webgl2_context(gl.clone());
        #[expect(
            clippy::arc_with_non_send_sync,
            reason = "three-d 0.19.0 requires Arc<Context>; WebGL2 context and renderer stay on the page thread"
        )]
        let context = three_d::core::Context::from_gl_context(Arc::new(low_level))
            .map_err(|error| JsValue::from_str(&error.to_string()))?;
        let ground = GroundStage::new(&context);
        let line_vertex_shader = Mesh::new(
            &context,
            &CpuMesh {
                positions: Positions::F32(Vec::new()),
                indices: Indices::U32(Vec::new()),
                normals: Some(Vec::new()),
                ..CpuMesh::default()
            },
        )
        .vertex_shader_source();
        let edge_template = Rc::new(EdgeTemplate::new(&context));
        let section_plane = {
            let mut material = PhysicalMaterial::new_transparent(
                &context,
                &CpuMaterial {
                    albedo: Srgba::new(92, 165, 235, 55),
                    roughness: 1.,
                    ..CpuMaterial::default()
                },
            );
            material.render_states.cull = Cull::None;
            material.render_states.write_mask = three_d::WriteMask::COLOR;
            Gm::new(
                Mesh::new(&context, &CpuMesh::square()),
                SectionMaterial {
                    physical: material,
                    section: None,
                    depth_only: false,
                },
            )
        };
        Ok((
            Self {
                context,
                gl,
                section_plane,
                legend_program: None,
                supersample: None,
                supersample_enabled: true,
                interactive: false,
                max_texture_size,
                line_vertex_shader,
                edge_template,
                has_rendered: false,
            },
            ground,
        ))
    }

    pub(super) fn resize_supersample(&mut self, width: u32, height: u32) {
        if !self.supersample_enabled {
            self.supersample = None;
            return;
        }
        if self
            .supersample
            .as_mut()
            .is_some_and(|ss| ss.resize(width, height))
        {
            return;
        }
        if let Some(limit) = self.max_texture_size {
            let previous_allocated = self
                .supersample
                .as_ref()
                .map_or([0, 0], SupersamplePass::allocated_size);
            // Release the undersized FBO before allocating a larger one so peak GPU memory never doubles.
            self.supersample = None;
            self.supersample = SupersamplePass::new(
                &self.context,
                &self.gl,
                width,
                height,
                previous_allocated,
                limit,
            );
        }
    }

    pub(super) fn clear_supersample(&mut self) {
        self.supersample = None;
    }

    pub(super) fn clear_program_cache(&mut self) {
        // Cached Programs hold cloned Contexts. Empty the cache to break that
        // ownership cycle before the renderer's final Context is dropped.
        if let Ok(mut programs) = self.context.programs.write() {
            programs.clear();
        }
    }
}

pub(super) struct LightingAndShadows {
    pub(super) light: DirectionalLight,
    pub(super) fill: DirectionalLight,
    pub(super) rim: DirectionalLight,
    pub(super) ambient: AmbientLight,
    pub(super) ground: GroundStage,
    pub(super) directional_shadow_key: Option<u64>,
    /// Key the directional map should show once flushed; the 1024px depth
    /// pass itself runs lazily at the top of `render()`.
    pub(super) desired_directional_shadow_key: Option<u64>,
    /// True while the GPU map lags `desired_directional_shadow_key`.
    pub(super) directional_shadow_dirty: bool,
}

impl LightingAndShadows {
    pub(super) fn new(context: &three_d::core::Context, ground: GroundStage) -> Self {
        Self {
            light: DirectionalLight::new(
                context,
                2.35,
                Srgba::WHITE,
                Vec3::new(-0.42, 0.48, -0.77).normalize(),
            ),
            fill: DirectionalLight::new(
                context,
                0.58,
                Srgba::new(190, 206, 255, 255),
                Vec3::new(0.62, -0.52, -0.58).normalize(),
            ),
            rim: DirectionalLight::new(
                context,
                0.45,
                Srgba::new(235, 242, 255, 255),
                Vec3::new(0.15, -0.82, 0.55).normalize(),
            ),
            ambient: AmbientLight::new(context, 0.36, Srgba::WHITE),
            ground,
            directional_shadow_key: None,
            desired_directional_shadow_key: None,
            directional_shadow_dirty: false,
        }
    }

    pub(super) fn lights(&self) -> [&dyn three_d::Light; 4] {
        [&self.light, &self.fill, &self.rim, &self.ambient]
    }

    pub(super) fn clear_shadows(&mut self) {
        self.light.clear_shadow_map();
        self.directional_shadow_key = None;
        self.desired_directional_shadow_key = None;
        self.directional_shadow_dirty = false;
    }
}

#[derive(Default)]
pub(super) struct SceneStore {
    pub(super) state: DisplayState,
    /// Set by `resetView` so a subsequent `setState({})` still forces a full
    /// refresh instead of short-circuiting on default `DisplayState` equality.
    pub(super) state_dirty: bool,
    pub(super) revision: u64,
    pub(super) objects: Vec<RenderObject>,
    pub(super) batches: Vec<MeshBatch>,
    pub(super) handles: Vec<RenderObject>,
    pub(super) legends: Option<LegendBatch>,
    pub(super) focused_ids: Vec<String>,
    /// Accepted board context a live outline drag re-tessellates against.
    pub(super) board_base: Option<BoardBaseContext>,
    pub(super) mechanical_stack: Vec<StackLayerInput>,
    /// Section clip last applied by `apply_state`, reused for transient objects
    /// so a drag frame never rescans every triangle for the section plane.
    pub(super) section_clip: Option<Vec4>,
    /// Monotonic accepted-scene pick order assigned to standalone objects,
    /// batch members, and incrementally upserted bodies.
    pub(super) next_scene_order: usize,
    /// Optional explicit assembly role overrides keyed by render-object id.
    pub(super) assembly_roles: std::collections::HashMap<String, render::AssemblyClass>,
}

#[derive(Default)]
pub(super) struct LivePreviewState {
    /// Live outline-drag board body and selection stroke. While present they
    /// replace the accepted board body and its print layers (`scene_objects`).
    pub(super) transient_board: Option<Vec<RenderObject>>,
    pub(super) transient_board_fingerprint: Option<u64>,
    /// Transient live-drag proxy meshes, rendered with the scene but never
    /// picked, focused, or counted in scene bounds.
    pub(super) proxies: Vec<RenderObject>,
    /// Live interference tint overrides by render-object id, applied over
    /// saved/selection colours at state-application time.
    pub(super) live_highlights: std::collections::HashMap<String, Srgba>,
    pub(super) live_preview_active: bool,
}

impl LivePreviewState {
    pub(super) fn clear_transient_board(&mut self) {
        self.transient_board = None;
        self.transient_board_fingerprint = None;
    }
}
