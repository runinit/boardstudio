use super::super::*;
use super::translucent::{
    AssemblyClass, apply_assembly_translucency, classify_object, is_companion_half_object,
    set_line_material_state, set_material_albedo, strip_half_prefix,
};
use std::collections::HashMap;

pub(super) struct BatchStateEnv<'a> {
    pub(super) context: &'a three_d::core::Context,
    pub(super) edge_template: &'a Rc<EdgeTemplate>,
    pub(super) state: &'a DisplayState,
    pub(super) focused_ids: &'a [String],
    pub(super) clip: Option<Vec4>,
    pub(super) live_highlights: &'a HashMap<String, Srgba>,
    pub(super) assembly_roles: &'a HashMap<String, AssemblyClass>,
}

impl<'a> BatchStateEnv<'a> {
    pub(super) fn from_parts(
        gpu: &'a GpuResources,
        state: &'a DisplayState,
        focused_ids: &'a [String],
        live_highlights: &'a HashMap<String, Srgba>,
        assembly_roles: &'a HashMap<String, AssemblyClass>,
        clip: Option<Vec4>,
    ) -> Self {
        Self {
            context: &gpu.context,
            edge_template: &gpu.edge_template,
            state,
            focused_ids,
            clip,
            live_highlights,
            assembly_roles,
        }
    }
}

impl Renderer {
    /// Dark line material shared by edge and wire overlays.
    pub(super) fn line_material(context: &three_d::core::Context) -> PhysicalMaterial {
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

    /// Apply current display state only to interactive editing handles without
    /// scanning scene objects, updating section planes, or rebuilding shadows.
    pub(in crate::wasm) fn apply_handle_state(&mut self) {
        let env = BatchStateEnv::from_parts(
            &self.gpu,
            &self.scene.state,
            &self.scene.focused_ids,
            &self.live_preview.live_highlights,
            &self.scene.assembly_roles,
            self.scene.section_clip,
        );
        for item in &mut self.scene.handles {
            sync_item_visibility_edges_and_state(item, &env, false);
        }
    }

    pub(in crate::wasm) fn apply_state(&mut self) {
        self.apply_state_inner(true);
    }

    /// Same visibility/colour/edge refresh as `apply_state` without touching
    /// shadow maps: selection- and colour-only `setState` packets keep cached
    /// uploads.
    pub(in crate::wasm) fn apply_state_no_shadows(&mut self) {
        self.apply_state_inner(false);
    }

    fn has_any_renderables(&self) -> bool {
        !self.scene.objects.is_empty()
            || !self.scene.batches.is_empty()
            || !self.scene.handles.is_empty()
            || self.live_preview.transient_board.is_some()
            || !self.live_preview.proxies.is_empty()
    }

    fn apply_lighting_and_ground_theme(&mut self) {
        let dark = self.scene.state.theme == "dark";
        self.lighting.ambient.intensity = if dark { 0.28 } else { 0.36 };
        self.lighting.light.intensity = if dark { 1.95 } else { 2.35 };
        self.lighting.fill.intensity = if dark { 0.48 } else { 0.58 };
        self.lighting.rim.intensity = if dark { 0.58 } else { 0.45 };
        self.lighting.ground.apply_theme(
            &self.scene.state.theme,
            &self.scene.state.view,
            self.scene.state.explode_amount,
        );
    }

    fn update_all_visibility(&mut self) {
        for item in self
            .scene
            .objects
            .iter_mut()
            .chain(&mut self.scene.handles)
            .chain(self.live_preview.transient_board.iter_mut().flatten())
            .chain(&mut self.live_preview.proxies)
        {
            item.visible = object_visible(
                item,
                &self.scene.state,
                &self.scene.focused_ids,
                &self.scene.assembly_roles,
            );
        }
        for batch in &mut self.scene.batches {
            batch.update_member_visibility(
                &self.scene.state,
                &self.scene.focused_ids,
                &self.scene.assembly_roles,
            );
        }
    }

    fn update_section_clip(&mut self) -> Option<Vec4> {
        let clip = if self.scene.state.view == "section" {
            let (equation, center, radius) = self.section_equation();
            let rotation = match self.scene.state.section_plane.as_str() {
                "XY" => Mat4::identity(),
                "XZ" => Mat4::from_angle_x(three_d::degrees(90.)),
                _ => Mat4::from_angle_y(three_d::degrees(90.)),
            };
            self.gpu.section_plane.geometry.set_transformation(
                Mat4::from_translation(center) * rotation * Mat4::from_scale(radius),
            );
            Some(equation)
        } else {
            None
        };
        self.scene.section_clip = clip;
        clip
    }

    fn apply_scene_item_states(&mut self, clip: Option<Vec4>) {
        let _edges_span = PerfSpan::new("bs:apply_state_edges");
        for item in self
            .scene
            .objects
            .iter_mut()
            .chain(self.live_preview.transient_board.iter_mut().flatten())
        {
            ensure_edges(
                &self.gpu.context,
                &self.gpu.edge_template,
                item,
                &self.scene.state,
                true,
            );
            let highlight = self.live_preview.live_highlights.get(&item.id).copied();
            apply_object_state(
                item,
                &self.scene.state,
                &self.scene.focused_ids,
                &self.scene.assembly_roles,
                clip,
                highlight,
            );
        }
        {
            let env = BatchStateEnv::from_parts(
                &self.gpu,
                &self.scene.state,
                &self.scene.focused_ids,
                &self.live_preview.live_highlights,
                &self.scene.assembly_roles,
                clip,
            );
            for batch in &mut self.scene.batches {
                batch.apply_state(&env, false);
            }
        }
        for item in self
            .scene
            .handles
            .iter_mut()
            .chain(&mut self.live_preview.proxies)
        {
            ensure_edges(
                &self.gpu.context,
                &self.gpu.edge_template,
                item,
                &self.scene.state,
                false,
            );
            let highlight = self.live_preview.live_highlights.get(&item.id).copied();
            apply_object_state(
                item,
                &self.scene.state,
                &self.scene.focused_ids,
                &self.scene.assembly_roles,
                clip,
                highlight,
            );
        }
    }

    fn apply_state_inner(&mut self, update_shadows: bool) {
        self.apply_lighting_and_ground_theme();
        if !self.has_any_renderables() {
            self.scene.section_clip = None;
            self.sync_legends();
            if update_shadows {
                self.scene.state_dirty = false;
                if self.lighting.directional_shadow_key.is_some()
                    || self.lighting.desired_directional_shadow_key.is_some()
                    || self.lighting.ground.has_scene_shadow()
                {
                    self.update_shadows();
                }
            }
            return;
        }
        if update_shadows {
            self.scene.state_dirty = false;
        }
        self.update_all_visibility();
        let clip = self.update_section_clip();
        self.apply_scene_item_states(clip);
        self.sync_legends();
        if update_shadows {
            let _shadows_span = PerfSpan::new("bs:apply_state_shadows");
            self.update_shadows();
        }
    }
}

pub(super) fn sync_item_visibility_edges_and_state(
    item: &mut RenderObject,
    env: &BatchStateEnv<'_>,
    is_scene_object: bool,
) {
    item.visible = object_visible(item, env.state, env.focused_ids, env.assembly_roles);
    ensure_edges(
        env.context,
        env.edge_template,
        item,
        env.state,
        is_scene_object,
    );
    let highlight = env.live_highlights.get(&item.id).copied();
    apply_object_state(
        item,
        env.state,
        env.focused_ids,
        env.assembly_roles,
        env.clip,
        highlight,
    );
}

pub(super) fn solid_material(
    context: &three_d::core::Context,
    item: &SceneObject,
) -> PhysicalMaterial {
    material_from_parts(
        context,
        item.color,
        item.roughness,
        item.metallic,
        item.has_vertex_colors(),
    )
}

pub(super) fn update_reused_material(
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

pub(in crate::wasm) fn shows_all_edges(state: &DisplayState) -> bool {
    matches!(state.mode.as_str(), "hybrid" | "wireframe") || state.show_hidden
}

pub(in crate::wasm) fn displays_edges(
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
        && (super::super::scene::is_keycap_body_id(&item.id)
            || item.groups.iter().any(|g| g == "Keycaps"))
    {
        return false;
    }
    shows_all_edges(state)
}

pub(super) fn ensure_edges(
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
            if let Some(tpl) = &item.shared_template {
                let Some(instances) = tpl.gpu_edges(context, template, item.local_aabb) else {
                    return;
                };
                instances
            } else {
                let generated = edge_segments_from_triangles(item.triangles());
                if generated.is_empty() {
                    return;
                }
                EdgeInstances::new(context, template, &generated, item.local_aabb)
            }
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

/// Place `item` at its exploded-view offset times its live pose and base transform.
pub(super) fn sync_transform(item: &mut RenderObject, state: &DisplayState) {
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

pub(super) fn object_visible(
    item: &RenderObject,
    state: &DisplayState,
    focused_ids: &[String],
    roles: &HashMap<String, AssemblyClass>,
) -> bool {
    let class = classify_object(&item.id, &item.groups, roles);
    member_visible(&item.id, &item.groups, state, focused_ids, class)
}

pub(super) fn member_visible(
    id: &str,
    groups: &[String],
    state: &DisplayState,
    focused_ids: &[String],
    class: AssemblyClass,
) -> bool {
    let bare = strip_half_prefix(id);
    if bare == "pcb-selection"
        && strip_half_prefix(&state.selected_layer) != "pcb"
        && !focused_ids.iter().any(|f| f == id)
    {
        return false;
    }
    if is_companion_half_object(groups, id)
        && !state.companion_half_visible()
        && !focused_ids.iter().any(|f| f == id)
    {
        return false;
    }
    if focused_ids.iter().any(|f| f == id) {
        return true;
    }
    if state.force_show_hardware && class == AssemblyClass::OpaqueHardware {
        return !state.hidden.iter().any(|g| g == "Assembly");
    }
    !state.hidden.iter().any(|g| {
        g == "Assembly"
            || g == id
            || g == bare
            || groups.contains(g)
            || (g == "Gaskets"
                && (bare.starts_with("gasket:") || bare.starts_with("gasket-handle:")))
            || (bare.starts_with("gasket-handle:")
                && g == &format!("{}:lower", bare.replacen("gasket-handle:", "gasket:", 1)))
    })
}

pub(super) fn resolve_effective_albedo<S: AsRef<str>>(
    id: &str,
    groups: &[S],
    base_color: Srgba,
    state: &DisplayState,
    highlight: Option<Srgba>,
    class: AssemblyClass,
) -> (Srgba, bool) {
    let (albedo, viewer_selected) = resolve_albedo(id, groups, base_color, state, highlight);
    let final_albedo = if highlight.is_some() {
        albedo
    } else {
        let dimmed =
            if state.dim_non_selected && !viewer_selected && class != AssemblyClass::LiveProxy {
                dim_non_selected_albedo(albedo, &state.theme)
            } else {
                albedo
            };
        apply_assembly_translucency(dimmed, class, state.is_translucent_assembly())
    };
    (final_albedo, viewer_selected)
}

pub(super) fn resolve_albedo<S: AsRef<str>>(
    id: &str,
    groups: &[S],
    base_color: Srgba,
    state: &DisplayState,
    highlight: Option<Srgba>,
) -> (Srgba, bool) {
    let color = if state.colors.is_empty() {
        None
    } else {
        let bare = strip_half_prefix(id);
        state
            .colors
            .get(id)
            .or_else(|| (bare != id).then(|| state.colors.get(bare)).flatten())
            .or_else(|| {
                groups
                    .iter()
                    .find_map(|group| state.colors.get(group.as_ref()))
            })
            .or_else(|| {
                bare.starts_with("gasket:")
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
            .any(|sel| sel == id || groups.iter().any(|g| g.as_ref() == sel));
    let final_albedo = if let Some(tint) = highlight {
        tint
    } else if viewer_selected {
        selection_tint(albedo, &state.theme)
    } else {
        albedo
    };
    (final_albedo, viewer_selected)
}

pub(super) fn material_from_parts(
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

pub(super) fn make_world_lines(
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
            positions: Rc::new(VertexBuffer::new_with_data(context, points)),
            normals: Rc::new(VertexBuffer::new_with_data(context, &normals)),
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

pub(super) fn apply_batch_render_object_state(
    item: &mut RenderObject,
    albedo: Srgba,
    selected: bool,
    state: &DisplayState,
    clip: Option<Vec4>,
) {
    set_material_albedo(&mut item.object.material, albedo);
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
    let edge_alpha = if state.is_translucent_assembly()
        && albedo.a < 255
        && !selected
        && state.mode != "wireframe"
    {
        145
    } else if state.dim_non_selected && !selected && state.mode != "wireframe" {
        155
    } else {
        255
    };
    if let Some(edges) = &mut item.edges {
        set_line_material_state(
            &mut edges.material,
            line_emissive,
            edge_alpha,
            edge_depth_test,
            clip,
        );
    }
    if let Some(lines) = &mut item.lines {
        set_line_material_state(
            &mut lines.material,
            line_emissive,
            edge_alpha,
            edge_depth_test,
            clip,
        );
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
pub(super) fn apply_object_state(
    item: &mut RenderObject,
    state: &DisplayState,
    focused_ids: &[String],
    roles: &HashMap<String, AssemblyClass>,
    clip: Option<Vec4>,
    highlight: Option<Srgba>,
) {
    // The handle overlay's red/orange validity cue must survive dimming.
    let highlight = highlight.or_else(|| {
        (state.dim_non_selected && item.handle_length.is_some()).then_some(item.base_color)
    });
    let class = classify_object(&item.id, &item.groups, roles);
    let (final_albedo, viewer_selected) = resolve_effective_albedo(
        &item.id,
        &item.groups,
        item.base_color,
        state,
        highlight,
        class,
    );
    let selected = viewer_selected
        || (!state.selected_layer.is_empty() && item.id == state.selected_layer)
        || focused_ids.contains(&item.id);
    let clip = if item.handle_length.is_some() {
        state.handle_clip(clip)
    } else {
        clip
    };
    apply_batch_render_object_state(item, final_albedo, selected, state, clip);
}

/// Blend `base` toward the 2D workbench blue selection accent (`--primary` /
/// `--geometry-key`: `#3858D6` light, `#9AADFF` dark) so selected parts read
/// crisply against both light and dark studio backgrounds.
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

/// Desaturate and gently soften non-selected scene parts during placement/drag
/// modes so the moving part and its cavity clearance stand out clearly.
fn dim_non_selected_albedo(base: Srgba, theme: &str) -> Srgba {
    let luma = 0.299 * f32::from(base.r) + 0.587 * f32::from(base.g) + 0.114 * f32::from(base.b);
    let (neutral, neutral_weight, desat_weight): (f32, f32, f32) = if theme == "dark" {
        (58.0, 0.42, 0.55)
    } else {
        (206.0, 0.38, 0.55)
    };
    let soften = |channel: u8| {
        let desat = f32::from(channel) * (1.0 - desat_weight) + luma * desat_weight;
        let muted = desat * (1.0 - neutral_weight) + neutral * neutral_weight;
        muted.clamp(0.0, 255.0).round() as u8
    };
    Srgba::new(soften(base.r), soften(base.g), soften(base.b), base.a)
}
