//! The matrix, row, column and key transform inspector: every field edit builds one
//! `EditOperation` against the accepted matrix and commits it synchronously.
pub use super::workspace_state::MatrixTransformInspectorOwner;
use super::{
    ScopedTreeContext, TreeContext,
    layout_rail::LayoutTransformRuntime,
    matrix_preset::{missing_definitions, switch_choices},
};
use crate::matrix_relations::{DepartureAction, field_preview};
use crate::matrix_setup_operation::next_matrix_id;
use crate::matrix_transform_operation::{
    MatrixTransformField as Field, MatrixTransformFields, MatrixTransformValue as Value,
    attachment_component_choices, build_operation, column_angle, key_half_exception,
    key_half_exception_at_resolver, key_half_exception_omitted, set_cells_enabled,
};
use boardstudio_application::{AcceptedSnapshot, EditResolver, Resolution};
use boardstudio_model::model::{
    AggregateMethod, AnchorPart, EditOperation, Follow, Matrix, MatrixAnchor, MatrixSplayAffect,
    Mirror, PartDefinition, Vec2, convert_offset_available,
};
use boardstudio_web_catalogue::bundled::{load_all_catalogue_definitions, reversible_layout};
use boardstudio_web_layout_core::layout_delete::selected_matrix_cells;
use boardstudio_web_layout_core::mirror_links::{matrix_is_linked, partner_layout};
use boardstudio_web_layout_core::{
    matrix_by_id, rail_drag::nudge_session_is_ready, scene_by_id, scene_cell_in,
};
use boardstudio_web_ui_model::state::{FieldPreview, FieldPreviewSourceSlot, FieldPreviewState};
use boardstudio_web_ui_shared::inspector_fields::{
    NumericField, SelectField, ToggleField, format_numeric,
};
use boardstudio_web_ui_shared::inspector_primitives::{
    ChoiceRow, PanelAccordion, PanelSection, RelationCard, RelationLine, SubSection,
};
use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};
use dioxus::prelude::*;
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq)]
pub struct MatrixTransformProjection {
    pub owner: MatrixTransformInspectorOwner,
    pub fields: MatrixTransformFields,
}

/// Whether a departure (a reset or convert listed under Relations) can run now, and why not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DepartureControl {
    pub label: &'static str,
    pub disabled: bool,
    pub reason: Option<String>,
}

/// What the transform inspector and the canvas controls need: the runtime, the selection they
/// edit, the splay scope the user chose and the canvas multi-pick draft.
#[derive(Clone, PartialEq)]
pub struct MatrixTransformController {
    pub runtime: LayoutTransformRuntime,
    pub selected: Option<ScopedTreeContext>,
    pub splay_affect: Signal<MatrixSplayAffect>,
    /// The pending canvas multi-Pick draft, owner-tagged so a selection change orphans it.
    pub aggregate_pick_draft: Signal<Option<(MatrixTransformInspectorOwner, Vec<AnchorPart>)>>,
    /// The bundled catalogue's definitions, loaded once per document reversibility, so a key can
    /// pick an assembly or attach a component the document does not hold yet.
    pub catalogue: Signal<Vec<PartDefinition>>,
}

pub fn use_workspace_matrix_transform(
    runtime: std::rc::Rc<crate::runtime::Runtime>,
    selected: Signal<Option<ScopedTreeContext>>,
    splay_affect: Signal<MatrixSplayAffect>,
) -> MatrixTransformController {
    let catalogue = use_signal(Vec::<PartDefinition>::new);
    let store = boardstudio_web_ui_model::try_use_app_store();
    if let Some(store) = store {
        let _ = store.document.read();
    }
    let rev = runtime
        .model()
        .accepted
        .as_ref()
        .map(|s| reversible_layout(&s.document));
    let selected_context = selected.read().clone();
    let has_matrix_selection = matches!(
        selected_context.as_ref().map(|ctx| &ctx.context),
        Some(
            TreeContext::Matrix { .. }
                | TreeContext::Row { .. }
                | TreeContext::Column { .. }
                | TreeContext::Key { .. }
        )
    );
    let in_layout = store
        .is_none_or(|store| (store.workspace)() == boardstudio_web_ui_model::Workspace::Layout);
    let cached_ready =
        rev.is_some_and(|r| boardstudio_web_catalogue::catalogue::cached_bundled(r).is_some());
    let loaded_rev = use_hook(|| std::rc::Rc::new(std::cell::Cell::new(None::<bool>)));
    let pending_task =
        use_hook(|| std::rc::Rc::new(std::cell::Cell::new(None::<dioxus::core::Task>)));
    use_effect(use_reactive(
        (&rev, &has_matrix_selection, &in_layout, &cached_ready),
        move |(rev, has_matrix_selection, in_layout, cached_ready)| {
            if let Some(task) = pending_task.take() {
                task.cancel();
            }
            let Some(rev) = rev else { return };
            if loaded_rev.get() == Some(rev) && !catalogue.peek().is_empty() {
                return;
            }
            if !cached_ready && !has_matrix_selection && !in_layout {
                return;
            }
            let mut catalogue = catalogue;
            let loaded_rev = loaded_rev.clone();
            let defer = !cached_ready && !has_matrix_selection;
            pending_task.set(Some(spawn(async move {
                if defer {
                    boardstudio_web_runtime::platform::yield_for_paint().await;
                    #[cfg(target_arch = "wasm32")]
                    boardstudio_web_runtime::platform::sleep(250).await;
                }
                if let Ok(defs) = load_all_catalogue_definitions(rev).await {
                    loaded_rev.set(Some(rev));
                    let _ = catalogue.try_write().map(|mut slot| *slot = defs);
                }
            })));
        },
    ));
    MatrixTransformController {
        runtime: LayoutTransformRuntime(runtime),
        selected: selected_context,
        splay_affect,
        aggregate_pick_draft: use_signal(|| None),
        catalogue,
    }
}

impl MatrixTransformController {
    pub(super) fn parts(&self) -> Option<(String, TreeContext, MatrixTransformFields)> {
        let selected = self.selected.as_ref()?;
        let scope = self.runtime.0.scope().filter(|s| s == &selected.scope)?;
        let snapshot = self.runtime.0.model().accepted?;
        let matrix_id = match &selected.context {
            TreeContext::Matrix { matrix_id }
            | TreeContext::Row { matrix_id, .. }
            | TreeContext::Column { matrix_id, .. }
            | TreeContext::Key { matrix_id, .. } => matrix_id,
            _ => return None,
        };
        let matrix = matrix_by_id(&snapshot.document, matrix_id)?;
        let fields = transform_fields(
            &snapshot,
            &scope.board_id,
            &selected.context,
            matrix,
            &self.catalogue.read(),
        )?;
        Some((matrix_id.clone(), selected.context.clone(), fields))
    }

    pub fn projection(&self) -> Option<MatrixTransformProjection> {
        let (matrix_id, context, fields) = self.parts()?;
        let scope = self.selected.as_ref()?.scope.clone();
        Some(MatrixTransformProjection {
            owner: MatrixTransformInspectorOwner {
                scope,
                matrix_id,
                context,
            },
            fields,
        })
    }

    pub fn is_active(&self) -> bool {
        self.parts().is_some()
    }

    /// Field edits commit synchronously against the accepted snapshot, so the inspector stays
    /// editable while saving whenever the session is ready and no preview or drag is active.
    pub fn editable(&self) -> bool {
        nudge_session_is_ready(&self.runtime.0.model())
    }

    /// A canvas pick of the anchor key retargets the anchor, keeping the Follow subset. Core
    /// validates the target (same Layout, no cycle, not constraint-driven).
    pub fn pick_matrix_anchor(&self, matrix_id: String, row: u32, column: u32) -> bool {
        let ok = matches!(
            self.parts(),
            Some((_, _, MatrixTransformFields::Matrix { .. }))
        );
        let val = Value::AnchorKey {
            matrix_id,
            row,
            column,
        };
        ok && self.edit_reported(Field::MatrixAnchorPick, val)
    }

    /// A canvas multi-Pick of one aggregate part appends to the pending draft without writing.
    pub fn pick_aggregate_part(&self, matrix_id: String, row: u32, column: u32) -> bool {
        let Some(proj) = self.projection() else {
            return false;
        };
        let MatrixTransformFields::Matrix {
            anchor: Some(a), ..
        } = &proj.fields
        else {
            return false;
        };
        if a.aggregate.is_none() {
            return false;
        }
        let part = AnchorPart {
            matrix_id,
            row,
            column,
        };
        let mut draft = self.aggregate_pick_draft;
        let mut parts = draft
            .read()
            .clone()
            .filter(|(o, _)| *o == proj.owner)
            .map(|(_, p)| p)
            .unwrap_or_default();
        if !parts.contains(&part) {
            parts.push(part);
        }
        draft.set(Some((proj.owner, parts)));
        true
    }

    pub fn clear_aggregate_pick(&self) {
        let mut draft = self.aggregate_pick_draft;
        draft.set(None);
    }

    /// A canvas pick of the splay origin; with Ctrl held it swings the keys instead of holding them.
    pub fn pick_splay_origin(&self, point: Vec2, swing: bool) -> bool {
        let f = if swing {
            Field::SplayOriginSwingPoint
        } else {
            Field::SplayOriginPoint
        };
        let ok = matches!(
            self.parts(),
            Some((_, _, MatrixTransformFields::Column { .. }))
        );
        ok && point.x.is_finite()
            && point.y.is_finite()
            && self.edit_reported(f, Value::Point(point))
    }

    fn edit_reported(&self, field: Field, value: Value) -> bool {
        self.edit(field, value)
            .map_err(|msg| self.runtime.0.report(msg))
            .is_ok()
    }

    fn departure_plan(
        &self,
        action: DepartureAction,
    ) -> Option<(Field, Value, &'static str, Option<String>)> {
        use DepartureAction as A;
        use MatrixTransformFields as F;
        let z = Vec2::default();
        Some(match (self.parts()?.2, action) {
            (F::Row { .. }, A::Reset) => (
                Field::RowOffsetReset,
                Value::Offset(z),
                "Reset offsets",
                None,
            ),
            (F::Column { .. }, A::Reset) => (
                Field::ColumnOffsetReset,
                Value::Offset(z),
                "Reset offsets",
                None,
            ),
            (F::Column { convert, .. }, A::Convert) => (
                Field::ColumnOffsetConvert,
                Value::Number(0.0),
                "Convert to stagger",
                convert.err(),
            ),
            (F::Key { .. }, A::Reset) => (
                Field::KeyTransformReset,
                Value::CellTransform {
                    offset: z,
                    rotation: 0.0,
                },
                "Reset local transform",
                None,
            ),
            _ => return None,
        })
    }

    pub fn departure_control(&self, action: DepartureAction) -> Option<DepartureControl> {
        let (_, _, label, blocked) = self.departure_plan(action)?;
        Some(DepartureControl {
            label,
            disabled: !self.editable() || blocked.is_some(),
            reason: blocked,
        })
    }

    pub fn run_departure(&self, action: DepartureAction) -> Option<Result<(), String>> {
        let (field, value, _, blocked) = self.departure_plan(action)?;
        (blocked.is_none() && self.editable()).then(|| self.edit(field, value))
    }

    /// Commit one field edit synchronously; the error is the reason it did not land.
    pub fn edit(&self, field: Field, value: Value) -> Result<(), String> {
        let runtime = &self.runtime.0;
        let model = runtime.model();
        if !nudge_session_is_ready(&model) {
            return Err("The matrix transform is not ready to edit. Wait for the current operation to finish, then retry.".into());
        }
        let (matrix_id, context, _) = self.parts().ok_or("The selection is no longer editable.")?;
        let board_id = runtime.scope().map(|s| s.board_id).unwrap_or_default();
        let snapshot = model.accepted.as_ref().ok_or("No accepted keyboard.")?;
        let focused = match &context {
            TreeContext::Key { row, column, .. } => Some((*row, *column)),
            _ => None,
        };
        let cells = selected_matrix_cells(snapshot, &matrix_id, &model.selected_part_ids, focused);
        let affect = (self.splay_affect)();
        let cat = self.catalogue.read().clone();
        let resolver = match (field, &value, &context) {
            (Field::DeleteSelection, _, TreeContext::Key { .. }) => resolver(move |_| {
                let op = EditOperation::RemoveMatrixCells {
                    matrix_id: matrix_id.clone(),
                    cells: cells.clone(),
                };
                Resolution::submit(vec![matrix_id.clone()], op)
            }),
            (Field::KeyOmit, Value::Bool(omit), TreeContext::Key { row, column, .. }) => {
                key_half_exception_at_resolver(matrix_id, *row, *column, *omit)
            }
            _ => edit_resolver(EditSpec {
                matrix_id,
                board_id,
                context,
                cells,
                field,
                value,
                affect,
                catalogue: cat,
            }),
        };
        runtime
            .commit("layout-matrix-transform", resolver)
            .map(|_| ())
    }
}

fn resolver(f: impl Fn(&AcceptedSnapshot) -> Resolution + 'static) -> EditResolver {
    EditResolver::new("layout-matrix-transform", f)
}

struct EditSpec {
    matrix_id: String,
    board_id: String,
    context: TreeContext,
    cells: Vec<(u32, u32)>,
    field: Field,
    value: Value,
    affect: MatrixSplayAffect,
    catalogue: Vec<PartDefinition>,
}

/// Resolve one field edit against the accepted document when the edit runs.
fn edit_resolver(spec: EditSpec) -> EditResolver {
    let EditSpec {
        matrix_id,
        board_id,
        context,
        cells,
        field,
        value,
        affect,
        catalogue,
    } = spec;
    resolver(move |accepted| {
        let doc = &accepted.document;
        let Some(matrix) = matrix_by_id(doc, &matrix_id) else {
            return Resolution::Retire("The selected matrix no longer exists.".into());
        };
        if let (Field::KeyEnabled, Value::Bool(en), TreeContext::Key { .. }) =
            (field, &value, &context)
        {
            if scene_by_id(&accepted.scene.matrix_scenes, &matrix_id).is_none()
                || cells
                    .iter()
                    .any(|&(r, c)| r >= matrix.rows || c >= matrix.columns)
            {
                return Resolution::Retire("A selected key no longer exists.".into());
            }
            return match set_cells_enabled(matrix, &cells, *en) {
                EditOperation::SetMatrix { matrix: n, .. } if n == *matrix => Resolution::Unchanged,
                op => Resolution::submit(vec![matrix.id.clone()], op),
            };
        }
        if let (Field::KeyAddAnchoredMatrix, TreeContext::Key { row, column, .. }) =
            (field, &context)
        {
            if *row >= matrix.rows || *column >= matrix.columns {
                return Resolution::Retire("The selected key no longer exists.".into());
            }
            let id = next_matrix_id(
                &doc.matrices,
                &doc.definitions,
                &doc.parts,
                "anchored",
                reversible_layout(doc),
            );
            let anchor = MatrixAnchor {
                matrix_id: matrix_id.clone(),
                row: *row,
                column: *column,
                follow: Follow::default(),
                aggregate: None,
            };
            let op = EditOperation::AddAnchoredMatrix {
                id: id.clone(),
                anchor,
            };
            return Resolution::submit(vec![matrix_id.clone(), id], op);
        }
        let Some(fields) = transform_fields(accepted, &board_id, &context, matrix, &[]) else {
            return Resolution::Retire("The selected row, column or key no longer exists.".into());
        };
        let op = match build_operation(matrix, &fields, field, value.clone(), affect.clone()) {
            Ok(op) => op,
            Err(msg) => return Resolution::Retire(msg),
        };
        let wanted: Vec<&str> = match &value {
            Value::Text(id) if field == Field::KeyAssembly => vec![id.as_str()],
            Value::Attached(list) if field == Field::KeyAttached => {
                list.iter().map(|(_, id)| id.as_str()).collect()
            }
            _ => Vec::new(),
        };
        // An assembly or attachment the document lacks arrives with its catalogue definition.
        let missing = missing_definitions(doc, &catalogue, &wanted);
        if wanted
            .iter()
            .any(|id| !doc.definitions.iter().chain(&missing).any(|d| d.id == *id))
        {
            return Resolution::Retire("The component catalogue is not ready yet. Try this change again when it finishes loading.".into());
        }
        let op = match op {
            EditOperation::SetMatrix { matrix, .. } if !missing.is_empty() => {
                EditOperation::SetMatrix {
                    matrix,
                    definitions: Some(missing),
                }
            }
            other => other,
        };
        Resolution::submit(vec![matrix.id.clone()], op)
    })
}

/// The field projection of the selected matrix, row, column or key.
pub(super) fn transform_fields(
    snapshot: &AcceptedSnapshot,
    board_id: &str,
    context: &TreeContext,
    matrix: &Matrix,
    catalogue: &[PartDefinition],
) -> Option<MatrixTransformFields> {
    let (z, doc) = (Vec2::default(), &snapshot.document);
    let scene = || scene_by_id(&snapshot.scene.matrix_scenes, &matrix.id);
    use MatrixTransformFields as F;
    Some(match context {
        TreeContext::Matrix { .. } => F::Matrix {
            origin: matrix.origin,
            rotation: matrix.rotation.unwrap_or(0.0),
            mirror: matrix.mirror,
            mirror_y_locked: matrix_is_linked(&doc.layouts, board_id, &matrix.id),
            rotation_followed: matrix.anchor.as_ref().is_none_or(|a| a.follow.rotation),
            anchor: matrix.anchor.clone(),
        },
        TreeContext::Row { row, .. } => {
            let r = matrix.row_layout.get(*row as usize);
            F::Row {
                row: *row,
                offset: r.map_or(z, |r| r.offset),
                shift: r.map_or(z, |r| r.shift),
                bend: r.map_or(0.0, |r| r.bend),
                padding: r.and_then(|r| r.padding),
                pitch: matrix.pitch.y,
            }
        }
        TreeContext::Column { column, .. } => {
            let b = scene()?.columns.iter().find(|b| b.column == *column)?;
            let r = matrix.column_layout.get(*column as usize);
            F::Column {
                column: *column,
                offset: r.map_or(z, |r| r.offset),
                stagger: r.map_or(0.0, |r| r.stagger),
                spread: r.and_then(|r| r.spread),
                pitch: matrix.pitch.x,
                splay_angle: b.splay_angle,
                rotation: b.rotation,
                splay_origin: b.splay_origin,
                custom_origin: b.custom_origin,
                convert: convert_offset_available(matrix, *column),
            }
        }
        TreeContext::Key { row, column, .. } => {
            let member = scene_cell_in(scene()?, *row, *column)
                .and_then(|c| c.member_id.clone())
                .or_else(|| {
                    key_half_exception_omitted(doc, &matrix.id, *row, *column).map(|e| e.mirror_id)
                });
            let cell = matrix
                .cells
                .iter()
                .find(|c| c.row == *row && c.column == *column);
            let def_id = cell
                .and_then(|c| c.definition_id.clone())
                .unwrap_or_else(|| matrix.definition_id.clone());
            let mut seen = HashSet::new();
            let component_choices: Vec<_> = doc
                .definitions
                .iter()
                .chain(catalogue)
                .filter(|d| seen.insert(d.id.clone()))
                .cloned()
                .collect();
            let assemblies = cell
                .map(|c| {
                    c.assemblies
                        .iter()
                        .map(|a| (a.id.clone(), a.definition_id.clone()))
                        .collect()
                })
                .unwrap_or_default();
            F::Key {
                row: *row,
                column: *column,
                enabled: cell.is_none_or(|c| c.enabled),
                choices: switch_choices(doc, catalogue, &def_id),
                definition_id: def_id,
                assemblies,
                component_choices,
                mirror_target: doc
                    .layouts
                    .iter()
                    .any(|l| l.matrix_ids.contains(&matrix.id) && l.mirror_link.is_some()),
                assemblies_local: cell.and_then(|c| c.assemblies_local).unwrap_or(false),
                offset: cell.and_then(|c| c.offset).unwrap_or(z),
                rotation: cell.and_then(|c| c.rotation).unwrap_or(0.0),
                shift: cell.and_then(|c| c.shift).unwrap_or(z),
                bend: cell.and_then(|c| c.bend).unwrap_or(0.0),
                half_exception: member.as_deref().and_then(|m| key_half_exception(doc, m)),
            }
        }
        _ => return None,
    })
}

pub(super) fn number(
    controller: &MatrixTransformController,
    field: Field,
    label: &'static str,
    unit: &'static str,
    value: f64,
    error: Signal<Option<String>>,
) -> Element {
    rsx! { TransformNumber { key: "{field:?}", controller: controller.clone(), field, label, unit, value, error } }
}

#[component]
fn TransformNumber(
    controller: MatrixTransformController,
    field: Field,
    label: &'static str,
    unit: &'static str,
    value: f64,
    mut error: Signal<Option<String>>,
) -> Element {
    let preview = try_use_context::<FieldPreview>();
    let source_slot = try_use_context::<FieldPreviewSourceSlot>();
    let shown = use_signal(Vec::<String>::new);
    let show = {
        let controller = controller.clone();
        move || {
            let mut shown = shown;
            let source = source_slot
                .as_ref()
                .and_then(FieldPreviewSourceSlot::current);
            let (Some(p), Some(s), Some((_, ctx, _))) = (preview, source, controller.parts())
            else {
                return;
            };
            if let Some(f) = field_preview(
                &s.document,
                &s.scene.matrix_scenes,
                &ctx,
                field,
                (controller.splay_affect)(),
            ) {
                shown.set(f.parts.clone());
                p.show(FieldPreviewState {
                    parts: f.parts,
                    hint: f.hint,
                });
            }
        }
    };
    let release = move || {
        if let Some(p) = preview {
            p.release(&shown.peek());
        }
    };
    use_drop(release);
    let displayed = format_numeric(value, 4).parse::<f64>().unwrap_or(value);
    rsx! {
        div { "data-transform-number": "true",
            onpointerenter: { let show = show.clone(); move |_| show() }, onpointerleave: move |_| release(),
            onfocusin: move |_| show(), onfocusout: move |_| release(),
            NumericField { label, unit, value: displayed, precision: 4, on_commit: move |next| error.set(controller.edit(field, Value::Number(next)).err()) }
        }
    }
}

fn action(
    controller: &MatrixTransformController,
    field: Field,
    label: &str,
    value: Value,
    mut error: Signal<Option<String>>,
) -> Element {
    let controller = controller.clone();
    rsx! { Button { button_type: "button", variant: ButtonVariant::Secondary, onclick: move |_| error.set(controller.edit(field, value.clone()).err()), "{label}" } }
}

fn toggle(
    controller: &MatrixTransformController,
    field: Field,
    label: &str,
    checked: bool,
    mut error: Signal<Option<String>>,
) -> Element {
    let controller = controller.clone();
    rsx! { ToggleField { key: "{field:?}", label: label.to_owned(), checked, on_commit: move |next| error.set(controller.edit(field, Value::Bool(next)).err()) } }
}

#[component]
pub fn SelectionDeleteControl(controller: MatrixTransformController) -> Element {
    let error = use_signal(|| None::<String>);
    let Some((_, _, fields)) = controller.parts() else {
        return rsx! {};
    };
    let label = match fields {
        MatrixTransformFields::Matrix { .. } => "Delete matrix",
        MatrixTransformFields::Row { .. } => "Delete row",
        MatrixTransformFields::Column { .. } => "Delete column",
        MatrixTransformFields::Key { .. } => "Delete selected keys",
    };
    rsx! { div { onpointerdown: move |e| e.stop_propagation(), onkeydown: move |e| e.stop_propagation(), {action(&controller, Field::DeleteSelection, label, Value::Bool(true), error)} } }
}

#[component]
pub fn MatrixTransformInspector(
    controller: MatrixTransformController,
    on_pick_splay_origin: EventHandler<()>,
    on_pick_anchor: EventHandler<()>,
    anchor_pick_pending: bool,
    on_cancel_anchor_pick: EventHandler<()>,
    on_navigate_anchor_part: EventHandler<TreeContext>,
    #[props(default)] key_size_slot: Option<Element>,
    #[props(default)] relations_slot: Option<Element>,
) -> Element {
    if let Some(store) = boardstudio_web_ui_model::try_use_app_store() {
        let _ = store.scope.read();
        let _ = store.document.read();
        let _ = store.scene.read();
    }
    let mut error = use_signal(|| None::<String>);
    let Some(projection) = controller.projection() else {
        return rsx! {};
    };
    let mm = |field, label, value| number(&controller, field, label, "mm", value, error);
    let deg = |field, label, value| number(&controller, field, label, "°", value, error);
    let act = |field, label: &str, value| action(&controller, field, label, value, error);
    use MatrixTransformFields as F;
    let content = match &projection.fields {
        F::Matrix {
            origin,
            rotation,
            mirror,
            mirror_y_locked,
            anchor,
            ..
        } => {
            let mut options = vec![(None, "None".to_owned()), (Some(Mirror::X), "X".to_owned())];
            if !mirror_y_locked || *mirror == Some(Mirror::Y) {
                options.push((Some(Mirror::Y), "Y".to_owned()));
            }
            let edit = controller.clone();
            rsx! {
                PanelSection { title: "Transform".to_owned(),
                    div { class: "od-field-row",
                        {mm(Field::OriginX, "Origin X", origin.x)}
                        {mm(Field::OriginY, "Origin Y", origin.y)}
                    }
                    div { class: "od-field-row",
                        {deg(Field::MatrixRotation, "Rotation", *rotation)}
                        SelectField::<Option<Mirror>> { label: "Mirror", value: *mirror, options, on_commit: move |n| error.set(edit.edit(Field::MatrixMirror, Value::Mirror(n)).err()) }
                    }
                }
                {anchor_controls(
                    &controller,
                    &projection.owner,
                    anchor.as_ref(),
                    error,
                    AnchorPick {
                        pending: anchor_pick_pending,
                        on_pick: on_pick_anchor,
                        on_cancel: on_cancel_anchor_pick,
                        on_navigate: on_navigate_anchor_part,
                    },
                )}
                {relations_slot}
                {key_size_slot}
            }
        }
        F::Row {
            offset,
            shift,
            bend,
            padding,
            pitch,
            ..
        } => {
            rsx! {
                PanelSection { title: "Row layout".to_owned(),
                    div { class: "od-field-row",
                        {mm(Field::RowShiftX, "Shift X", shift.x)}
                        {mm(Field::RowShiftY, "Shift Y", shift.y)}
                    }
                    div { class: "od-field-row",
                        {deg(Field::RowBend, "Bend", *bend)}
                        {mm(Field::RowPadding, "Padding", padding.unwrap_or(*pitch))}
                    }
                }
                {key_size_slot}
                {relations_slot}
                PanelAccordion { title: "Offsets & actions".to_owned(), default_open: false,
                    div { class: "od-field-row",
                        {mm(Field::RowOffsetX, "Offset X", offset.x)}
                        {mm(Field::RowOffsetY, "Offset Y", offset.y)}
                    }
                    div { class: "flex flex-wrap gap-2",
                        {act(Field::RowOffsetReset, "Reset offsets", Value::Offset(Vec2::default()))}
                        SelectionDeleteControl { controller: controller.clone() }
                    }
                }
            }
        }
        F::Column {
            offset,
            stagger,
            spread,
            pitch,
            splay_angle,
            rotation,
            splay_origin,
            custom_origin,
            convert,
            ..
        } => {
            let (mut affect, edit) = (controller.splay_affect, controller.clone());
            rsx! {
                PanelSection { title: "Stagger & spread".to_owned(),
                    div { class: "od-field-row",
                        {mm(Field::ColumnStagger, "Stagger", *stagger)}
                        {deg(Field::ColumnSplay, "Splay", column_angle(*splay_angle, *rotation, &affect()))}
                    }
                    {mm(Field::ColumnSpread, "Spread", spread.unwrap_or(*pitch))}
                    SubSection { title: "Splay affects".to_owned(),
                        ChoiceRow::<MatrixSplayAffect> {
                            aria_label: "Splay affects".to_owned(),
                            value: affect(),
                            options: vec![
                                (MatrixSplayAffect::Column, "This column".to_owned()),
                                (MatrixSplayAffect::Following, "Following".to_owned()),
                            ],
                            on_select: move |v| affect.set(v),
                        }
                    }
                }
                {key_size_slot}
                {relations_slot}
                PanelAccordion { title: "Offsets & splay origin".to_owned(), default_open: false,
                    div { class: "od-field-row",
                        {mm(Field::ColumnOffsetX, "Offset X", offset.x)}
                        {mm(Field::ColumnOffsetY, "Offset Y", offset.y)}
                    }
                    ToggleField { label: "Custom splay origin", checked: *custom_origin, on_commit: move |n| error.set(edit.edit(Field::SplayOriginMode, Value::OriginMode(n)).err()) }
                    if *custom_origin {
                        div { class: "od-field-row",
                            {mm(Field::SplayOriginX, "Origin X", splay_origin.x)}
                            {mm(Field::SplayOriginY, "Origin Y", splay_origin.y)}
                        }
                        Button { variant: ButtonVariant::Secondary, class: "justify-self-start", onclick: move |_| on_pick_splay_origin.call(()), "Pick origin" }
                    }
                    div { class: "flex flex-wrap gap-2 pt-1",
                        {act(Field::ColumnOffsetReset, "Reset offsets", Value::Offset(Vec2::default()))}
                        if convert.is_ok() { {act(Field::ColumnOffsetConvert, "Convert to stagger", Value::Number(0.0))} }
                        SelectionDeleteControl { controller: controller.clone() }
                    }
                }
            }
        }
        F::Key {
            enabled,
            definition_id,
            choices,
            offset,
            rotation,
            shift,
            bend,
            half_exception,
            mirror_target,
            assemblies_local,
            assemblies,
            component_choices,
            ..
        } => {
            let edit = controller.clone();
            rsx! {
                PanelSection { title: "Position & rotation".to_owned(),
                    div { class: "od-field-row",
                        {mm(Field::KeyOffsetX, "Local X", offset.x)}
                        {mm(Field::KeyOffsetY, "Local Y", offset.y)}
                    }
                    {deg(Field::KeyRotation, "Rotation", *rotation)}
                    {toggle(&controller, Field::KeyEnabled, "Enabled", *enabled, error)}
                }
                {key_size_slot}
                {relations_slot}
                PanelAccordion { title: "Shift, bend & assembly".to_owned(), default_open: false,
                    if let Some(ex) = half_exception { {toggle(&controller, Field::KeyOmit, "Omit mirrored key", ex.omitted, error)} }
                    div { class: "od-field-row",
                        {mm(Field::KeyShiftX, "Shift X", shift.x)}
                        {mm(Field::KeyShiftY, "Shift Y", shift.y)}
                    }
                    {deg(Field::KeyBend, "Bend", *bend)}
                    SelectField::<String> { label: "Key assembly", value: definition_id.clone(), options: choices.clone(), on_commit: move |n| error.set(edit.edit(Field::KeyAssembly, Value::Text(n)).err()) }
                    if *mirror_target && *assemblies_local { {act(Field::KeyAssembliesLocal, "Use mirrored components", Value::Bool(false))} }
                    for (index, (id, def)) in assemblies.iter().enumerate() {
                        div { key: "{id}", class: "grid gap-1.5",
                            SelectField::<String> {
                                label: format!("Replace {id}"), value: def.to_owned(),
                                options: attachment_component_choices(component_choices, def),
                                on_commit: { let (c, mut next) = (controller.clone(), assemblies.to_vec()); move |v| { next[index].1 = v; error.set(c.edit(Field::KeyAttached, Value::Attached(next.clone())).err()); } },
                            }
                            Button { variant: ButtonVariant::Secondary, class: "justify-self-start", onclick: { let (c, mut rem) = (controller.clone(), assemblies.to_vec()); rem.remove(index); move |_| error.set(c.edit(Field::KeyAttached, Value::Attached(rem.clone())).err()) }, "Remove {id}" }
                        }
                    }
                    div { class: "flex flex-wrap gap-2 pt-1",
                        {act(Field::KeyTransformReset, "Reset local transform", Value::CellTransform { offset: Vec2::default(), rotation: 0.0 })}
                        {act(Field::KeyAddAnchoredMatrix, "Add anchored matrix", Value::Text(String::new()))}
                        SelectionDeleteControl { controller: controller.clone() }
                    }
                }
            }
        }
    };
    rsx! {
        div { class: "grid min-w-0", aria_label: "Matrix transform properties", onkeydown: super::stop_space_pan,
            {content}
            if let Some(message) = error() { p { role: "alert", class: "od-hint text-destructive!", "{message}" } }
        }
    }
}

struct AnchorPick {
    pending: bool,
    on_pick: EventHandler<()>,
    on_cancel: EventHandler<()>,
    on_navigate: EventHandler<TreeContext>,
}

fn anchor_controls(
    controller: &MatrixTransformController,
    owner: &MatrixTransformInspectorOwner,
    anchor: Option<&MatrixAnchor>,
    mut error: Signal<Option<String>>,
    pick: AnchorPick,
) -> Element {
    let AnchorPick {
        pending,
        on_pick,
        on_cancel,
        on_navigate,
    } = pick;
    let aggregate = anchor.and_then(|a| a.aggregate.as_ref());
    let mut picked = (controller.aggregate_pick_draft)()
        .filter(|(o, _)| o == owner)
        .map_or_else(Vec::new, |(_, p)| p);
    picked.retain(|p| aggregate.is_none_or(|a| !a.parts.contains(p)));
    // A refused detach names the linked partner; the next press confirms it.
    let partner = error().and_then(|msg| {
        let prefix = format!(
            "Detaching {} would move its linked partner ",
            owner.matrix_id
        );
        let (p, tail) = msg.split_once(&prefix)?.1.split_once(';')?;
        let need = format!("make {p} Local to keep its pose and confirm the detach");
        (tail.trim_start() == need).then(|| p.to_owned())
    });
    let anchor_summary = if let Some(anchor) = anchor {
        if let Some(aggregate) = aggregate {
            format!("Aggregate ({} parts)", aggregate.parts.len())
        } else {
            format!(
                "{} · R{} C{}",
                anchor.matrix_id,
                anchor.row + 1,
                anchor.column + 1
            )
        }
    } else {
        "Board origin".to_owned()
    };
    let action_label = if pending {
        "Cancel pick"
    } else if aggregate.is_some() {
        "Pick parts"
    } else {
        "Pick anchor"
    };
    let linked = controller
        .runtime
        .0
        .scope()
        .zip(controller.runtime.0.model().accepted)
        .and_then(|(scope, snapshot)| {
            let active = snapshot.document.layouts.iter().find(|layout| {
                layout.board_id == scope.board_id && layout.matrix_ids.contains(&owner.matrix_id)
            })?;
            let partner = partner_layout(&snapshot.document.layouts, active)?;
            let carrier = if active.mirror_link.is_some() {
                active.id.clone()
            } else {
                partner.id.clone()
            };
            Some((scope.board_id, carrier, partner.name.clone()))
        });
    rsx! {
        PanelSection { title: "Relations".to_owned(),
            RelationCard {
                RelationLine {
                    label: "Anchor".to_owned(),
                    value: anchor_summary,
                    action_label: action_label,
                    on_action: EventHandler::new({
                        let c = controller.clone();
                        move |()| {
                            if pending {
                                c.clear_aggregate_pick();
                                on_cancel.call(());
                            } else {
                                on_pick.call(());
                            }
                        }
                    }),
                }
                if let Some((board_id, link_id, partner_name)) = linked {
                    RelationLine {
                        label: "Mirror link".to_owned(),
                        value: format!("Linked to {partner_name}"),
                        action_label: "Unlink".to_owned(),
                        on_action: EventHandler::new({
                            let runtime = controller.runtime.0.clone();
                            move |()| {
                                let (board_id, link_id) = (board_id.clone(), link_id.clone());
                                error.set(
                                    runtime
                                        .commit(
                                            "layout-matrix-unlink",
                                            EditResolver::new(
                                                "layout-matrix-unlink",
                                                move |accepted: &AcceptedSnapshot| {
                                                    let Some(mut layout) = accepted
                                                        .document
                                                        .layouts
                                                        .iter()
                                                        .find(|l| {
                                                            l.id == link_id
                                                                && l.board_id == board_id
                                                        })
                                                        .cloned()
                                                    else {
                                                        return Resolution::Retire(
                                                            "The selected layout no longer exists."
                                                                .into(),
                                                        );
                                                    };
                                                    layout.mirror_link = None;
                                                    Resolution::submit(
                                                        vec![link_id.clone()],
                                                        EditOperation::SetLayout { layout },
                                                    )
                                                },
                                            ),
                                        )
                                        .err(),
                                );
                            }
                        }),
                    }
                }
            }
            if let Some(anchor) = anchor {
                if let Some(aggregate) = aggregate {
                    SelectField::<AggregateMethod> {
                        label: "Method", value: aggregate.method,
                        options: vec![(AggregateMethod::Average, "Average".to_owned()), (AggregateMethod::Intersect, "Intersection".to_owned())],
                        on_commit: { let c = controller.clone(); move |n| error.set(c.edit(Field::MatrixAnchorMethod, Value::AnchorMethod(n)).err()) },
                    }
                    for (index, part) in aggregate.parts.iter().enumerate() {
                        div { key: "{part.matrix_id}-{part.row}-{part.column}", class: "flex flex-wrap items-center gap-1.5",
                            Button { variant: ButtonVariant::Secondary,
                                onclick: { let tree = TreeContext::Key { matrix_id: part.matrix_id.clone(), row: part.row, column: part.column }; move |_| on_navigate.call(tree.clone()) },
                                "{part.matrix_id} · R{part.row + 1} C{part.column + 1}"
                            }
                            Button { variant: ButtonVariant::Secondary, disabled: aggregate.parts.len() <= 1,
                                onclick: { let (c, mut rem) = (controller.clone(), aggregate.parts.clone()); rem.remove(index); move |_| error.set(c.edit(Field::MatrixAnchorParts, Value::AnchorParts(rem.clone())).err()) },
                                "Remove"
                            }
                        }
                    }
                    if pending && !picked.is_empty() {
                        Button { variant: ButtonVariant::Secondary,
                            onclick: { let (c, mut next) = (controller.clone(), aggregate.parts.clone()); next.extend(picked.clone()); move |_| { error.set(c.edit(Field::MatrixAnchorParts, Value::AnchorParts(next.clone())).err()); c.clear_aggregate_pick(); on_cancel.call(()); } },
                            "Add {picked.len()} picked parts"
                        }
                    }
                }
                SubSection { title: "Follow".to_owned(),
                    div { class: "flex flex-wrap gap-3",
                        {toggle(controller, Field::MatrixFollowX, "X", anchor.follow.x, error)}
                        {toggle(controller, Field::MatrixFollowY, "Y", anchor.follow.y, error)}
                        {toggle(controller, Field::MatrixFollowRotation, "Rotation", anchor.follow.rotation, error)}
                    }
                }
                if let Some(partner) = partner { {action(controller, Field::MatrixDetachConfirm, "Confirm detach", Value::Text(partner), error)} }
                else { {action(controller, Field::MatrixDetach, "Detach", Value::Bool(true), error)} }
            }
        }
    }
}
