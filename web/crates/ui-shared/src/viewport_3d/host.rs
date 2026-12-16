//! Shared 3D viewport for immutable scene projections from each workspace.

mod canvas;
mod controls;
mod interaction;
mod scene;

use canvas::*;
pub(crate) use controls::ViewerCanvasContext;
use controls::ViewerOverlayConfig;
pub use controls::{
    AssemblyView, RenderMode, TransientView, TransientViewSnapshot, ViewportHandle,
};
pub(super) use scene::layout_delivered_parts;
use scene::*;

use super::assembly_projection::{assembly_layers_with_descriptors, socket_component_layers};
use super::camera::ProjectionInputs;
use crate::case_display::CaseDisplay;
use boardstudio_application::{Scope, SnapshotToken};
pub use boardstudio_web_host::renderer_host::ProjectedPoint;
use boardstudio_web_host::renderer_host::{CaseCanvasScene, LivePreviewBuffers, RendererPageHost};
use boardstudio_web_runtime::case_preview::NativePreviewSnapshot;
use boardstudio_web_runtime::layout_viewer_source::LayoutPreviewSnapshot;
use boardstudio_web_runtime::model_delivery::ModelDeliveryRows;
use boardstudio_web_runtime::parts_preview::PartsPreviewSnapshot;
use boardstudio_web_runtime::runtime::{CadScene, KeycapsCadPreview, Runtime};
use boardstudio_web_ui_model::state::WorkspaceState;
use boardstudio_web_ui_model::{ScopedOwner, Workspace};
use dioxus::prelude::*;
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewerIdentity {
    pub scope: Scope,
    pub snapshot_token: SnapshotToken,
    pub revision: u64,
    pub renderer_sequence: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewerFocusRequest {
    pub scope: Scope,
    pub snapshot_token: SnapshotToken,
    pub revision: u64,
    pub navigation_id: u64,
    pub target_ids: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandleGesturePhase {
    Start,
    Move,
    End,
    Cancel,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ViewerSignalKind {
    Failed(String),
    Picked(String),
    Hovered(Option<String>),
    EmptyClicked,
    StageClicked {
        reference: Option<String>,
        client_x: f64,
        client_y: f64,
        modifiers: Modifiers,
    },
    LayerSelected(String),
    HandleGesture {
        phase: HandleGesturePhase,
        handle_id: String,
        point: Option<[f32; 3]>,
    },
}

#[derive(Clone, Debug)]
pub struct ScopedViewerEvent<T, D = ()> {
    pub identity: ViewerIdentity,
    pub kind: T,
    pub display: D,
    owner: Weak<ViewerOwner>,
}

// Preserve the payload field names exposed to consumers of the component.
pub type ScopedViewerSignal = ScopedViewerEvent<ViewerSignalKind>;
pub type ScopedDisplayChange = ScopedViewerEvent<(), CaseDisplay>;

impl<T, D> ScopedViewerEvent<T, D> {
    pub fn is_current(&self) -> bool {
        self.owner
            .upgrade()
            .is_some_and(|owner| owner.is_current(&self.identity))
    }
}

#[derive(Default)]
struct ViewerOwner {
    active: Cell<bool>,
    sequence: Cell<u64>,
    identity: RefCell<Option<ViewerIdentity>>,
}

impl PartialEq for ViewerOwner {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl ViewerOwner {
    fn is_current(&self, identity: &ViewerIdentity) -> bool {
        self.active.get() && self.identity.borrow().as_ref() == Some(identity)
    }

    fn emit<T: 'static, D: 'static>(
        self: &Rc<Self>,
        handler: EventHandler<ScopedViewerEvent<T, D>>,
        identity: &ViewerIdentity,
        kind: T,
        display: D,
    ) {
        if self.is_current(identity) {
            handler.call(ScopedViewerEvent {
                identity: identity.clone(),
                kind,
                display,
                owner: Rc::downgrade(self),
            });
        }
    }

    fn next(
        &self,
        (scope, token, revision): (&Scope, SnapshotToken, u64),
    ) -> Result<ViewerIdentity, String> {
        let mut current = self.identity.borrow_mut();
        let sequence = self.sequence.get() + 1;
        if sequence > 9_007_199_254_740_991 {
            return Err("Renderer scene sequence exhausted".into());
        }
        self.sequence.set(sequence);
        let identity = ViewerIdentity {
            scope: scope.clone(),
            snapshot_token: token,
            revision,
            renderer_sequence: sequence,
        };
        *current = Some(identity.clone());
        Ok(identity)
    }
}

struct ProjectionCache {
    // Retain the sources whose addresses form the cache key.
    _source: ViewportSource,
    _preview: Option<Rc<NativePreviewSnapshot>>,
    _models: Option<ModelDeliveryRows>,
    _companion: Option<CompanionHalfSource>,
    inputs: ProjectionInputs,
    projection: Rc<RendererSceneProjection>,
}

impl ProjectionCache {
    fn current_projection(
        &self,
        inputs: &ProjectionInputs,
        companion: Option<&CompanionHalfSource>,
        owner: &ViewerOwner,
    ) -> Option<Rc<RendererSceneProjection>> {
        (self.inputs == *inputs
            && self._companion.as_ref() == companion
            && owner.identity.borrow().as_ref() == Some(&self.projection.identity))
        .then(|| self.projection.clone())
    }
}

struct ProjectedScenePayload {
    /// Renderer-side identity of this exact payload (`warm:<generation>`), so a
    /// warm pooled renderer that already uploaded it can skip `setScene`.
    warm_scene_key: Option<String>,
    input: serde_json::Value,
    meshes: boardstudio_web_host::renderer_host::SceneMeshBuffers,
    layers: Vec<(String, String)>,
    /// A live drag/transform frame (`display_preview`): its `keepCamera` scene
    /// never moves the camera, so submitting it must not bump `camera_revision`.
    transient: bool,
}

struct RendererSceneProjection {
    identity: ViewerIdentity,
    payload: Rc<ProjectedScenePayload>,
    case_pcb_ready: Option<bool>,
}

impl RendererSceneProjection {
    fn case_scene(&self) -> Option<CaseCanvasScene<'_>> {
        self.payload.warm_scene_key.as_ref()?;
        self.case_pcb_ready.map(|pcb_ready| CaseCanvasScene {
            scope: &self.identity.scope,
            pcb_ready,
        })
    }
}

const WARM_PROJECTION_CAPACITY: usize = 3;

thread_local! {
    /// Bounded 3-slot warm scene payload cache paired with the warm WebGL2 host
    /// pool. Keeps Design/Keycaps 3D and Case 3D payloads warm at once so
    /// repeat 2D <-> 3D and Layout/Keycaps <-> Case switches skip re-serializing
    /// `board_packet` JSON and re-building mesh vectors.
    static WARM_PROJECTION_CACHE: RefCell<Vec<(WarmSceneKey, Rc<ProjectedScenePayload>)>> =
        const { RefCell::new(Vec::new()) };
    static WARM_PROJECTION_GENERATION: Cell<u64> = const { Cell::new(0) };
}

/// Release any cached warm 3D scene projection payload.
pub fn clear_warm_projection_cache() {
    WARM_PROJECTION_CACHE.with(|cache| {
        cache.borrow_mut().clear();
    });
    scene::clear_procedural_inputs_cache();
    super::assembly_viewer::warm_canonical().borrow_mut().take();
}

/// The cached payload for `key`, or a fresh `project` result (cached under a
/// new renderer scene key when `key` is cacheable).
fn warm_projection(
    key: Option<WarmSceneKey>,
    project: impl FnOnce(Option<String>) -> Result<ProjectedScenePayload, String>,
) -> Result<Rc<ProjectedScenePayload>, String> {
    let Some(key) = key else {
        return project(None).map(Rc::new);
    };
    let hit = WARM_PROJECTION_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let pos = cache.iter().position(|(cached, _)| *cached == key)?;
        let entry = cache.remove(pos);
        let payload = entry.1.clone();
        cache.push(entry);
        Some(payload)
    });
    if let Some(payload) = hit {
        return Ok(payload);
    }
    let generation = WARM_PROJECTION_GENERATION.with(|next| {
        next.set(next.get().wrapping_add(1));
        next.get()
    });
    let payload = Rc::new(project(Some(format!("warm:{generation}")))?);
    WARM_PROJECTION_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        // Intermediate model deliveries on one canvas must not evict the
        // only projection key that can reacquire a different parked canvas.
        if cache.len() >= WARM_PROJECTION_CAPACITY {
            let oldest_unparked = cache.iter().position(|(_, scene)| {
                !scene
                    .warm_scene_key
                    .as_deref()
                    .is_some_and(boardstudio_web_host::renderer_host::has_parked_scene)
            });
            cache.remove(oldest_unparked.unwrap_or(0));
        }
        cache.push((key, payload.clone()));
    });
    Ok(payload)
}

#[derive(Clone)]
struct SourceGuard(Rc<dyn Fn() -> bool>);

impl PartialEq for SourceGuard {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl PartialEq for RendererSceneProjection {
    fn eq(&self, other: &Self) -> bool {
        self.identity == other.identity
    }
}

#[component]
pub fn Viewport3D(
    source: ViewportSource,
    keycaps_preview: Option<Rc<KeycapsCadPreview>>,
    model_rows: Option<ModelDeliveryRows>,
    #[props(default = "pcb".to_owned())] selected_layer: String,
    display: CaseDisplay,
    /// Transient selection highlight (renderer object IDs); never saved in `display`.
    #[props(default)]
    selected_ids: Vec<String>,
    resolved_theme: String,
    on_signal: EventHandler<ScopedViewerSignal>,
    on_display_change: EventHandler<ScopedDisplayChange>,
    #[props(default)] focus_request: Option<ViewerFocusRequest>,
    #[props(default)] external_transient: Option<Signal<TransientView>>,
    #[props(default)] hide_inline_toolbar: bool,
    #[props(default = true)] connect_stage_bridge: bool,
    #[props(default)] enable_hover: bool,
    #[props(default)] bridge: Option<Viewport3dControlBridge>,
    #[props(default)] overlay: Option<Element>,
    #[props(default)] morph_tween: Option<super::camera::CameraMorphTween>,
    #[props(default)] on_morph_settled: Option<EventHandler<u64>>,
    #[props(default)] on_first_frame: Option<EventHandler<u64>>,
    /// Live drag frame over the accepted scene: rigid poses, interference
    /// highlights and transient proxies (Layout and Case sources only; Layout
    /// frames carry empty highlights/proxies, byte-compatible with before).
    #[props(default)]
    live_preview: Option<Rc<LivePreviewBuffers>>,
    /// Optional companion half projected alongside the primary Case half when
    /// rendering a two-half split assembly.
    #[props(default)]
    companion: Option<CompanionHalfSource>,
) -> Element {
    let runtime = use_context::<Rc<Runtime>>();
    // Targeted store subscriptions (downward ui-shared -> ui-model only). When
    // mounted without an `AppStore` (standalone examples), skip them and rely
    // on parent re-renders as before.
    if let Some(store) = boardstudio_web_ui_model::try_use_app_store() {
        let _ = store.scope.read();
        let _ = store.snapshot_meta.read();
        let _ = store.previews.layout_preview.read();
        let _ = store.previews.model_delivery_tick.read();
    }
    let workspace = use_context::<WorkspaceState>().0();
    let theme = resolved_theme;
    let owner = use_hook(|| Rc::new(ViewerOwner::default()));
    let projection_cache = use_hook(|| Rc::new(RefCell::new(None::<ProjectionCache>)));
    let (case, parts_toolbar) = match &source {
        ViewportSource::Case(case) => (Some(case), None),
        ViewportSource::Parts(_, toolbar) => (None, toolbar.clone()),
        _ => (None, None),
    };
    let live_scope = runtime.scope();
    let Some(view) = source.view(model_rows.as_ref(), workspace, live_scope.as_ref()) else {
        return rsx! { p { role: "alert", "3D preview source is no longer current." } };
    };
    let matching_model_rows = view.model_rows;
    let board_style = match view.context {
        ViewerCanvasContext::Layout
        | ViewerCanvasContext::Keymap
        | ViewerCanvasContext::Keycaps => "layout",
        _ => "pcb",
    };
    let inputs = view.projection_inputs(keycaps_preview.as_deref(), &theme, board_style);
    let handle_projection = case
        .and_then(|case| case.exact_scene.clone())
        .filter(|accepted| {
            // Handles ride the retained exact scene only: the displayed
            // scene and the runtime's current scene must both be the
            // accepted source the handles were projected from.
            view.cad.is_some_and(|displayed| {
                runtime
                    .cad_scene()
                    .is_some_and(|current| Rc::ptr_eq(&current, accepted))
                    && Rc::ptr_eq(displayed, accepted)
            })
        })
        .map(|source| CaseHandleProjection {
            source,
            inputs: inputs.clone(),
        });
    let projection = match resolve_projection(
        &projection_cache,
        &owner,
        &source,
        &view,
        inputs,
        keycaps_preview.as_deref(),
        companion.as_ref(),
    ) {
        Ok(projection) => projection,
        Err(error) => return rsx! { p { role: "alert", "3D preview unavailable: {error}" } },
    };
    let current_source = SourceGuard({
        let runtime = runtime.clone();
        let source = source.clone();
        let scope = view.identity.0.clone();
        Rc::new(move || {
            runtime.scope().as_ref() == Some(&scope)
                && source.is_current(&runtime)
                && keycaps_preview
                    .as_ref()
                    .is_none_or(|preview| runtime.scope().as_ref() == Some(&preview.scope))
        })
    });
    let assembly = view.cad.and_then(|scene| scene.mechanical.as_deref());
    let generated_layers = projection
        .payload
        .layers
        .iter()
        .filter(|(id, _)| id != "pcb")
        .cloned();
    let assembly_layers = assembly_layers_with_descriptors(
        generated_layers,
        assembly
            .into_iter()
            .flat_map(assembly_part_rows)
            .map(|(id, label)| (id.to_owned(), label.to_owned())),
    );
    let stage_overlay = overlay;
    let overlay = ViewerOverlayConfig {
        layers: projection.payload.layers.clone(),
        assembly_layers,
        component_layers: socket_component_layers(view.models, matching_model_rows),
        selectable_layers: selectable_layers(view.cad.map(Rc::as_ref)),
        selected_layer,
        selected_reference: case.and_then(|case| case.selected_reference.clone()),
        display,
        toolbar_extra: case.and_then(|case| case.toolbar_extra.clone()),
        edit_labels: case.map_or_else(Vec::new, |case| case.edit_labels.clone()),
        toolbar_leading: parts_toolbar,
        handles: case.map(|case| case.handles.clone()).unwrap_or_default(),
        gesture_message: gesture_message(
            case.and_then(|case| case.gesture_message.clone()),
            matching_model_rows,
        ),
    };
    rsx! { MountedCanvas {
        projection,
        overlay,
        selected_ids,
        canvas_context: view.context,
        theme,
        owner,
        current_source,
        on_signal,
        on_display_change,
        handle_projection,
        edit_mode: case.and_then(|case| case.edit_mode),
        handle_preview: case.and_then(|case| case.handle_preview.clone()),
        focus_request,
        external_transient,
        hide_inline_toolbar,
        connect_stage_bridge,
        enable_hover,
        bridge,
        stage_overlay,
        morph_tween,
        on_morph_settled,
        on_first_frame,
        live_preview: live_preview.filter(|_| {
            matches!(source, ViewportSource::Layout(..) | ViewportSource::Case(_))
        }),
    } }
}

/// The cached projection while `inputs` and the owner's identity are
/// unchanged; otherwise a fresh (or warm-pooled) projection under the next
/// renderer sequence, recorded as the new cache entry. A failed projection
/// clears the cache.
fn resolve_projection(
    projection_cache: &RefCell<Option<ProjectionCache>>,
    owner: &ViewerOwner,
    source: &ViewportSource,
    view: &SourceView<'_>,
    inputs: ProjectionInputs,
    keycaps_preview: Option<&KeycapsCadPreview>,
    companion: Option<&CompanionHalfSource>,
) -> Result<Rc<RendererSceneProjection>, String> {
    let cached = projection_cache
        .borrow()
        .as_ref()
        .and_then(|cache| cache.current_projection(&inputs, companion, owner));
    if let Some(cached) = cached {
        return Ok(cached);
    }
    let key = warm_scene_key(
        source,
        view.identity,
        &inputs.theme,
        inputs.board_style,
        view.model_rows,
        keycaps_preview,
        companion,
    );
    let case_pcb_ready =
        matches!(source, ViewportSource::Case(_)).then_some(view.preview.is_some());
    let projected = owner.next(view.identity).and_then(|identity| {
        let payload = warm_projection(key, |warm_scene_key| {
            let _span = boardstudio_web_runtime::perf::PerfSpan::new("bs:viewport_project_scene");
            project_source(
                source,
                &identity,
                SceneProjectionInput {
                    theme: &inputs.theme,
                    board_style: inputs.board_style,
                    preview: view.preview.map(Rc::as_ref),
                    model_rows: view.model_rows,
                    keycaps_preview,
                    warm_scene_key,
                    companion,
                },
            )
        })?;
        Ok(RendererSceneProjection {
            identity,
            payload,
            case_pcb_ready,
        })
    });
    let projection = match projected {
        Ok(projection) => Rc::new(projection),
        Err(error) => {
            projection_cache.borrow_mut().take();
            return Err(error);
        }
    };
    *projection_cache.borrow_mut() = Some(ProjectionCache {
        _source: source.clone(),
        _preview: view.preview.cloned(),
        _models: view.model_rows.cloned(),
        _companion: companion.cloned(),
        inputs,
        projection: projection.clone(),
    });
    Ok(projection)
}

/// Configured assembly parts as `(id, label)`: part descriptors first, then
/// stack layers no descriptor covers.
fn assembly_part_rows(
    assembly: &boardstudio_model::model::MechanicalAssembly,
) -> impl Iterator<Item = (&str, &str)> + '_ {
    assembly
        .part_descriptors
        .iter()
        .map(|descriptor| (descriptor.id.as_str(), descriptor.label.as_str()))
        .chain(
            assembly
                .stack
                .iter()
                .filter(|layer| {
                    !assembly
                        .part_descriptors
                        .iter()
                        .any(|descriptor| descriptor.id == layer.id)
                })
                .map(|layer| {
                    let label = if layer.id == "battery" {
                        "Battery"
                    } else {
                        layer.id.as_str()
                    };
                    (layer.id.as_str(), label)
                }),
        )
}

fn selectable_layers(scene: Option<&CadScene>) -> Vec<String> {
    let mut layers = vec!["pcb".to_owned()];
    if let Some(scene) = scene {
        if let Some(assembly) = &scene.mechanical {
            layers.extend(assembly_part_rows(assembly).map(|(id, _)| id.to_owned()));
            if !assembly.gasket_supports.is_empty() {
                layers.push("gaskets".to_owned());
            }
        }
        layers.extend(
            scene
                .result
                .bodies
                .iter()
                .filter(|body| body.id.starts_with("gasket:"))
                .map(|body| body.id.clone()),
        );
    }
    layers
}

/// The case gesture message with any mounted-module model failures appended.
fn gesture_message(
    base_message: Option<String>,
    model_rows: Option<&ModelDeliveryRows>,
) -> Option<String> {
    let module_model_errors = model_rows
        .into_iter()
        .flat_map(|rows| rows.failures.iter())
        .filter(|failure| failure.reference.starts_with("module-model/"))
        .map(|failure| format!("{}: {}", failure.reference, failure.reason))
        .collect::<Vec<_>>();
    if module_model_errors.is_empty() {
        return base_message;
    }
    Some(match base_message {
        Some(existing) if !existing.is_empty() => {
            format!(
                "{existing} · Mounted-module model: {}",
                module_model_errors.join("; ")
            )
        }
        _ => format!("Mounted-module model: {}", module_model_errors.join("; ")),
    })
}

/// Immediate synchronous Layout snapshot built directly from `ProjectDoc` + `SceneDelta`
/// so the first 3D frame renders before `preview_pcb` or vendor models finish loading.
#[derive(Clone)]
pub struct ProceduralLayoutSnapshot {
    pub scope: Scope,
    pub snapshot_token: SnapshotToken,
    pub revision: u64,
    pub document: std::sync::Arc<boardstudio_model::model::ProjectDoc>,
    pub scene: std::sync::Arc<boardstudio_model::model::SceneDelta>,
    pub contours: Vec<boardstudio_model::model::Contour>,
    pub thickness: f64,
    /// True while reflecting a live drag/transform `display_preview`; bypasses
    /// `WARM_PROJECTION_CACHE` so cancelling a drag still hits the committed scene.
    pub transient_preview: bool,
}

impl PartialEq for ProceduralLayoutSnapshot {
    fn eq(&self, other: &Self) -> bool {
        self.scope == other.scope
            && self.snapshot_token == other.snapshot_token
            && self.revision == other.revision
            && self.transient_preview == other.transient_preview
            && std::sync::Arc::ptr_eq(&self.document, &other.document)
            && std::sync::Arc::ptr_eq(&self.scene, &other.scene)
    }
}

/// Canonical companion object id prefix matching the renderer's `half:<half_id>:<id>` scheme.
#[must_use]
pub fn half_object_id(half_id: &str, object_id: &str) -> String {
    if object_id.starts_with("half:") {
        object_id.to_owned()
    } else {
        format!("half:{half_id}:{object_id}")
    }
}

/// Explicit scene identity and column-major 4x4 transform (mm, Z-up) for one half of
/// a two-half split assembly.
#[derive(Clone, Debug, PartialEq)]
pub struct HalfSceneIdentity {
    pub half_id: String,
    pub board_id: String,
    pub transform: [f64; 16],
    pub mirrored: bool,
}

impl HalfSceneIdentity {
    #[must_use]
    pub const fn identity_matrix() -> [f64; 16] {
        [
            1.0, 0.0, 0.0, 0.0, //
            0.0, 1.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            0.0, 0.0, 0.0, 1.0,
        ]
    }

    #[must_use]
    pub fn identity(half_id: impl Into<String>, board_id: impl Into<String>) -> Self {
        Self {
            half_id: half_id.into(),
            board_id: board_id.into(),
            transform: Self::identity_matrix(),
            mirrored: false,
        }
    }

    /// Rigid Z-rotation (degrees) + XYZ translation transform.
    #[must_use]
    pub fn rigid_pose(
        half_id: impl Into<String>,
        board_id: impl Into<String>,
        x: f64,
        y: f64,
        z: f64,
        rotation_deg: f64,
    ) -> Self {
        let (s, c) = rotation_deg.to_radians().sin_cos();
        Self {
            half_id: half_id.into(),
            board_id: board_id.into(),
            transform: [
                c, s, 0.0, 0.0, //
                -s, c, 0.0, 0.0, //
                0.0, 0.0, 1.0, 0.0, //
                x, y, z, 1.0,
            ],
            mirrored: false,
        }
    }

    /// Mirror-X composed with Z-rotation and XY translation: `q = R(rotation) * (-p.x, p.y) + at`.
    #[must_use]
    pub fn mirror_x_pose(
        half_id: impl Into<String>,
        board_id: impl Into<String>,
        at_x: f64,
        at_y: f64,
        rotation_deg: f64,
    ) -> Self {
        let (s, c) = rotation_deg.to_radians().sin_cos();
        Self {
            half_id: half_id.into(),
            board_id: board_id.into(),
            transform: [
                -c, -s, 0.0, 0.0, //
                -s, c, 0.0, 0.0, //
                0.0, 0.0, 1.0, 0.0, //
                at_x, at_y, 0.0, 1.0,
            ],
            mirrored: true,
        }
    }

    /// Exact inverse of [`Self::mirror_x_pose`], mapping `members[1]` coordinates
    /// back into `members[0]`'s Case frame.
    #[must_use]
    pub fn inverse_mirror_x_pose(
        half_id: impl Into<String>,
        board_id: impl Into<String>,
        at_x: f64,
        at_y: f64,
        rotation_deg: f64,
    ) -> Self {
        let (s, c) = rotation_deg.to_radians().sin_cos();
        Self {
            half_id: half_id.into(),
            board_id: board_id.into(),
            transform: [
                -c,
                -s,
                0.0,
                0.0, //
                -s,
                c,
                0.0,
                0.0, //
                0.0,
                0.0,
                1.0,
                0.0, //
                c * at_x + s * at_y,
                s * at_x - c * at_y,
                0.0,
                1.0,
            ],
            mirrored: true,
        }
    }

    /// Resolve companion half identity and transform from a document's hardware mirror pairs
    /// when `primary_scope.instance_id` belongs to a pair.
    #[must_use]
    pub fn from_mirror_pair(
        document: &boardstudio_model::model::ProjectDoc,
        primary_scope: &Scope,
    ) -> Option<Self> {
        let primary_id = primary_scope.instance_id.as_deref()?;
        let hardware = document.hardware.as_ref()?;
        let pair = hardware
            .pairs
            .iter()
            .find(|pair| pair.members.iter().any(|id| id == primary_id))?;
        let is_first = pair.members[0] == primary_id;
        let counterpart_id = if is_first {
            &pair.members[1]
        } else {
            &pair.members[0]
        };
        let counterpart = hardware
            .instances
            .iter()
            .find(|inst| inst.id == *counterpart_id)?;
        Some(if is_first {
            Self::inverse_mirror_x_pose(
                counterpart.id.clone(),
                counterpart.board_id.clone(),
                pair.mapping.at.x,
                pair.mapping.at.y,
                pair.mapping.rotation,
            )
        } else {
            Self::mirror_x_pose(
                counterpart.id.clone(),
                counterpart.board_id.clone(),
                pair.mapping.at.x,
                pair.mapping.at.y,
                pair.mapping.rotation,
            )
        })
    }

    #[must_use]
    pub fn transform_f32(&self) -> [f32; 16] {
        self.transform.map(|v| v as f32)
    }
}

/// Companion half payload projected beside the active Case half when rendering a
/// two-half assembly.
#[derive(Clone, PartialEq)]
pub struct CompanionHalfSource {
    pub identity: HalfSceneIdentity,
    pub scope: Scope,
    pub scene: Option<Rc<CadScene>>,
    pub preview: Option<Rc<NativePreviewSnapshot>>,
    pub model_rows: Option<ModelDeliveryRows>,
    pub keycaps_preview: Option<KeycapsCadPreview>,
}

#[derive(Clone, PartialEq)]
pub struct CaseViewerSource {
    pub scene: Option<Rc<CadScene>>,
    /// The Case stage selected a retained slider overlay.
    pub is_parametric_overlay: bool,
    pub preview: Option<Rc<NativePreviewSnapshot>>,
    /// Workspace-owned toolbar content (Case mechanical settings actions)
    /// rendered beside the generic edit-mode toggle.
    pub toolbar_extra: Option<Element>,
    /// Edit-mode labels indexed by `ViewportHandle::edit_group`.
    pub edit_labels: Vec<&'static str>,
    /// Case owns the edit-mode signal so its `toolbar_extra` content can
    /// react to the generic toggle the viewport renders.
    pub edit_mode: Option<Signal<Option<usize>>>,
    /// Current exact scene for handles and the base of an active scrub.
    pub exact_scene: Option<Rc<CadScene>>,
    pub handles: Vec<ViewportHandle>,
    pub handle_preview: Option<Vec<ViewportHandle>>,
    pub gesture_message: Option<String>,
    pub selected_reference: Option<String>,
}

/// The accepted `(scope, token, revision)` a retained canonical Layout scene
/// stands in for after its own snapshot was superseded by a pose-only commit.
pub type RetainedFor = (Scope, SnapshotToken, u64);

#[derive(Clone, PartialEq)]
pub enum ViewportSource {
    Case(CaseViewerSource),
    /// A canonical Layout scene. With `Some(retained_for)` it is retained past its
    /// lease: it still projects under its own identity (so the renderer keeps the
    /// uploaded scene and nothing is resubmitted) while live overrides pose it to
    /// the accepted snapshot `retained_for`, until that snapshot's canonical scene
    /// is ready.
    Layout(Rc<LayoutPreviewSnapshot>, Option<RetainedFor>),
    ProceduralLayout(Rc<ProceduralLayoutSnapshot>),
    Parts(Rc<PartsPreviewSnapshot>, Option<Element>),
}

pub(crate) const fn layout_viewer_context(workspace: Workspace) -> ViewerCanvasContext {
    match workspace {
        Workspace::Pcb => ViewerCanvasContext::Pcb,
        Workspace::Keymap => ViewerCanvasContext::Keymap,
        Workspace::Keycaps => ViewerCanvasContext::Keycaps,
        _ => ViewerCanvasContext::Layout,
    }
}

struct SourceView<'a> {
    identity: (&'a Scope, SnapshotToken, u64),
    pointer: usize,
    context: ViewerCanvasContext,
    cad: Option<&'a Rc<CadScene>>,
    preview: Option<&'a Rc<NativePreviewSnapshot>>,
    model_rows: Option<&'a ModelDeliveryRows>,
    models: &'a [boardstudio_model::model::PcbModel],
}

impl SourceView<'_> {
    /// Every input whose change re-projects the scene. Equal inputs reuse the
    /// cached projection (no new renderer sequence, no `setScene`).
    fn projection_inputs(
        &self,
        keycaps_preview: Option<&KeycapsCadPreview>,
        theme: &str,
        board_style: &'static str,
    ) -> ProjectionInputs {
        ProjectionInputs {
            source: self.pointer,
            preview: self
                .preview
                .map_or(0, |preview| Rc::as_ptr(preview) as usize),
            keycaps: keycaps_preview.map(|preview| preview.generation),
            models: self
                .model_rows
                .map(|rows| {
                    rows.delivered
                        .iter()
                        .map(|model| {
                            (
                                model.id.clone(),
                                Rc::as_ptr(&model.mesh) as usize,
                                model.matrix,
                            )
                        })
                        .collect()
                })
                .unwrap_or_default(),
            theme: theme.to_owned(),
            board_style,
        }
    }
}

impl ViewportSource {
    fn view<'a>(
        &'a self,
        model_rows: Option<&'a ModelDeliveryRows>,
        workspace: Workspace,
        live_scope: Option<&'a Scope>,
    ) -> Option<SourceView<'a>> {
        match self {
            Self::Case(case) => {
                let (identity, pointer, cad) = match (&case.scene, &case.preview) {
                    (Some(scene), _) => (
                        (&scene.scope, scene.token, scene.snapshot.document.revision),
                        Rc::as_ptr(scene) as usize,
                        Some(scene),
                    ),
                    (None, Some(preview)) => (
                        (
                            // A retained Case preview keeps the `scope_epoch` from when it
                            // was built; rebind to the live scope at the same location so
                            // mount and currency checks stay in sync across tab round trips.
                            live_scope
                                .filter(|scope| scope.same_location(&preview.owner.scope))
                                .unwrap_or(&preview.owner.scope),
                            preview.owner.snapshot_token,
                            preview.inputs.0.revision,
                        ),
                        Rc::as_ptr(preview) as usize,
                        None,
                    ),
                    (None, None) => return None,
                };
                let preview = case.preview.as_ref().filter(|preview| {
                    // Epoch-insensitive: the snapshot keeps its producing
                    // `scope_epoch` across tab round trips; the lease still
                    // pins the exact owner.
                    preview.owner.scope.same_location(identity.0)
                        && preview.lease.matches(&preview.owner)
                });
                Some(SourceView {
                    identity,
                    pointer,
                    context: ViewerCanvasContext::Case,
                    cad,
                    preview,
                    model_rows: preview.and(model_rows),
                    models: preview.map_or(&[], |preview| preview.pcb.preview().models.as_slice()),
                })
            }
            Self::Layout(preview, retained_for) => {
                if retained_for.is_none() && !preview.lease.matches(&preview.owner) {
                    return None;
                }
                Some(SourceView {
                    identity: (
                        &preview.owner.scope,
                        preview.owner.snapshot_token,
                        preview.document.revision,
                    ),
                    pointer: Rc::as_ptr(preview) as usize,
                    context: layout_viewer_context(workspace),
                    cad: None,
                    preview: None,
                    model_rows,
                    models: &preview.preview.models,
                })
            }
            Self::ProceduralLayout(procedural) => Some(SourceView {
                identity: (
                    &procedural.scope,
                    procedural.snapshot_token,
                    procedural.revision,
                ),
                pointer: Rc::as_ptr(procedural) as usize,
                context: layout_viewer_context(workspace),
                cad: None,
                preview: None,
                model_rows: None,
                models: &[],
            }),
            Self::Parts(preview, _) => {
                if !preview.lease.matches(&preview.owner) {
                    return None;
                }
                Some(SourceView {
                    identity: (
                        &preview.owner.scope,
                        preview.owner.snapshot_token,
                        preview.sample_document.revision,
                    ),
                    pointer: Rc::as_ptr(preview) as usize,
                    context: ViewerCanvasContext::Parts,
                    cad: None,
                    preview: None,
                    model_rows: preview.model_rows.as_ref(),
                    models: &preview.preview.models,
                })
            }
        }
    }

    pub(super) fn is_current(&self, runtime: &Runtime) -> bool {
        match self {
            Self::Case(case) => {
                if let Some(scene) = &case.scene {
                    let scope = runtime.scope();
                    if scope.as_ref() != Some(&scene.scope) {
                        return false;
                    }
                    let retained = runtime.cad_scene();
                    if scene.is_exact() {
                        // The runtime may retain the previous exact scene while a new one builds.
                        retained.is_some_and(|current| Rc::ptr_eq(&current, scene))
                    } else {
                        let owner = ScopedOwner::new(
                            scene.scope.clone(),
                            scene.token,
                            scene.snapshot.document.revision,
                        );
                        runtime.with_model(|model| {
                            owner.is_current(scope.as_ref(), model.accepted.as_ref(), None)
                        }) && retained.is_none_or(|current| {
                            // Exact CAD retires loading drafts. Only the stage's
                            // slider overlay may cover that same retained base.
                            !current.is_exact()
                                || current.token != scene.token
                                || (case.is_parametric_overlay
                                    && case
                                        .exact_scene
                                        .as_ref()
                                        .is_some_and(|base| Rc::ptr_eq(base, &current)))
                        })
                    }
                } else if let Some(preview) = &case.preview {
                    preview.lease.matches(&preview.owner)
                        && runtime.native_case_preview().is_some_and(|current| {
                            current.owner == preview.owner
                                && Rc::ptr_eq(&current.lease, &preview.lease)
                        })
                } else {
                    false
                }
            }
            Self::Layout(_, Some((scope, token, revision))) => {
                runtime.scope().as_ref() == Some(scope)
                    && runtime.model().accepted.as_ref().is_some_and(|accepted| {
                        accepted.token == *token && accepted.document.revision == *revision
                    })
            }
            Self::Layout(preview, None) => runtime.layout_preview().is_some_and(|current| {
                current.owner == preview.owner
                    && Rc::ptr_eq(&current.lease, &preview.lease)
                    && preview.lease.matches(&preview.owner)
            }),
            Self::ProceduralLayout(procedural) => {
                runtime.scope().as_ref() == Some(&procedural.scope)
                    && runtime.model().accepted.as_ref().is_some_and(|accepted| {
                        accepted.token == procedural.snapshot_token
                            && accepted.document.revision == procedural.revision
                    })
            }
            Self::Parts(preview, _) => {
                preview.lease.matches(&preview.owner)
                    && runtime.parts_preview_snapshot_is_current(preview)
            }
        }
    }
}

// Camera presets, commands and the control bridge, factored out into
// `super::bridge` and re-exported here so existing paths keep resolving.
pub use super::bridge::{
    CameraViewPreset, Viewport3dCanvasCssSize, Viewport3dCommand, Viewport3dControlBridge,
    Viewport3dDispatch, Viewport3dPickAtClient, Viewport3dPointOnPlaneAtClient,
    Viewport3dProjectPoints, Viewport3dQueries, use_viewport_3d_bridge,
};

#[derive(Clone)]
struct CaseHandleProjection {
    source: Rc<CadScene>,
    inputs: ProjectionInputs,
}

impl PartialEq for CaseHandleProjection {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.source, &other.source) && self.inputs == other.inputs
    }
}

impl CaseHandleProjection {
    fn continues_preview(&self, next: &Self) -> bool {
        Rc::ptr_eq(&self.source, &next.source) && self.inputs.continues_drag_in(&next.inputs)
    }
}

fn display_state(
    display: &CaseDisplay,
    selected_layer: &str,
    selected_ids: &[String],
    theme: &str,
    transient: TransientView,
) -> Result<serde_json::Value, String> {
    Ok(serde_json::json!({
        "hidden": &display.hidden,
        "selectedLayer": selected_layer,
        "selectedIds": selected_ids,
        "view": Into::<&'static str>::into(transient.assembly),
        "mode": Into::<&'static str>::into(transient.mode),
        "theme": theme,
        "explodeAmount": transient.explode_amount,
        "sectionPlane": transient.section_plane,
        "sectionPosition": transient.section_position,
        "sectionZMm": transient.section_z_mm,
        "showSectionPlane": transient.show_section_plane,
        "showHidden": transient.show_hidden,
        "translucentAssembly": transient.translucent_assembly,
        "dimNonSelected": transient.dim_non_selected,
        "showCompanionHalf": transient.show_companion_half,
        "forceShowHardware": transient.force_show_hardware,
        "colors": &display.colors,
    }))
}

/// Whether `next` differs from the last applied display state only in its
/// transient `selectedIds` highlight.
fn only_selection_changed(previous: Option<&serde_json::Value>, next: &serde_json::Value) -> bool {
    let without_selection = |state: &serde_json::Value| {
        let mut state = state.clone();
        if let Some(map) = state.as_object_mut() {
            map.remove("selectedIds");
        }
        state
    };
    previous.is_some_and(|previous| without_selection(previous) == without_selection(next))
}

fn handles_value(handles: &[ViewportHandle]) -> Result<serde_json::Value, String> {
    let number = |value: f32| {
        if value.is_finite() {
            serde_json::json!(value)
        } else {
            serde_json::Value::Null
        }
    };
    let point = |x, y| js_obj([("x", number(x)), ("y", number(y))]);
    let mut values = Vec::new();
    for handle in handles {
        values.push(js_obj([
            ("id", serde_json::json!(handle.id)),
            ("at", point(handle.x, handle.y)?),
            ("tangent", point(handle.tangent_x, handle.tangent_y)?),
            ("normal", point(handle.normal_x, handle.normal_y)?),
            ("length", number(handle.length)),
            ("z", number(handle.z)),
            ("invalid", serde_json::json!(handle.invalid)),
        ])?);
    }
    Ok(serde_json::Value::Array(values))
}

#[cfg(test)]
mod host_tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn control_bridge_dispatches_and_guards_stale_unregisters() {
        let bridge = Viewport3dControlBridge::new();
        assert!(!bridge.is_active());
        assert!(!bridge.fit());

        let log_a = Rc::new(RefCell::new(Vec::new()));
        let token_a = bridge.register({
            let log = log_a.clone();
            Rc::new(move |cmd| log.borrow_mut().push(cmd))
        });
        assert!(bridge.is_active());
        assert!(bridge.zoom_in());
        assert!(bridge.zoom_out());
        assert!(bridge.fit());
        assert!(bridge.view(CameraViewPreset::Top));
        assert_eq!(
            *log_a.borrow(),
            vec![
                Viewport3dCommand::ZoomIn,
                Viewport3dCommand::ZoomOut,
                Viewport3dCommand::Fit,
                Viewport3dCommand::View(CameraViewPreset::Top),
            ]
        );

        let log_b = Rc::new(RefCell::new(Vec::new()));
        let token_b = bridge.register({
            let log = log_b.clone();
            Rc::new(move |cmd| log.borrow_mut().push(cmd))
        });
        assert!(bridge.view(CameraViewPreset::Isometric));
        assert_eq!(
            *log_b.borrow(),
            vec![Viewport3dCommand::View(CameraViewPreset::Isometric)]
        );

        // Unregistering the newer registrant B must restore the live older registrant A.
        bridge.unregister(token_b);
        assert!(bridge.is_active());
        assert!(bridge.fit());
        assert_eq!(log_a.borrow().last(), Some(&Viewport3dCommand::Fit));

        // Stale unregister from B does not affect A; unregistering A clears the bridge.
        bridge.unregister(token_b);
        assert!(bridge.is_active());
        bridge.unregister(token_a);
        assert!(!bridge.is_active());
        assert!(!bridge.fit());
    }

    #[test]
    fn control_bridge_dispatches_interactive_quality_toggle() {
        let bridge = Viewport3dControlBridge::new();
        assert!(!bridge.set_interactive(true));

        let log = Rc::new(RefCell::new(Vec::new()));
        let token = bridge.register({
            let log = log.clone();
            Rc::new(move |cmd| log.borrow_mut().push(cmd))
        });
        assert!(bridge.set_interactive(true));
        assert!(bridge.set_interactive(false));
        assert_eq!(
            *log.borrow(),
            vec![
                Viewport3dCommand::SetInteractive(true),
                Viewport3dCommand::SetInteractive(false),
            ]
        );

        bridge.unregister(token);
        assert!(!bridge.set_interactive(true));
    }

    #[test]
    fn control_bridge_delegates_projection_pick_plane_and_camera_revision() {
        let bridge = Viewport3dControlBridge::new();
        assert_eq!(bridge.camera_revision(), 0);
        assert_eq!(bridge.canvas_css_size(), (0.0, 0.0));
        assert_eq!(bridge.pick_at_client(10.0, 20.0), None);
        assert_eq!(bridge.point_on_plane_at_client(10.0, 20.0, 1.6), None);
        assert_eq!(
            bridge.project_points(&[[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]),
            vec![
                ProjectedPoint {
                    x: 0.0,
                    y: 0.0,
                    visible: false,
                },
                ProjectedPoint {
                    x: 0.0,
                    y: 0.0,
                    visible: false,
                },
            ]
        );

        let token = bridge.register_viewport(Viewport3dQueries {
            dispatch: Rc::new(|_| {}),
            project_points: Rc::new(|points| {
                points
                    .iter()
                    .map(|p| ProjectedPoint {
                        x: f64::from(p[0]) * 10.0 + 400.0,
                        y: 300.0 - f64::from(p[1]) * 10.0,
                        visible: p[2] >= 0.0,
                    })
                    .collect()
            }),
            canvas_css_size: Rc::new(|| (800.0, 600.0)),
            pick_at_client: Rc::new(|x, y| (x > 100.0 && y > 100.0).then(|| "part-1".to_owned())),
            point_on_plane_at_client: Rc::new(|x, y, z| Some([x as f32, y as f32, z])),
            camera_pose: Rc::new(|| None),
        });

        assert_eq!(bridge.canvas_css_size(), (800.0, 600.0));
        assert_eq!(
            bridge.project_points(&[[1.0, 2.0, 0.0], [0.0, 0.0, -1.0]]),
            vec![
                ProjectedPoint {
                    x: 410.0,
                    y: 280.0,
                    visible: true,
                },
                ProjectedPoint {
                    x: 400.0,
                    y: 300.0,
                    visible: false,
                },
            ]
        );
        assert_eq!(bridge.pick_at_client(50.0, 50.0), None);
        assert_eq!(
            bridge.pick_at_client(150.0, 150.0).as_deref(),
            Some("part-1")
        );
        assert_eq!(
            bridge.point_on_plane_at_client(12.5, 24.0, 1.6),
            Some([12.5, 24.0, 1.6])
        );

        bridge.bump_camera_revision();
        bridge.bump_camera_revision();
        assert_eq!(bridge.camera_revision(), 2);

        bridge.unregister(token);
        assert_eq!(bridge.camera_revision(), 3);
        assert_eq!(bridge.canvas_css_size(), (0.0, 0.0));
        assert_eq!(bridge.pick_at_client(150.0, 150.0), None);
    }

    fn procedural(
        scope: &Scope,
        document: std::sync::Arc<boardstudio_model::model::ProjectDoc>,
        scene: std::sync::Arc<boardstudio_model::model::SceneDelta>,
    ) -> ViewportSource {
        ViewportSource::ProceduralLayout(Rc::new(ProceduralLayoutSnapshot {
            scope: scope.clone(),
            snapshot_token: SnapshotToken(5),
            revision: 3,
            document,
            scene,
            contours: Vec::new(),
            thickness: 1.6,
            transient_preview: false,
        }))
    }

    #[test]
    fn retained_layout_keeps_the_projection_and_warm_key_after_lease_retirement() {
        use boardstudio_application::{AcceptedSnapshot, SessionEpoch};
        use boardstudio_model::model::{BoardContours, Contour, PcbPreview, Vec2};
        use boardstudio_web_runtime::{
            layout_viewer_source::LayoutSourceCapture,
            test_support::{TestDoc, empty_scene},
        };
        use std::sync::Arc;

        let scope = Scope {
            session_epoch: SessionEpoch(1),
            scope_epoch: 0,
            document_id: "doc".into(),
            board_id: "board".into(),
            instance_id: None,
        };
        let document = Arc::new(TestDoc::new("doc").board("board", &[]).build());
        let revision = document.revision;
        let mut scene = empty_scene(revision);
        Arc::make_mut(&mut scene)
            .board_contours
            .push(BoardContours {
                board_id: "board".into(),
                contours: vec![Contour {
                    points: vec![
                        Vec2 { x: 0., y: 0. },
                        Vec2 { x: 20., y: 0. },
                        Vec2 { x: 0., y: 10. },
                    ],
                    hole: false,
                }],
            });
        let accepted = AcceptedSnapshot {
            token: SnapshotToken(4),
            session_epoch: scope.session_epoch,
            document,
            scene,
        };
        let capture = LayoutSourceCapture::capture(
            &accepted,
            &scope,
            1,
            "accepted".into(),
            Default::default(),
        )
        .unwrap();
        let preview = Rc::new(
            capture
                .accept_preview(PcbPreview {
                    revision,
                    thickness: 1.6,
                    contours: capture.contours.clone(),
                    surfaces: vec![],
                    holes: vec![],
                    models: vec![],
                    diagnostics: vec![],
                })
                .unwrap(),
        );
        let rows = ModelDeliveryRows::default();
        let keycaps = KeycapsCadPreview {
            generation: 2,
            scope: scope.clone(),
            token: accepted.token,
            revision,
            specs: vec![],
            bodies: vec![],
        };
        use crate::viewport_3d::assembly_viewer::{RetainedCanonicalScene, warm_canonical};
        {
            let first_mount = warm_canonical();
            *first_mount.borrow_mut() = Some(RetainedCanonicalScene {
                preview: preview.clone(),
                model_rows: Some(rows.clone()),
                keycaps: Some(Rc::new(keycaps.clone())),
            });
        }
        let remounted = warm_canonical()
            .borrow()
            .clone()
            .expect("remount kept the canonical scene");
        assert!(Rc::ptr_eq(&remounted.preview, &preview));
        let source = ViewportSource::Layout(remounted.preview.clone(), None);
        let view = source.view(Some(&rows), Workspace::Layout, None).unwrap();
        let owner = ViewerOwner::default();
        let identity = owner.next(view.identity).unwrap();
        let warm_key = warm_scene_key(
            &source,
            view.identity,
            "light",
            "layout",
            Some(&rows),
            Some(&keycaps),
            None,
        );
        assert!(warm_key.is_some());
        let payload = warm_projection(warm_key.clone(), |key| {
            project_source(
                &source,
                &identity,
                SceneProjectionInput {
                    theme: "light",
                    board_style: "layout",
                    preview: None,
                    model_rows: Some(&rows),
                    keycaps_preview: Some(&keycaps),
                    warm_scene_key: key,
                    companion: None,
                },
            )
        })
        .unwrap();
        assert_eq!(payload.input["selectedLayer"], "");
        let projection = Rc::new(RendererSceneProjection {
            identity,
            payload,
            case_pcb_ready: None,
        });
        let cache = ProjectionCache {
            _source: source.clone(),
            _preview: None,
            _models: Some(rows.clone()),
            _companion: None,
            inputs: view.projection_inputs(Some(&keycaps), "light", "layout"),
            projection: projection.clone(),
        };

        preview.lease.invalidate();
        assert!(source.view(Some(&rows), Workspace::Layout, None).is_none());
        let retained =
            ViewportSource::Layout(preview, Some((scope, SnapshotToken(5), revision + 1)));
        let view = retained.view(Some(&rows), Workspace::Layout, None).unwrap();
        let inputs = view.projection_inputs(Some(&keycaps), "light", "layout");
        let cached = cache.current_projection(&inputs, None, &owner).unwrap();
        assert!(Rc::ptr_eq(&cached, &projection));
        assert!(
            warm_scene_key(
                &retained,
                view.identity,
                "light",
                "layout",
                Some(&rows),
                Some(&keycaps),
                None,
            ) == warm_key
        );
        assert_eq!(owner.sequence.get(), 1);
        assert_eq!(cached.identity.snapshot_token, accepted.token);
        clear_warm_projection_cache();
    }

    #[test]
    fn warm_projection_reuses_payloads_only_for_identical_scene_inputs() {
        use boardstudio_model::model::{ProjectDoc, Readiness, SceneDelta};
        use std::sync::Arc;

        let scope = Scope {
            session_epoch: boardstudio_application::SessionEpoch(1),
            scope_epoch: 2,
            document_id: "doc-1".to_owned(),
            board_id: "board-a".to_owned(),
            instance_id: None,
        };
        let identity = (&scope, SnapshotToken(5), 3);
        let document = Arc::new(ProjectDoc::empty("doc-1", "Test"));
        let scene = Arc::new(SceneDelta {
            module_scenes: Vec::new(),
            revision: 3,
            transaction_id: String::new(),
            changed_ids: Vec::new(),
            transforms: Vec::new(),
            matrix_scenes: Vec::new(),
            contours: Vec::new(),
            board_contours: Vec::new(),
            board_readiness: Vec::new(),
            board_outline_scenes: Vec::new(),
            finding_markers: Vec::new(),
            findings: Vec::new(),
            readiness: Readiness {
                layout: true,
                outline: true,
                pcb: true,
                case_ready: false,
            },
        });
        let keycaps = |generation, revision| KeycapsCadPreview {
            generation,
            scope: scope.clone(),
            token: SnapshotToken(5),
            revision,
            specs: Vec::new(),
            bodies: Vec::new(),
        };
        let base = procedural(&scope, document.clone(), scene.clone());
        let key = |source: &ViewportSource, theme, keycaps: Option<&KeycapsCadPreview>| {
            warm_scene_key(source, identity, theme, "layout", None, keycaps, None)
        };
        let projected = std::cell::Cell::new(0);
        let fetch = |key| {
            warm_projection(key, |warm_scene_key| {
                projected.set(projected.get() + 1);
                Ok(ProjectedScenePayload {
                    warm_scene_key,
                    input: serde_json::json!({}),
                    meshes: Default::default(),
                    layers: Vec::new(),
                    transient: false,
                })
            })
            .expect("payload")
        };

        clear_warm_projection_cache();
        let first = fetch(key(&base, "dark", None));
        assert!(first.warm_scene_key.is_some());
        // A rebuilt snapshot over the same accepted document and scene still hits.
        let same = procedural(&scope, document.clone(), scene.clone());
        assert!(Rc::ptr_eq(&first, &fetch(key(&same, "dark", None))));
        assert_eq!(projected.get(), 1);

        let edited_document = Arc::new(ProjectDoc::empty("doc-1", "Test"));
        let edited_scene = Arc::new((*scene).clone());
        let current_keycaps = keycaps(9, 3);
        for (label, changed) in [
            ("theme", key(&base, "light", None)),
            (
                "document",
                key(
                    &procedural(&scope, edited_document.clone(), scene.clone()),
                    "dark",
                    None,
                ),
            ),
            (
                "scene",
                key(
                    &procedural(&scope, document.clone(), edited_scene.clone()),
                    "dark",
                    None,
                ),
            ),
            ("keycaps", key(&base, "dark", Some(&current_keycaps))),
        ] {
            assert!(changed.is_some(), "{label}");
            assert!(changed != key(&base, "dark", None), "{label}");
        }
        assert!(
            key(&base, "dark", Some(&current_keycaps)) != key(&base, "dark", Some(&keycaps(10, 3)))
        );
        // The keycap generation can remain current across newer viewer revisions.
        assert!(
            key(&base, "dark", Some(&keycaps(9, 4))) == key(&base, "dark", Some(&current_keycaps))
        );

        let case_source = ViewportSource::Case(CaseViewerSource {
            scene: None,
            is_parametric_overlay: false,
            preview: None,
            toolbar_extra: None,
            edit_labels: Vec::new(),
            edit_mode: None,
            exact_scene: None,
            handles: Vec::new(),
            handle_preview: None,
            gesture_message: None,
            selected_reference: None,
        });
        assert!(key(&case_source, "dark", None).is_none());

        // Three distinct scenes stay warm simultaneously; a fourth evicts the LRU slot.
        let light = fetch(key(&base, "light", None));
        assert_ne!(light.warm_scene_key, first.warm_scene_key);
        let third = fetch(key(&base, "high-contrast", None));
        assert_ne!(third.warm_scene_key, first.warm_scene_key);
        // All three stay warm: revisits reproject nothing.
        let projections_before = projected.get();
        assert!(Rc::ptr_eq(&first, &fetch(key(&base, "dark", None))));
        assert!(Rc::ptr_eq(&light, &fetch(key(&base, "light", None))));
        assert!(Rc::ptr_eq(
            &third,
            &fetch(key(&base, "high-contrast", None))
        ));
        assert_eq!(projected.get(), projections_before);
        let fourth = fetch(key(&base, "sepia", None));
        assert_ne!(fourth.warm_scene_key, first.warm_scene_key);
        assert!(!Rc::ptr_eq(&first, &fetch(key(&base, "dark", None))));
        let projections = projected.get();
        clear_warm_projection_cache();
        fetch(key(&base, "dark", None));
        assert_eq!(projected.get(), projections + 1);
        clear_warm_projection_cache();
    }

    #[test]
    fn layer_slice_and_full_placement_publish_distinct_display_states() {
        let state = |view| display_state(&CaseDisplay::default(), "", &[], "dark", view).unwrap();
        let original = TransientView::default();
        let sliced = original.with_layer_slice_placement(Some(-2.75), true);
        let layer = state(sliced);
        assert_eq!(layer["view"], "section");
        assert_eq!(layer["sectionPlane"], "XY");
        assert_eq!(layer["sectionZMm"], -2.75);
        assert_eq!(layer["showSectionPlane"], false);
        assert_eq!(layer["dimNonSelected"], true);
        assert_eq!(layer["translucentAssembly"], false);
        let full = state(sliced.with_translucent_placement(true));
        assert!(full["sectionZMm"].is_null());
        assert_eq!(full["view"], "assembled");
        assert_eq!(full["translucentAssembly"], true);
        assert_eq!(full["dimNonSelected"], true);
        assert_eq!(full["showCompanionHalf"], true);
        assert_eq!(state(original)["dimNonSelected"], false);
        assert!(!only_selection_changed(Some(&layer), &full));
    }

    #[test]
    fn selection_highlight_rides_beside_the_saved_display_without_mutating_it() {
        let display = CaseDisplay {
            hidden: vec!["Keycaps".into()],
            colors: [("sw1".to_owned(), "#112233".to_owned())].into(),
        };
        let saved = display.clone();
        let idle = display_state(&display, "pcb", &[], "dark", TransientView::default()).unwrap();
        let selected = display_state(
            &display,
            "pcb",
            &["sw1".to_owned(), "keycap:sw1".to_owned()],
            "dark",
            TransientView::default(),
        )
        .unwrap();
        assert_eq!(display, saved);
        assert_eq!(selected["colors"], serde_json::json!({ "sw1": "#112233" }));
        assert_eq!(selected["hidden"], serde_json::json!(["Keycaps"]));
        assert_eq!(
            selected["selectedIds"],
            serde_json::json!(["sw1", "keycap:sw1"])
        );
        assert!(only_selection_changed(Some(&idle), &selected));
        assert!(!only_selection_changed(None, &selected));
        let recolored = CaseDisplay {
            colors: [("sw1".to_owned(), "#445566".to_owned())].into(),
            ..display
        };
        let recolored =
            display_state(&recolored, "pcb", &[], "dark", TransientView::default()).unwrap();
        assert!(!only_selection_changed(Some(&idle), &recolored));
    }

    #[test]
    fn warm_model_identity_tracks_redelivered_meshes_and_placement() {
        use boardstudio_web_runtime::model_delivery::{DeliveredModel, ValidatedMesh};

        let mesh = || {
            Rc::new(ValidatedMesh {
                positions: Rc::from([0.0_f32; 9].as_slice()),
                normals: Rc::from([0.0_f32; 9].as_slice()),
                colors: None,
                step_bounds: None,
                vendor_step: None,
            })
        };
        let rows = |mesh: &Rc<ValidatedMesh>, matrix| ModelDeliveryRows {
            delivered: vec![DeliveredModel {
                id: "U1".to_owned(),
                mesh: mesh.clone(),
                matrix,
            }],
            ..ModelDeliveryRows::default()
        };
        let (first, redelivered) = (mesh(), mesh());
        let identity = warm_models(Some(&rows(&first, None)));
        assert!(identity == warm_models(Some(&rows(&first, None))));
        // Same vertex count, new delivery.
        assert!(identity != warm_models(Some(&rows(&redelivered, None))));
        assert!(identity != warm_models(Some(&rows(&first, Some([1.0; 16])))));
        assert!(identity != warm_models(None));
    }

    #[test]
    fn case_source_survives_expired_preview_lease_with_valid_scene_and_rebinds_preview_scope_epoch()
    {
        use boardstudio_application::Scope;
        use boardstudio_model::model::{PreparedCaseAssemblyIR, Vec2};
        use boardstudio_web_host::cad_jobs::CadResult;
        use boardstudio_web_runtime::case_generation_lifecycle::CaseSceneFidelity;
        use boardstudio_web_runtime::test_support::{TestDoc, block_on, new_native_runtime};

        let runtime = new_native_runtime();
        let doc = TestDoc::new("case-lease")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 20., y: 16. })
            .build();
        runtime.open_project(doc).unwrap();
        let accepted = runtime.model().accepted.unwrap();
        let scope = runtime.scope().unwrap();
        block_on(runtime.prepare_native_case_preview(
            scope.clone(),
            accepted.token,
            accepted.document.revision,
        ))
        .unwrap();
        let preview = runtime.native_case_preview().unwrap();

        // A retained preview keeps its producing `scope_epoch`; `view()` rebinds
        // to the live scope at the same location across intra-project round trips.
        let mut bumped_scope: Scope = scope.clone();
        bumped_scope.scope_epoch = bumped_scope.scope_epoch.wrapping_add(1);
        let preview_only = ViewportSource::Case(CaseViewerSource {
            scene: None,
            is_parametric_overlay: false,
            preview: Some(preview.clone()),
            toolbar_extra: None,
            edit_labels: Vec::new(),
            edit_mode: None,
            exact_scene: None,
            handles: Vec::new(),
            handle_preview: None,
            gesture_message: None,
            selected_reference: None,
        });
        assert!(preview_only.is_current(&runtime));
        let rebound_view = preview_only
            .view(None, Workspace::Case, Some(&bumped_scope))
            .unwrap();
        assert_eq!(rebound_view.identity.0, &bumped_scope);

        // Attach a valid exact scene alongside the preview, then expire the preview lease.
        let revision = accepted.document.revision;
        let scene = Rc::new(CadScene {
            scope,
            token: accepted.token,
            snapshot: accepted,
            result: CadResult::default(),
            prepared: Rc::new(PreparedCaseAssemblyIR {
                revision,
                bodies: Vec::new(),
            }),
            physical_fingerprint: None,
            mechanical: None,
            fidelity: CaseSceneFidelity::Exact,
            contours: Rc::from(preview.pcb.contours()),
        });
        runtime.set_cad_scene_test(Some(scene.clone()));
        let with_scene = ViewportSource::Case(CaseViewerSource {
            scene: Some(scene),
            is_parametric_overlay: false,
            preview: Some(preview.clone()),
            toolbar_extra: None,
            edit_labels: Vec::new(),
            edit_mode: None,
            exact_scene: None,
            handles: Vec::new(),
            handle_preview: None,
            gesture_message: None,
            selected_reference: None,
        });

        preview.lease.invalidate();
        assert!(
            !preview_only.is_current(&runtime),
            "preview-only Case source must fail currency once its lease expires"
        );
        assert!(
            with_scene.is_current(&runtime),
            "valid Case scene must remain current even after its optional PCB preview lease expires"
        );
    }
}
