//! The matrix, row, column and key transform inspector: every field edit builds one
//! `EditOperation` against the accepted matrix and commits it synchronously.

mod anchor;
mod controls;
mod resolve;
mod sections;

pub use super::workspace_state::MatrixTransformInspectorOwner;
use super::{ScopedTreeContext, TreeContext, layout_rail::LayoutTransformRuntime};
use crate::matrix_relations::DepartureAction;
use crate::matrix_transform_operation::{
    MatrixTransformField as Field, MatrixTransformFields, MatrixTransformValue as Value,
    key_half_exception_at_resolver,
};
use boardstudio_application::{AcceptedSnapshot, Resolution};
use boardstudio_model::model::{
    AnchorPart, EditOperation, MatrixSplayAffect, PartDefinition, Vec2,
};
use boardstudio_web_catalogue::bundled::{load_all_catalogue_definitions, reversible_layout};
use boardstudio_web_layout_core::layout_delete::selected_matrix_cells;
use boardstudio_web_layout_core::{matrix_by_id, rail_drag::nudge_session_is_ready};
pub use controls::SelectionDeleteControl;
use dioxus::prelude::*;
use resolve::{EditSpec, edit_resolver, transform_fields};
pub use sections::MatrixTransformInspector;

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
    pub(super) resolved_document: Option<
        Memo<Option<boardstudio_web_ui_model::PtrArc<boardstudio_model::model::ProjectDoc>>>,
    >,
}

fn selected_matrix_id(selected: &ScopedTreeContext) -> Option<&str> {
    match &selected.context {
        TreeContext::Matrix { matrix_id }
        | TreeContext::Row { matrix_id, .. }
        | TreeContext::Column { matrix_id, .. }
        | TreeContext::Key { matrix_id, .. } => Some(matrix_id),
        _ => None,
    }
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
        let _ = store.resolved_document.read();
    }
    let rev = runtime
        .model()
        .accepted
        .as_ref()
        .map(|s| reversible_layout(&s.document));
    let selected_context = selected.read().clone();
    let has_matrix_selection = selected_context
        .as_ref()
        .and_then(selected_matrix_id)
        .is_some();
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
        resolved_document: store.map(|s| s.resolved_document),
    }
}

impl MatrixTransformController {
    pub(super) fn resolved_document(
        &self,
        snapshot: &boardstudio_application::AcceptedSnapshot,
    ) -> std::sync::Arc<boardstudio_model::model::ProjectDoc> {
        if let Some(memo) = self.resolved_document
            && let Some(doc) = memo.peek().as_ref()
            && doc.0.id == snapshot.document.id
            && doc.0.revision == snapshot.document.revision
        {
            return doc.0.clone();
        }
        boardstudio_application::resolved_document_arc(&snapshot.document)
    }

    pub(super) fn parts(&self) -> Option<(String, TreeContext, MatrixTransformFields)> {
        let selected = self.selected.as_ref()?;
        let scope = self.runtime.0.scope().filter(|s| s == &selected.scope)?;
        let snapshot = self.runtime.0.model().accepted?;
        let matrix_id = selected_matrix_id(selected)?;
        let resolved = self.resolved_document(&snapshot);
        let matrix = matrix_by_id(&resolved, matrix_id)?;
        let fields = transform_fields(
            &resolved,
            &snapshot.scene.matrix_scenes,
            &scope.board_id,
            &selected.context,
            matrix,
            &self.catalogue.read(),
        )?;
        Some((matrix_id.to_owned(), selected.context.clone(), fields))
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
        let resolver: Box<dyn FnOnce(&AcceptedSnapshot) -> Resolution> = match (
            field, &value, &context,
        ) {
            (Field::DeleteSelection, _, TreeContext::Key { .. }) => Box::new(move |accepted| {
                if boardstudio_model::mirrored_half::derived_matrix(&accepted.document, &matrix_id)
                    .is_some()
                {
                    return Resolution::Retire(
                        "This matrix follows its linked source half. Edit the source half or unlink the pair."
                            .into(),
                    );
                }
                let op = EditOperation::RemoveMatrixCells {
                    matrix_id: matrix_id.clone(),
                    cells: cells.clone(),
                };
                Resolution::submit(vec![matrix_id.clone()], op)
            }),
            (Field::KeyOmit, Value::Bool(omit), TreeContext::Key { row, column, .. }) => Box::new(
                key_half_exception_at_resolver(matrix_id, *row, *column, *omit),
            ),
            _ => Box::new(edit_resolver(EditSpec {
                matrix_id,
                board_id,
                context,
                cells,
                field,
                value,
                affect,
                catalogue: cat,
            })),
        };
        runtime
            .commit("layout-matrix-transform", resolver)
            .map(|_| ())
    }
}
