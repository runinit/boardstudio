mod aa;
mod camera;
mod edges;
mod frame;
mod gpu_mesh;
mod gpu_state;
mod ground;
mod halves;
mod input;
mod legend;
mod objects;
mod pick;
mod render;
mod scene;
mod warmup;

#[cfg(test)]
mod live_preview_tests;
#[cfg(test)]
mod wasm_tests;

use aa::SupersamplePass;
use camera::*;
use edges::{EdgeInstances, EdgeTemplate};
use gpu_mesh::GpuMesh;
use gpu_state::*;
use ground::GroundStage;
use input::*;
use legend::{LegendAtlasInput, LegendBatch, LegendDecalsInput};
use objects::*;
use pick::{LocalRay, PickChunk, PickHits};
use render::{MeshBatch, build_live_proxies, shows_all_edges, validate_live_highlights};
use scene::{
    BOARD_BODY_COLOR, BoardBaseContext, BuiltScene, RawBoardMesh, board_body_mesh,
    board_selection_color, board_selection_meshes, body_base_color, build_scene, push_data,
    push_mesh, push_transformed_lines,
};

use crate::{
    ModelMesh,
    contact_shadow::{BoardShadowCaps, for_each_cpu_mesh_triangle, for_each_raw_triangle},
    decode_stl, decode_wrl, is_stale_scene_revision,
    math::{
        aabb_corners, bounds_of, camera_pan_delta, is_board_body, is_print_layer,
        live_pose_matrices, mcu_model_lift_dir, model_explode_with_mcu_lift, pcb_model_transform,
        physical_pcb_transform,
    },
};
use boardstudio_board_mesh::{
    BoardContour, MeshData, board_mesh, board_mesh_with_cap_indices, feature_edges_from_triangles,
};
// Keep stack helpers private while exercising the same source in native tests.
include!("mechanical.rs");
use js_sys::{Float32Array, Object, Reflect};
use serde::Deserialize;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;
use three_d::{
    AmbientLight, AxisAlignedBoundingBox, Blend, BlendEquationType, BlendMultiplierType, Camera,
    ClearState, ColorTexture, CpuMaterial, CpuMesh, Cull, DepthTexture, DirectionalLight, Effect,
    EffectMaterialId, Frustum, Geometry, GeometryId, Gm, Indices, InnerSpace, Light, Mat4,
    Material, MaterialType, Matrix, Mesh, Object as ThreeDObject, PhysicalMaterial, Positions,
    Program, RenderStates, RenderTarget, SquareMatrix, Srgba, Vec2, Vec3, Vec4, VertexBuffer,
    Viewer, Viewport,
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{HtmlCanvasElement, WebGl2RenderingContext};

const WORLD_LINES_GEOMETRY_ID: GeometryId = GeometryId(1);
const EDGE_INSTANCES_GEOMETRY_ID: GeometryId = GeometryId(2);
const SLIM_MESH_GEOMETRY_ID: GeometryId = GeometryId(3);
const SLIM_MESH_COLORED_GEOMETRY_ID: GeometryId = GeometryId(4);
const GROUND_MATERIAL_ID: EffectMaterialId = EffectMaterialId(0x4752);
const SUPERSAMPLE_MATERIAL_ID: EffectMaterialId = EffectMaterialId(0x4001);

#[wasm_bindgen(inline_js = r#"
export function bsRendererPerfNow() {
    const p = globalThis.performance;
    return p && typeof p.now === 'function' ? p.now() : -1;
}
export function bsRendererPerfMeasure(name, start) {
    if (!(start >= 0)) return;
    const p = globalThis.performance;
    if (!p || typeof p.measure !== 'function') return;
    try {
        p.measure(name, { start });
    } catch (_) {}
}
export function bsRendererPerfMeasureRange(name, start, end) {
    if (!(start >= 0) || !(end >= start)) return;
    const p = globalThis.performance;
    if (!p || typeof p.measure !== 'function') return;
    try {
        p.measure(name, { start, end });
    } catch (_) {}
}
export function bsRendererPackPointRing(points) {
    if (!Array.isArray(points)) return undefined;
    const packed = new Float32Array(points.length * 2);
    for (let i = 0; i < points.length; i++) {
        const point = points[i];
        if (point === null || typeof point !== "object" ||
            Object.getPrototypeOf(point) !== Object.prototype) return undefined;
        const {x, y} = point;
        if (typeof x !== "number" || typeof y !== "number") return undefined;
        packed[i * 2] = x;
        packed[i * 2 + 1] = y;
    }
    return packed;
}
"#)]
extern "C" {
    #[wasm_bindgen(js_name = bsRendererPerfNow)]
    fn perf_now() -> f64;
    #[wasm_bindgen(js_name = bsRendererPerfMeasure)]
    fn perf_measure(name: &str, start: f64);
    #[wasm_bindgen(js_name = bsRendererPerfMeasureRange)]
    fn perf_measure_range(name: &str, start: f64, end: f64);
    #[wasm_bindgen(catch, js_name = bsRendererPackPointRing)]
    fn pack_point_ring(points: &JsValue) -> Result<Option<Float32Array>, JsValue>;
}

struct PerfSpan {
    name: &'static str,
    start: f64,
}

impl PerfSpan {
    #[inline]
    fn new(name: &'static str) -> Self {
        Self {
            name,
            start: perf_now(),
        }
    }
}

impl Drop for PerfSpan {
    #[inline]
    fn drop(&mut self) {
        perf_measure(self.name, self.start);
    }
}

#[wasm_bindgen]
pub struct Renderer {
    gpu: GpuResources,
    camera_rig: CameraRig,
    lighting: LightingAndShadows,
    scene: SceneStore,
    live_preview: LivePreviewState,
}

#[wasm_bindgen]
impl Renderer {
    #[wasm_bindgen(constructor)]
    pub fn new(canvas: HtmlCanvasElement) -> Result<Renderer, JsValue> {
        let _span = PerfSpan::new("bs:renderer_new");
        let (gpu, ground) = GpuResources::new(canvas)?;
        let lighting = LightingAndShadows::new(&gpu.context, ground);
        let camera_rig = CameraRig::new(Viewport::new_at_origo(1, 1));
        Ok(Renderer {
            gpu,
            camera_rig,
            lighting,
            scene: SceneStore::default(),
            live_preview: LivePreviewState::default(),
        })
    }

    #[wasm_bindgen(js_name = resize)]
    pub fn resize(&mut self, width: u32, height: u32) {
        let (width, height) = (width.max(1), height.max(1));
        if (self.camera_rig.width, self.camera_rig.height) == (width, height) {
            return;
        }
        self.camera_rig.width = width;
        self.camera_rig.height = height;
        self.camera_rig
            .camera
            .set_viewport(Viewport::new_at_origo(width, height));
        self.gpu.resize_supersample(width, height);
    }

    /// Enable or disable the 2x2 supersample pass. Coarse-pointer (mobile)
    /// hosts disable it so phones never pay 4x pixels plus a fullscreen blit.
    #[wasm_bindgen(js_name = setSupersampleEnabled)]
    pub fn set_supersample_enabled(&mut self, enabled: bool) {
        self.gpu.supersample_enabled = enabled;
        if enabled {
            self.gpu
                .resize_supersample(self.camera_rig.width, self.camera_rig.height);
        } else {
            self.gpu.clear_supersample();
        }
    }

    /// Toggle interactive-camera mode. While a camera gesture is active, frames
    /// skip the supersample pass and render straight to the native MSAA buffer.
    #[wasm_bindgen(js_name = setInteractive)]
    pub fn set_interactive(&mut self, interactive: bool) {
        self.gpu.interactive = interactive;
    }

    #[wasm_bindgen(js_name = setScene)]
    pub fn set_scene(&mut self, value: JsValue) -> Result<bool, JsValue> {
        self.submit_scene(value, false)
    }

    /// References to placed models are scoped to the accepted revision of
    /// this renderer. A stale base must be retried with a complete scene.
    #[wasm_bindgen(js_name = setSceneWithRetainedModels)]
    pub fn set_scene_with_retained_models(
        &mut self,
        value: JsValue,
        base_revision: f64,
    ) -> Result<bool, JsValue> {
        if base_revision != self.scene.revision as f64 {
            return Ok(false);
        }
        self.submit_scene(value, true)
    }

    #[wasm_bindgen(js_name = patchBodies)]
    pub fn patch_bodies(&mut self, value: JsValue) -> Result<bool, JsValue> {
        self.patch_bodies_impl(value)
    }

    #[wasm_bindgen(js_name = setState)]
    pub fn set_state(&mut self, value: JsValue) -> Result<(), JsValue> {
        let next: DisplayState =
            serde_wasm_bindgen::from_value(value).map_err(|e| JsValue::from_str(&e.to_string()))?;
        if !self.scene.state_dirty && self.scene.state == next {
            return Ok(());
        }
        // Selection/tint-only updates cannot move shadow casters unless a
        // deferred `resetView` invalidated the applied display state.
        let shadows_kept = !self.scene.state_dirty && self.scene.state.shadow_set_unchanged(&next);
        self.scene.state = next;
        if shadows_kept {
            self.apply_state_no_shadows();
        } else {
            self.apply_state();
        }
        Ok(())
    }

    /// Apply one live drag frame without rebuilding scene meshes: every scene
    /// or proxy object named in `ids` takes its rigid pose, every other object
    /// returns to its accepted (or proxy-authored) placement, `boardOutline`
    /// (if any) swaps in a transient board body, `highlights` replaces the
    /// tint set, and `proxies` (when present) replaces the transient proxy
    /// meshes, reusing unchanged GPU uploads by fingerprint. Proxies render
    /// with the scene but are pick-transparent. The whole frame is validated
    /// before any state changes, so a bad packet keeps the last good frame.
    /// `null` clears poses, tints and proxies together.
    ///
    /// This deliberately skips `apply_state` (and its whole-scene section scan):
    /// the section plane stays anchored where the accepted scene put it and
    /// moves on the next `setState`/`setScene`. Shadows are hidden during the
    /// gesture and restored when the preview clears or a scene is accepted.
    #[wasm_bindgen(js_name = setLivePreview)]
    pub fn set_live_preview(&mut self, value: JsValue) -> Result<(), JsValue> {
        if value.is_null() || value.is_undefined() {
            self.clear_live_preview();
            self.update_shadows();
            return Ok(());
        }
        let input: LivePreviewInput = serde_wasm_bindgen::from_value(value)
            .map_err(|error| JsValue::from_str(&format!("Invalid live preview: {error}")))?;
        let poses = live_pose_matrices(input.ids.len(), &input.matrices)
            .map_err(|error| JsValue::from_str(&error))?;
        let poses: std::collections::HashMap<&str, Mat4> =
            input.ids.iter().map(String::as_str).zip(poses).collect();
        if input.board_outline.as_ref().is_some_and(|outline| {
            outline
                .contours
                .iter()
                .flat_map(|contour| &contour.points)
                .any(|&[x, y]| !x.is_finite() || !y.is_finite())
        }) {
            return Err(JsValue::from_str(
                "Live preview outline coordinates must be finite",
            ));
        }
        let highlights = validate_live_highlights(&input.highlights)?;
        let proxy_objects = match input.proxies {
            Some(proxies) => Some(build_live_proxies(
                proxies,
                &self.scene.state.theme,
                &self.scene.mechanical_stack,
            )?),
            None => None,
        };
        match input.board_outline {
            Some(outline) => self.set_transient_board(outline)?,
            None => self.live_preview.clear_transient_board(),
        }
        let tints_changed = !self.live_preview.live_highlights.is_empty() || !highlights.is_empty();
        self.live_preview.live_highlights = highlights;
        if let Some(objects) = proxy_objects {
            self.replace_proxies(objects);
        }
        self.set_object_poses(|id| poses.get(id).copied());
        // Pose-only frames with no tint history (Layout drags) skip the
        // whole-scene tint pass entirely.
        if tints_changed {
            self.refresh_live_tints();
        }
        if !self.live_preview.live_preview_active {
            self.live_preview.live_preview_active = true;
            self.update_shadows();
        }
        Ok(())
    }

    /// Forget the previous mount's transient view (display state, focus, handles,
    /// and camera placement) so a warm pooled renderer reattached to a new view
    /// measures and frames its scene as a freshly constructed one would. Uploaded
    /// scene objects and their bounds are kept for warm reuse; `fit` re-measures
    /// them and the next accepted scene replaces them.
    #[wasm_bindgen(js_name = resetView)]
    pub fn reset_view(&mut self) {
        self.scene.state = DisplayState::default();
        self.scene.focused_ids.clear();
        self.scene.handles.clear();
        self.clear_live_preview();
        self.camera_rig.fov_y_degrees = FOV_Y_DEGREES;
        self.camera_rig.camera_placed = false;
        // No `apply_state()`/`update_shadows()` here: the next accepted scene
        // or state packet refreshes visibility and shadows. Dropping the
        // synchronous 2048px depth pass keeps warm mounts off the ~537 ms
        // shadow hitch; the desired key is unknown until then, so a stale GPU
        // map clears on the next flush and regenerates exactly once.
        self.lighting.desired_directional_shadow_key = None;
        self.lighting.directional_shadow_dirty = true;
        self.scene.state_dirty = true;
    }

    /// Start a new lease with the same display configuration. Handles,
    /// focus and drag overlays belong to the previous mount.
    #[wasm_bindgen(js_name = resetTransientView)]
    pub fn reset_transient_view(&mut self) {
        let refresh = !self.scene.focused_ids.is_empty() || self.live_preview.live_preview_active;
        self.scene.focused_ids.clear();
        self.scene.handles.clear();
        if self.live_preview.live_preview_active {
            self.clear_live_preview();
        }
        self.camera_rig.fov_y_degrees = FOV_Y_DEGREES;
        self.camera_rig.camera_placed = false;
        if refresh {
            self.apply_state();
        }
    }

    /// Focus the accepted geometry objects associated with a current finding.
    /// Focused objects remain visible while their saved display layer is hidden.
    #[wasm_bindgen(js_name = focusObjects)]
    pub fn focus_objects(&mut self, value: JsValue) -> Result<bool, JsValue> {
        let ids: Vec<String> = serde_wasm_bindgen::from_value(value)
            .map_err(|error| JsValue::from_str(&error.to_string()))?;
        let ids = ids
            .into_iter()
            .filter(|id| !id.is_empty())
            .collect::<Vec<_>>();
        if ids.is_empty() {
            self.scene.focused_ids.clear();
            self.apply_state();
            return Ok(true);
        }
        let matches = |id: &str, groups: &[String]| {
            ids.iter()
                .any(|target| id == target || groups.iter().any(|group| group == target))
        };
        let mut focused_ids = self
            .scene_objects()
            .filter(|object| matches(&object.id, &object.groups))
            .map(|object| object.id.clone())
            .collect::<Vec<_>>();
        for batch in &self.scene.batches {
            for member in &batch.members {
                if member.active && matches(&member.id, &member.groups) {
                    focused_ids.push(member.id.clone());
                }
            }
        }
        if focused_ids.is_empty() {
            return Ok(false);
        }
        let previous_focus = std::mem::replace(&mut self.scene.focused_ids, focused_ids);
        self.apply_state();
        let (low, high) = self.focused_bounds();
        if !low.x.is_finite() {
            self.scene.focused_ids = previous_focus;
            self.apply_state();
            return Ok(false);
        }
        let focus_center = (low + high) / 2.;
        let focus_radius = ((high - low).magnitude() / 2.).max(0.1);
        self.camera_rig.target = focus_center;
        self.camera_rig.distance = frame_distance(
            self.camera_rig.width,
            self.camera_rig.height,
            focus_radius,
            1.3,
        );
        self.camera_rig.fov_y_degrees = FOV_Y_DEGREES;
        self.camera_rig.update();
        Ok(true)
    }

    /// Compile and link every WebGL2 shader program on a fresh context in one
    /// call by running all [`Self::warm_programs_step`] steps back to back.
    /// Prefer stepping with a yield between calls: the single-call form is one
    /// ~80 ms main-thread task.
    #[wasm_bindgen(js_name = warmPrograms)]
    pub fn warm_programs(&mut self) -> Result<(), JsValue> {
        self.warm_programs_impl()
    }

    /// Run one step (`0..WARM_PROGRAM_STEPS`, in order) of the program warm-up
    /// on a tiny 8×8 synthetic scene (no-shadow and shadowed solid, edge and
    /// line shaders, ground contact shadow, directional shadow map, legend
    /// decals and supersample blit), then reset the renderer to empty after
    /// the last step. Each step compiles at most a couple of programs so a
    /// caller that yields between steps never holds the main thread for the
    /// whole warm-up. Returns whether more steps remain.
    #[wasm_bindgen(js_name = warmProgramsStep)]
    pub fn warm_programs_step(&mut self, step: u32) -> Result<bool, JsValue> {
        self.warm_programs_step_impl(step)
    }

    /// Remove the synthetic scene when the page claims a partially warmed
    /// renderer. The context keeps every program compiled by earlier steps.
    #[wasm_bindgen(js_name = resetWarmScene)]
    pub fn reset_warm_scene(&mut self) {
        self.reset_warm_scene_impl();
    }

    #[wasm_bindgen(js_name = render)]
    pub fn render(&mut self) -> Result<(), JsValue> {
        self.render_impl()
    }

    pub(super) fn fit_camera(&mut self) {
        // Hidden case bodies must not keep a small imported PCB off-centre.
        // Derive fit bounds on demand without rebuilding any geometry.
        let (low, high) = self.projected_bounds(|item| item.id != "pcb-selection");
        self.camera_rig.fit_bounds(low, high);
    }

    #[wasm_bindgen(js_name = fit)]
    pub fn fit(&mut self) {
        // Clearing focus restores the user's display projection before fitting.
        if !self.scene.focused_ids.is_empty() {
            self.scene.focused_ids.clear();
            self.apply_state();
        }
        self.fit_camera();
    }

    /// Live camera pose as `[tx, ty, tz, yaw, pitch, distance, fov_y_degrees]`, the
    /// same order `view("pose:...")` accepts, so hosts can start a morph from the
    /// renderer's real camera instead of shadow-tracking orbit/zoom/fit/presets.
    #[wasm_bindgen(js_name = cameraPose)]
    pub fn camera_pose(&self) -> Vec<f32> {
        self.camera_rig.pose()
    }

    #[wasm_bindgen(js_name = view)]
    pub fn view(&mut self, preset: &str) {
        if !self.camera_rig.apply_view(preset) {
            self.fit();
        }
    }

    #[wasm_bindgen(js_name = orbit)]
    pub fn orbit(&mut self, delta_x: f32, delta_y: f32) {
        self.camera_rig.orbit(delta_x, delta_y);
    }

    #[wasm_bindgen(js_name = pan)]
    pub fn pan(&mut self, delta_x: f32, delta_y: f32) {
        self.camera_rig.pan(delta_x, delta_y);
    }

    #[wasm_bindgen(js_name = zoom)]
    pub fn zoom(&mut self, factor: f32) {
        self.camera_rig.zoom(factor);
    }

    #[wasm_bindgen(js_name = setHandles)]
    pub fn set_handles(&mut self, value: JsValue) -> Result<u32, JsValue> {
        let handles: Vec<HandleInput> =
            serde_wasm_bindgen::from_value(value).map_err(|e| JsValue::from_str(&e.to_string()))?;
        if handles.is_empty() && self.scene.handles.is_empty() {
            return Ok(0);
        }
        let mut uploaded_count = 0;
        let mut previous = std::mem::take(&mut self.scene.handles);
        let mut next = Vec::with_capacity(handles.len());
        for handle in handles {
            if !handle.length.is_finite() || handle.length <= 0.0 {
                continue;
            }
            let existing = previous
                .iter()
                .position(|item| item.id == handle.id)
                .map(|index| previous.swap_remove(index));
            let mut item = if let Some(item) =
                existing.filter(|item| item.handle_length == Some(handle.length))
            {
                item
            } else {
                let points = [
                    [-handle.length / 2., -0.7],
                    [handle.length / 2., -0.7],
                    [handle.length / 2., 0.7],
                    [-handle.length / 2., 0.7],
                ];
                let data = board_mesh(
                    &[BoardContour {
                        points: &points,
                        hole: false,
                    }],
                    0.6,
                )
                .map_err(|error| JsValue::from_str(&error))?;
                let mut built = BuiltScene::empty();
                push_data(&mut built, &handle.id, data, [1., 0.65, 0.15, 1.], 0.6, 0.0);
                let mut object = built.objects.remove(0);
                object.groups = vec!["GasketHandles".into()];
                let fingerprint = mesh_fingerprint(&object);
                let mut uploaded = self.upload(object, fingerprint);
                uploaded_count += 1;
                uploaded.handle_length = Some(handle.length);
                uploaded
            };
            item.pose = crate::math::handle_pose(
                [handle.at.x, handle.at.y, handle.z],
                [handle.tangent.x, handle.tangent.y],
                [handle.normal.x, handle.normal.y],
            );
            item.base_color = if handle.invalid {
                Srgba::new(230, 31, 26, 255)
            } else {
                Srgba::new(255, 166, 38, 255)
            };
            next.push(item);
        }
        self.scene.handles = next;
        self.apply_handle_state();
        Ok(uploaded_count)
    }

    #[wasm_bindgen(js_name = pointOnPlane)]
    pub fn point_on_plane(&self, x: f32, y: f32, z: f32) -> Float32Array {
        let (origin, direction) = self.camera_rig.ray(x, y);
        match crate::math::intersect_horizontal_plane(
            [origin.x, origin.y, origin.z],
            [direction.x, direction.y, direction.z],
            z,
        ) {
            Some(p) => Float32Array::from(p.as_slice()),
            None => Float32Array::new_with_length(0),
        }
    }

    /// Project flat `[x0, y0, z0, ...]` world-mm points into canvas-local device pixels
    /// `[x0_px, y0_px, vis0, ...]`.
    #[wasm_bindgen(js_name = projectPoints)]
    pub fn project_points(&self, coords: &[f32]) -> Float32Array {
        let view_projection = self.camera_rig.camera.projection() * self.camera_rig.camera.view();
        let projected = crate::math::project_points_with_matrix(
            view_projection,
            self.camera_rig.width as f32,
            self.camera_rig.height as f32,
            coords,
        );
        Float32Array::from(projected.as_slice())
    }

    #[wasm_bindgen(js_name = pick)]
    pub fn pick(&self, x: f32, y: f32) -> Option<String> {
        let (origin, direction) = self.camera_rig.ray(x, y);
        let (view, amount) = (&self.scene.state.view, self.scene.state.explode_amount);
        let mut hits = PickHits::new(self.scene.state.handle_clip(self.scene.section_clip));
        // Handles win outright; their tie order is the index among visible handles.
        for (order, object) in self.scene.handles.iter().filter(|o| o.visible).enumerate() {
            let offset = exploded_view_offset(view, object.explode, amount);
            let Some(ray) = LocalRay::new(origin, direction, object.world_transform(), offset)
            else {
                continue;
            };
            if ray.entry_t(object.local_aabb, hits.nearest).is_some() {
                hits.test_slice(&ray, order, object.triangles(), None, &object.id);
            }
        }
        if hits.picked.is_some() {
            return hits.picked.map(str::to_owned);
        }

        let mut hits = PickHits::new(self.scene.section_clip);
        let mut candidates = self.pick_candidates(origin, direction, hits.nearest);
        candidates.sort_unstable_by(|a, b| {
            a.t_min
                .total_cmp(&b.t_min)
                .then_with(|| a.order.cmp(&b.order))
        });
        for candidate in &candidates {
            if candidate.t_min > hits.nearest {
                break;
            }
            candidate.walk(&mut hits);
        }
        hits.picked.map(str::to_owned)
    }

    #[wasm_bindgen(js_name = dispose)]
    pub fn dispose(&mut self) {
        self.scene.objects.clear();
        self.scene.batches.clear();
        self.scene.handles.clear();
        self.live_preview.proxies.clear();
        self.live_preview.live_highlights.clear();
        self.live_preview.transient_board = None;
        self.gpu.clear_supersample();
        self.lighting.clear_shadows();
        self.lighting.ground.clear_scene();
        self.gpu.clear_program_cache();
    }
}

#[wasm_bindgen(js_name = decodeStl)]
pub fn decode_stl_wasm(bytes: &[u8]) -> Result<JsValue, JsValue> {
    encode_mesh(decode_stl(bytes).map_err(|error| JsValue::from_str(&error))?)
}

#[wasm_bindgen(js_name = decodeWrl)]
pub fn decode_wrl_wasm(bytes: &[u8]) -> Result<JsValue, JsValue> {
    encode_mesh(decode_wrl(bytes).map_err(|error| JsValue::from_str(&error))?)
}

fn encode_mesh(mesh: ModelMesh) -> Result<JsValue, JsValue> {
    let output = Object::new();
    for (key, data) in [
        ("positions", Some(mesh.positions)),
        ("normals", Some(mesh.normals)),
        ("colors", mesh.colors),
    ] {
        if let Some(data) = data {
            Reflect::set(
                &output,
                &JsValue::from_str(key),
                &Float32Array::from(data.as_slice()),
            )?;
        }
    }
    Ok(output.into())
}
