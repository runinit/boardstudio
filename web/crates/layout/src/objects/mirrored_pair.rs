//! Private, source-parity projection for the new mirrored-pair placement.
use super::matrix_preparation::{
    matrix_dimensions_valid, matrix_source, owner_source_matches, prepare_matrix_definitions,
    reversible_layout_param, session_scope_matches,
};
pub use super::workspace_state::{MirroredPairCreated, MirroredPairOwner};
use crate::matrix_setup_operation::{MatrixSetupRequest, next_matrix_id};
use crate::{
    mirrored_pair_geometry::{MirroredPairGeometryInput, MirroredPairIds, project_mirrored_pair},
    mirrored_pair_lifecycle::{PairFormStage, PairFormState},
    presentation::canvas_interaction::{CanvasMode, LayoutInteraction},
    runtime::Runtime,
};
use boardstudio_application::{AcceptedSnapshot, EditResolver, Resolution};
use boardstudio_model::model::{EditOperation, Layout, Matrix, MatrixScene, PartDefinition, Vec2};
use boardstudio_web_ui_model::Workspace;
use dioxus::prelude::*;
use std::{cell::Cell, collections::BTreeSet, rc::Rc};

mod canvas_overlay;
mod form;
pub use canvas_overlay::MirroredPairCanvasOverlay;
pub(super) use form::MatrixFieldSignals;
use form::valid_pair_inputs;
pub use form::{MirroredPairFormProjection, MirroredPairFormValues, MirroredPairRequest};
#[derive(Clone, PartialEq)]
pub struct MirroredPairSession {
    pub form: Option<MirroredPairFormProjection>,
    pub placement: Option<MirroredPairPlacement>,
    pub can_open: bool,
    pub owns_canvas: bool,
    pub on_open: EventHandler<()>,
    pub on_cancel: EventHandler<MirroredPairOwner>,
    pub on_preview: EventHandler<MirroredPairRequest>,
    pub on_move: EventHandler<MirroredPairMove>,
    pub on_commit: EventHandler<MirroredPairMove>,
    pub on_created: EventHandler<MirroredPairCreated>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct MirroredPairPlacement {
    pub owner: MirroredPairOwner,
    pub pair: crate::mirrored_pair_geometry::MirroredPairProjection,
    pub left_scene: MatrixScene,
    pub right_scene: MatrixScene,
}
#[derive(Clone, Debug, PartialEq)]
pub struct MirroredPairMove {
    pub owner: MirroredPairOwner,
    pub center: Vec2,
}
/// Resolve creating a mirrored pair against the accepted document at execution time.
/// The pair was prepared from values captured at submit; here the board must still exist
/// and none of the new matrices or layouts may already be in use.
fn mirrored_pair_resolver(
    board_id: String,
    left: Layout,
    right: Layout,
    matrix: Matrix,
    right_mid: String,
    definitions: Vec<PartDefinition>,
) -> EditResolver {
    EditResolver::new("layout-mirrored-pair", move |acc: &AcceptedSnapshot| {
        let doc = &acc.document;
        if !doc.boards.iter().any(|b| b.id == board_id) {
            return Resolution::Retire("The board no longer exists.".into());
        }
        if [&matrix.id, &right_mid, &left.id, &right.id]
            .into_iter()
            .any(|id| {
                doc.matrices.iter().any(|m| m.id == *id) || doc.layouts.iter().any(|l| l.id == *id)
            })
        {
            return Resolution::Retire("The mirrored pair's identity is already in use.".into());
        }
        Resolution::submit(
            vec![
                matrix.id.clone(),
                right_mid.clone(),
                left.id.clone(),
                right.id.clone(),
            ],
            EditOperation::CreateMirroredPair {
                left: left.clone(),
                right: right.clone(),
                matrix: Box::new(matrix.clone()),
                definitions: Some(definitions.clone()),
            },
        )
    })
}

#[derive(Clone)]
struct ActivePair {
    request: MirroredPairRequest,
    matrix: Matrix,
    definitions: Vec<PartDefinition>,
    ids: MirroredPairIds,
    placement: MirroredPairPlacement,
}

const STALE_BOARD_ERROR: &str =
    "The accepted board changed. Cancel this setup and reopen it before placing a pair.";

#[derive(Clone)]
struct PairUi {
    open: Option<MirroredPairOwner>,
    form_state: PairFormState<MirroredPairFormValues>,
    preparing: Option<MirroredPairOwner>,
    placement: Option<ActivePair>,
    error: Option<String>,
    status: Option<String>,
}

impl Default for PairUi {
    fn default() -> Self {
        Self {
            open: None,
            form_state: PairFormState::new(MirroredPairFormValues::default()),
            preparing: None,
            placement: None,
            error: None,
            status: None,
        }
    }
}

impl PairUi {
    fn reset(&mut self) {
        self.open = None;
        self.preparing = None;
        self.placement = None;
        self.error = None;
        self.status = None;
        self.form_state = PairFormState::new(MirroredPairFormValues::default());
    }
    fn fail(&mut self, msg: String) {
        self.form_state.stage = PairFormStage::Setup;
        self.preparing = None;
        self.error = Some(msg);
        self.status = None;
    }
    fn mark_stale(&mut self) {
        self.preparing = None;
        self.placement = None;
        self.form_state.stage = PairFormStage::Setup;
        self.status = None;
        self.error = Some(STALE_BOARD_ERROR.into());
    }
    fn is_stale_marked(&self) -> bool {
        self.preparing.is_none()
            && self.placement.is_none()
            && self.form_state.stage == PairFormStage::Setup
            && self.status.is_none()
            && self.error.as_deref() == Some(STALE_BOARD_ERROR)
    }
    fn clear_stale(&mut self, owner: &MirroredPairOwner) {
        if self.preparing.as_ref() == Some(owner) {
            if self.open.as_ref() == Some(owner) {
                self.mark_stale();
            } else {
                self.preparing = None;
                self.form_state.stage = PairFormStage::Setup;
                self.status = None;
            }
        }
    }
}

fn owner_live(rt: &Runtime, owner: &MirroredPairOwner, ws: Workspace) -> bool {
    if ws != Workspace::Layout || rt.scope().as_ref() != Some(&owner.scope) {
        return false;
    }
    matrix_source(rt, &rt.model(), rt.scope().as_ref(), ws).is_some_and(|(s, sc, _)| {
        owner_source_matches(&owner.scope, owner.snapshot_token, owner.revision, &sc, s)
    })
}

pub fn use_mirrored_pair(
    runtime: Rc<Runtime>,
    workspace: Signal<Workspace>,
    on_created: EventHandler<MirroredPairCreated>,
) -> MirroredPairSession {
    super::matrix_preparation::use_creation_source();
    let inter = use_context::<LayoutInteraction>();
    let mut ui = use_signal(PairUi::default);
    let alive = use_hook(|| Rc::new(Cell::new(true)));
    let on_created_cell = use_hook(|| Rc::new(Cell::new(on_created)));
    on_created_cell.set(on_created);
    use_drop({
        let a = alive.clone();
        move || {
            a.set(false);
            inter.end(CanvasMode::PlacingMirroredPair);
        }
    });

    let on_open = use_callback({
        let rt = runtime.clone();
        move |_| {
            if ui.read().open.is_some()
                || ui.read().preparing.is_some()
                || ui.read().placement.is_some()
            {
                return;
            }
            let (m, sc) = (rt.model(), rt.scope());
            let Some((snap, scope, board_id)) = matrix_source(&rt, &m, sc.as_ref(), workspace())
            else {
                ui.write().error = Some(
                    "Open a saved, editable board in Layout before creating a mirrored pair."
                        .into(),
                );
                return;
            };
            if !inter.begin(CanvasMode::PlacingMirroredPair) {
                return;
            }
            let mut s = ui.write();
            s.form_state = PairFormState::new(MirroredPairFormValues::default());
            s.error = None;
            s.status = None;
            s.open = Some(MirroredPairOwner {
                scope,
                board_id,
                snapshot_token: snap.token,
                revision: snap.document.revision,
            });
        }
    });

    let on_cancel = use_callback(move |o: MirroredPairOwner| {
        let active = {
            let s = ui.read();
            s.open.as_ref() == Some(&o)
                || s.placement.as_ref().is_some_and(|p| p.placement.owner == o)
        };
        if crate::mirrored_pair_lifecycle::pair_cancel_is_allowed(active, false) {
            ui.write().reset();
            inter.end(CanvasMode::PlacingMirroredPair);
        }
    });

    let on_preview = use_callback({
        let (rt, alive) = (runtime.clone(), alive.clone());
        move |req: MirroredPairRequest| start_preview(&rt, inter, ui, &alive, workspace, req)
    });

    let on_move = use_callback({
        let rt = runtime.clone();
        move |req: MirroredPairMove| {
            if inter.current() != Some(CanvasMode::PlacingMirroredPair) {
                return;
            }
            let Some(mut act) = ui
                .read()
                .placement
                .clone()
                .filter(|a| a.placement.owner == req.owner)
            else {
                return;
            };
            if !ui.with(|s| s.open.as_ref() == Some(&req.owner))
                || !owner_live(&rt, &req.owner, workspace())
            {
                return;
            }
            match project_pair(&act.matrix, &act.ids, &act.request, req.center) {
                Ok(pair) => {
                    act.placement.pair = pair;
                    let mut s = ui.write();
                    s.placement = Some(act);
                    s.error = None;
                }
                Err(msg) => ui.write().error = Some(msg),
            }
        }
    });

    let on_commit = use_callback({
        let (rt, on_created_cell) = (runtime.clone(), on_created_cell.clone());
        move |req: MirroredPairMove| {
            let owner = req.owner;
            if inter.current() != Some(CanvasMode::PlacingMirroredPair)
                || !ui.with(|s| s.open.as_ref() == Some(&owner))
                || !owner_live(&rt, &owner, workspace())
            {
                return;
            }
            let Some(act) = ui
                .read()
                .placement
                .clone()
                .filter(|a| a.placement.owner == owner)
            else {
                return;
            };
            let pair = match project_pair(&act.matrix, &act.ids, &act.request, req.center) {
                Ok(pair) => pair,
                Err(msg) => {
                    ui.write().error = Some(msg);
                    return;
                }
            };
            let (left_id, right_id, left_mid, right_mid) = (
                pair.left.id.clone(),
                pair.right.id.clone(),
                pair.matrix.id.clone(),
                act.ids.right_matrix_id.clone(),
            );
            match rt.commit(
                "layout-mirrored-pair",
                mirrored_pair_resolver(
                    owner.board_id.clone(),
                    pair.left,
                    pair.right,
                    pair.matrix,
                    right_mid.clone(),
                    act.definitions,
                ),
            ) {
                Ok(snap) => {
                    let on_board = rt.model().active_board_id == owner.board_id;
                    ui.write().reset();
                    inter.end(CanvasMode::PlacingMirroredPair);
                    if on_board {
                        on_created_cell.get().call(MirroredPairCreated {
                            scope: owner.scope.clone(),
                            owner,
                            result_token: snap.token,
                            result_revision: snap.document.revision,
                            left_layout_id: left_id,
                            right_layout_id: right_id,
                            left_matrix_id: left_mid,
                            right_matrix_id: right_mid,
                        });
                    }
                }
                Err(msg) => {
                    let mut s = ui.write();
                    s.placement = None;
                    s.form_state.stage = PairFormStage::Setup;
                    s.error = Some(msg);
                    s.status = None;
                }
            }
        }
    });

    let (mut form, placement, owns_canvas) = {
        let s = ui.read();
        let form = s
            .open
            .as_ref()
            .filter(|_| s.form_state.setup_is_visible())
            .map(|owner| MirroredPairFormProjection {
                editable: s.form_state.setup_is_editable() && s.preparing.is_none(),
                owner: owner.clone(),
                values: s.form_state.values.clone(),
                error: s.error.clone(),
                status: s.status.clone(),
            });
        let owns_canvas = s.open.is_some() || s.preparing.is_some() || s.placement.is_some();
        (
            form,
            s.placement.as_ref().map(|a| a.placement.clone()),
            owns_canvas,
        )
    };
    if let Some(form) = &mut form {
        form.editable = form.editable && owner_live(&runtime, &form.owner, workspace());
    }
    let can_open = inter.current().is_none()
        && !owns_canvas
        && matrix_source(
            &runtime,
            &runtime.model(),
            runtime.scope().as_ref(),
            workspace(),
        )
        .is_some();
    use_effect(use_reactive(
        (
            &(
                runtime.scope(),
                runtime
                    .model()
                    .accepted
                    .map(|s| (s.token, s.document.revision)),
            ),
            &workspace(),
            &owns_canvas,
        ),
        {
            let rt = runtime.clone();
            move |(_, ws, owns)| {
                if !owns {
                    inter.end(CanvasMode::PlacingMirroredPair);
                }
                let Some(o) = ui.peek().open.clone() else {
                    return;
                };
                if ws != Workspace::Layout || !session_scope_matches(&rt, &o.scope) {
                    ui.write().reset();
                    inter.end(CanvasMode::PlacingMirroredPair);
                } else if rt.model().accepted.as_ref().is_none_or(|s| {
                    !owner_source_matches(&o.scope, o.snapshot_token, o.revision, &o.scope, s)
                }) && !ui.peek().is_stale_marked()
                {
                    ui.write().mark_stale();
                }
            }
        },
    ));

    MirroredPairSession {
        form,
        placement,
        can_open,
        owns_canvas,
        on_open,
        on_cancel,
        on_preview,
        on_move,
        on_commit,
        on_created,
    }
}

fn start_preview(
    rt: &Rc<Runtime>,
    inter: LayoutInteraction,
    mut ui: Signal<PairUi>,
    alive: &Rc<Cell<bool>>,
    ws: Signal<Workspace>,
    req: MirroredPairRequest,
) {
    let ok = {
        let s = ui.read();
        inter.current() == Some(CanvasMode::PlacingMirroredPair)
            && s.open.as_ref() == Some(&req.owner)
            && s.preparing.is_none()
            && s.placement.is_none()
            && s.form_state.setup_is_editable()
            && ws() == Workspace::Layout
            && rt.scope().as_ref() == Some(&req.owner.scope)
    };
    if !ok {
        return;
    }
    if !valid_pair_inputs(
        &req.left_name,
        &req.right_name,
        matrix_dimensions_valid(req.rows, req.columns),
        req.gap_mm,
    ) {
        ui.write().error = Some(
            "Choose distinct names, a non-negative gap, and dimensions up to 4096 cells.".into(),
        );
        return;
    }
    let (model, live_scope) = (rt.model(), rt.scope());
    let Some((snap, scope, board_id)) = matrix_source(rt, &model, live_scope.as_ref(), ws()) else {
        ui.write().error =
            Some("The selected board is no longer ready for mirrored-pair placement.".into());
        return;
    };
    if !owner_source_matches(
        &req.owner.scope,
        req.owner.snapshot_token,
        req.owner.revision,
        &scope,
        snap,
    ) {
        ui.write().error = Some(
            "The accepted board changed. Close this setup and reopen it before placing a pair."
                .into(),
        );
        return;
    }
    let rev = reversible_layout_param(&snap.document);
    let left_mid = next_matrix_id(
        &snap.document.matrices,
        &snap.document.definitions,
        &snap.document.parts,
        req.preset.as_str(),
        rev,
    );
    {
        let mut s = ui.write();
        s.form_state = PairFormState {
            stage: PairFormStage::Preparing,
            values: MirroredPairFormValues {
                left_name: req.left_name.clone(),
                right_name: req.right_name.clone(),
                rows: req.rows.to_string(),
                columns: req.columns.to_string(),
                preset: req.preset,
                gap_mm: req.gap_mm.to_string(),
            },
        };
        s.preparing = Some(req.owner.clone());
        s.error = None;
        s.status = Some("Preparing mirrored pair definitions…".into());
    }
    let (rt, alive, acc, owner) = (rt.clone(), alive.clone(), snap.clone(), req.owner.clone());
    spawn(async move {
        let cur = || {
            alive.get()
                && ui.with(|s| s.open.as_ref() == Some(&owner))
                && owner_live(&rt, &owner, ws())
        };
        let prep = prepare_matrix_definitions(
            left_mid,
            board_id,
            MatrixSetupRequest {
                rows: req.rows,
                columns: req.columns,
                preset: req.preset,
            },
            rev,
            cur,
        )
        .await;
        if !alive.get() {
            return;
        }
        let prep = match prep {
            Ok(Some(p)) if cur() => p,
            Err(msg) if cur() => {
                ui.write().fail(msg);
                return;
            }
            _ => {
                ui.write().clear_stale(&owner);
                return;
            }
        };
        match build_active_pair(&rt, &acc, owner.clone(), req, prep.matrix, prep.definitions) {
            Ok(active) if cur() => {
                let mut s = ui.write();
                s.placement = Some(active);
                s.form_state.stage = PairFormStage::Placement;
                s.preparing = None;
                s.error = None;
                s.status = Some("Place linked halves · Click to place · Esc cancels".into());
            }
            Err(msg) if cur() => ui.write().fail(msg),
            _ => ui.write().clear_stale(&owner),
        }
    });
}

fn project_pair(
    matrix: &Matrix,
    ids: &MirroredPairIds,
    req: &MirroredPairRequest,
    center: Vec2,
) -> Result<crate::mirrored_pair_geometry::MirroredPairProjection, String> {
    project_mirrored_pair(
        matrix.clone(),
        ids,
        &MirroredPairGeometryInput {
            left_name: req.left_name.clone(),
            right_name: req.right_name.clone(),
            gap_mm: req.gap_mm,
        },
        center,
    )
}

fn build_active_pair(
    rt: &Runtime,
    acc: &AcceptedSnapshot,
    owner: MirroredPairOwner,
    mut req: MirroredPairRequest,
    matrix: Matrix,
    definitions: Vec<PartDefinition>,
) -> Result<ActivePair, String> {
    let mut matrices = acc.document.matrices.clone();
    matrices.push(matrix.clone());
    let mut defs = acc.document.definitions.clone();
    defs.extend(definitions.iter().cloned());
    let rev = reversible_layout_param(&acc.document);
    let ids = MirroredPairIds {
        right_matrix_id: next_matrix_id(
            &matrices,
            &defs,
            &acc.document.parts,
            req.preset.as_str(),
            rev,
        ),
        left_layout_id: next_layout_id(&acc.document.layouts, "mirrored-left"),
        right_layout_id: next_layout_id(&acc.document.layouts, "mirrored-right"),
    };
    let initial = project_pair(&matrix, &ids, &req, Vec2::default())?;
    // Ticket 11: propose the stored gap before preview (translation-invariant across placement moves).
    let adapted_gap = boardstudio_core_kernel::matrix::layout::proposed_creation_gap(
        &acc.document,
        &initial.matrix,
        initial.axis_x,
    )?;
    let prev = req.gap_mm;
    req.gap_mm = adapted_gap;
    let pair = if adapted_gap > prev {
        project_pair(&matrix, &ids, &req, Vec2::default())?
    } else {
        initial
    };
    let scenes = rt.project_matrices(
        acc.document.revision,
        vec![pair.matrix.clone(), pair.right_preview.clone()],
    )?;
    let [left_scene, right_scene] = scenes.as_slice() else {
        return Err("Core returned an incomplete mirrored-pair preview.".into());
    };
    Ok(ActivePair {
        request: req,
        matrix,
        definitions,
        ids,
        placement: MirroredPairPlacement {
            owner,
            pair,
            left_scene: left_scene.clone(),
            right_scene: right_scene.clone(),
        },
    })
}

fn next_layout_id(layouts: &[Layout], prefix: &str) -> String {
    let used: BTreeSet<&str> = layouts.iter().map(|l| l.id.as_str()).collect();
    (1u64..)
        .map(|n| format!("{prefix}-{n}"))
        .find(|c| !used.contains(c.as_str()))
        .unwrap_or_else(|| format!("{prefix}-next"))
}
