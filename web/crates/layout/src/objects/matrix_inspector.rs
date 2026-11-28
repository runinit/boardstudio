//! The selected matrix's name, size, pitch, switch, diode and spacing fields, each committed
//! synchronously as one `SetMatrix` / `SetLayout` edit.
use super::layout_rail::LayoutTransformRuntime;
use super::matrix_preset::{
    MatrixPreset, SwitchOrientation, apply_preset, duplicate_variant, matrix_preset, switch_choices,
};
use super::{ScopedTreeContext, TreeContext};
use boardstudio_application::{AcceptedSnapshot, EditResolver, Resolution};
use boardstudio_model::model::{DiodeDirection, EditOperation, Matrix, PartDefinition, Vec2};
use boardstudio_web_layout_core::matrix_preset_logic::resize;
use boardstudio_web_layout_core::rail_drag::nudge_session_is_ready;
use boardstudio_web_ui_shared::inspector_fields::{NumericField, SelectField, TextCommitField};
use boardstudio_web_ui_shared::inspector_primitives::{
    ChoiceRow, DisclosureCard, RelationCard, RelationLine, SectionHeading,
};
use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};
use dioxus::prelude::*;

#[derive(Clone, PartialEq)]
pub struct MatrixInspectorHandle {
    pub runtime: LayoutTransformRuntime,
    pub selected: Option<ScopedTreeContext>,
    /// The selection signal, cleared once the selected matrix is deleted.
    pub selection: Signal<Option<ScopedTreeContext>>,
}

pub fn use_matrix_inspector(
    runtime: std::rc::Rc<crate::runtime::Runtime>,
    selected: Signal<Option<ScopedTreeContext>>,
) -> MatrixInspectorHandle {
    MatrixInspectorHandle {
        runtime: LayoutTransformRuntime(runtime),
        selected: selected.read().clone(),
        selection: selected,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Field {
    Rows,
    Columns,
    PitchX,
    PitchY,
    EdgeGapX,
    EdgeGapY,
}

impl MatrixInspectorHandle {
    fn matrix_id(&self) -> Option<String> {
        let selected = self.selected.as_ref()?;
        let TreeContext::Matrix { matrix_id } = &selected.context else {
            return None;
        };
        (self.runtime.0.scope().as_ref() == Some(&selected.scope)).then(|| matrix_id.clone())
    }

    pub(super) fn selected_matrix_id(&self) -> Option<String> {
        self.matrix_id()
    }

    /// Add one row (`rows`) or column to the named matrix, as the Objects panel's add actions do.
    pub(super) fn grow(&self, matrix_id: &str, rows: bool) -> Result<(), String> {
        let id = matrix_id.to_owned();
        self.commit_on(id, "layout-matrix-inspector", move |_, matrix| {
            let next = if rows {
                resize(matrix, matrix.rows.saturating_add(1), matrix.columns)?
            } else {
                resize(matrix, matrix.rows, matrix.columns.saturating_add(1))?
            };
            Ok(EditOperation::SetMatrix {
                matrix: next,
                definitions: None,
            })
        })
    }

    pub fn is_active(&self) -> bool {
        self.matrix_id().is_some_and(|id| {
            self.runtime.0.model().accepted.is_some_and(|snapshot| {
                snapshot
                    .document
                    .matrices
                    .iter()
                    .any(|matrix| matrix.id == id)
            })
        })
    }

    /// Commit one edit built from the matrix accepted when it runs.
    fn commit(
        &self,
        label: &str,
        build: impl Fn(&AcceptedSnapshot, &Matrix) -> Result<EditOperation, String> + 'static,
    ) -> Result<(), String> {
        let id = self
            .matrix_id()
            .ok_or("The selection is no longer a matrix.")?;
        self.commit_on(id, label, build)
    }

    fn commit_on(
        &self,
        id: String,
        label: &str,
        build: impl Fn(&AcceptedSnapshot, &Matrix) -> Result<EditOperation, String> + 'static,
    ) -> Result<(), String> {
        let runtime = &self.runtime.0;
        if !nudge_session_is_ready(&runtime.model()) {
            return Err("The matrix is not ready to edit. Wait for the current operation to finish, then retry.".into());
        }
        let resolver = EditResolver::new(
            "layout-matrix-inspector",
            move |accepted: &AcceptedSnapshot| {
                let Some(matrix) = accepted
                    .document
                    .matrices
                    .iter()
                    .find(|matrix| matrix.id == id)
                else {
                    return Resolution::Retire("The selected matrix no longer exists.".into());
                };
                match build(accepted, matrix) {
                    Ok(operation) => Resolution::submit(vec![matrix.id.clone()], operation),
                    Err(message) => Resolution::Retire(message),
                }
            },
        );
        runtime.commit(label, resolver).map(|_| ())
    }

    fn edit(&self, field: Field, value: f64) -> Result<(), String> {
        self.commit("layout-matrix-inspector", move |_, matrix| {
            let mut next = matrix.clone();
            let gap = |matrix: &Matrix| matrix.edge_gap.unwrap_or(Vec2 { x: 1.0, y: 1.0 });
            match field {
                Field::Rows | Field::Columns => {
                    let count = value as u32;
                    if value.fract() != 0.0 || count == 0 {
                        return Err("Matrix dimensions must be positive whole numbers.".into());
                    }
                    next = if field == Field::Rows {
                        resize(matrix, count, matrix.columns)?
                    } else {
                        resize(matrix, matrix.rows, count)?
                    };
                }
                Field::PitchX | Field::PitchY if value > 0.0 => {
                    if field == Field::PitchX {
                        next.pitch.x = value
                    } else {
                        next.pitch.y = value
                    }
                }
                Field::EdgeGapX | Field::EdgeGapY if value >= 0.0 => {
                    let mut edge = gap(matrix);
                    if field == Field::EdgeGapX {
                        edge.x = value
                    } else {
                        edge.y = value
                    }
                    next.edge_gap = Some(edge);
                }
                _ => return Err("The matrix field value is invalid.".into()),
            }
            Ok(EditOperation::SetMatrix {
                matrix: next,
                definitions: None,
            })
        })
    }
}

#[component]
pub fn MatrixInspector(
    matrix: MatrixInspectorHandle,
    #[props(default)] transform_slot: Option<Element>,
    #[props(default)] key_size_slot: Option<Element>,
) -> Element {
    if let Some(store) = boardstudio_web_ui_model::try_use_app_store() {
        let _ = store.scope.read();
        let _ = store.document.read();
    }
    let mut error = use_signal(|| None::<String>);
    let mut busy = use_signal(|| false);
    let mut templates = use_signal(Vec::<PartDefinition>::new);
    let (preset, orientation) = matrix
        .runtime
        .0
        .model()
        .accepted
        .as_ref()
        .zip(matrix.matrix_id())
        .and_then(|(snapshot, id)| {
            snapshot
                .document
                .matrices
                .iter()
                .find(|matrix| matrix.id == id)
        })
        .map_or((None, None), matrix_preset);
    let mut preset_draft = use_signal(|| preset.unwrap_or(MatrixPreset::MxSolder));
    let mut orientation_draft = use_signal(|| orientation.unwrap_or(SwitchOrientation::South));
    use_hook(move || {
        spawn(async move {
            if let Ok(definitions) = crate::presentation::parts::load_matrix_templates(false).await
            {
                let _ = templates.try_write().map(|mut slot| *slot = definitions);
            }
        });
    });
    let (Some(matrix_id), Some(snapshot)) = (matrix.matrix_id(), matrix.runtime.0.model().accepted)
    else {
        return rsx! {};
    };
    let Some(active_matrix) = snapshot
        .document
        .matrices
        .iter()
        .find(|item| item.id == matrix_id)
        .cloned()
    else {
        return rsx! {};
    };
    let scope = matrix.runtime.0.scope();
    let layout = snapshot
        .document
        .layouts
        .iter()
        .find(|layout| {
            scope
                .as_ref()
                .is_some_and(|scope| layout.board_id == scope.board_id)
                && layout.matrix_ids.contains(&matrix_id)
        })
        .cloned();
    let linked = layout.as_ref().and_then(|active| {
        let partner = boardstudio_web_layout_core::mirror_links::partner_layout(
            &snapshot.document.layouts,
            active,
        )?;
        let carrier = if active.mirror_link.is_some() {
            &active.id
        } else {
            &partner.id
        };
        Some((carrier.clone(), partner.name.clone()))
    });
    let choices = switch_choices(
        &snapshot.document,
        &templates(),
        &active_matrix.definition_id,
    );
    let catalogue = templates();
    let gap = active_matrix.edge_gap.unwrap_or(Vec2 { x: 1.0, y: 1.0 });
    let (name_label, name) = match &layout {
        Some(layout) => ("Layout name", layout.name.clone()),
        None => (
            "Matrix name",
            active_matrix
                .name
                .clone()
                .unwrap_or_else(|| format!("Matrix {}", active_matrix.id)),
        ),
    };
    let number =
        |field: Field, label: &'static str, unit: &'static str, value: f64, integer: bool| {
            let handle = matrix.clone();
            rsx! {
                NumericField {
                    key: "{field:?}", label, unit, value, precision: if integer { 0 } else { 3 },
                    on_commit: move |next: f64| error.set(handle.edit(field, next).err()),
                }
            }
        };
    let rename = matrix.clone();
    let pick_switch = matrix.clone();
    let diode = matrix.clone();
    let unlink = matrix.clone();
    let delete = matrix.clone();
    let layout_id = layout.as_ref().map(|layout| layout.id.clone());
    let board_id = scope.map(|scope| scope.board_id).unwrap_or_default();
    let unlink_board = board_id.clone();
    let runtime_handle = matrix.runtime.0.clone();
    let matrix = active_matrix;
    let diode_direction = matrix.diode_direction.unwrap_or(DiodeDirection::Row2col);
    rsx! {
        div { class: "grid min-w-0", aria_label: "Matrix inspector",
            onkeydown: move |event: KeyboardEvent| { if event.key().to_string() == " " { event.stop_propagation(); } },
            section { class: "od-panel-section",
                SectionHeading { title: "Grid".to_owned(), badge: format!("{}×{}", matrix.rows, matrix.columns) }
                div { class: "od-field-row",
                    {number(Field::Rows, "Rows", "", f64::from(matrix.rows), true)}
                    {number(Field::Columns, "Columns", "", f64::from(matrix.columns), true)}
                }
                div { class: "od-field-row",
                    {number(Field::PitchX, "Pitch X", "mm", matrix.pitch.x, false)}
                    {number(Field::PitchY, "Pitch Y", "mm", matrix.pitch.y, false)}
                }
            }
            {transform_slot}
            {key_size_slot}
            section { class: "od-panel-section",
                SectionHeading { title: "Key assembly".to_owned() }
                SelectField::<String> { label: "Switch footprint", value: matrix.definition_id.clone(), options: choices,
                    on_commit: move |id: String| error.set(pick_switch.commit("layout-matrix-inspector", {
                        let catalogue = catalogue.clone();
                        move |accepted, matrix| {
                            let mut next = matrix.clone();
                            next.definition_id = id.clone();
                            let missing = super::matrix_preset::missing_definitions(&accepted.document, &catalogue, &[id.as_str()]);
                            if missing.is_empty() && !accepted.document.definitions.iter().any(|definition| definition.id == id) {
                                return Err("The selected switch footprint is not available in the loaded catalogue.".into());
                            }
                            Ok(EditOperation::SetMatrix { matrix: next, definitions: (!missing.is_empty()).then_some(missing) })
                        }
                    }).err()) }
                div { class: "od-field-row",
                    SelectField::<String> { label: "Assembly preset", value: preset_draft().as_str().to_owned(), disabled: busy(),
                        options: MatrixPreset::ALL.iter().map(|preset| (preset.as_str().to_owned(), preset.label().to_owned())).collect(),
                        on_commit: move |value: String| if let Some(next) = MatrixPreset::parse(&value) { preset_draft.set(next) } }
                    SelectField::<String> { label: "Orientation", value: orientation_draft().as_str().to_owned(), disabled: busy(),
                        options: vec![("south".to_owned(), "South-facing".to_owned()), ("north".to_owned(), "North-facing".to_owned())],
                        on_commit: move |value: String| orientation_draft.set(if value == "north" { SwitchOrientation::North } else { SwitchOrientation::South }) }
                }
                Button { variant: ButtonVariant::Secondary, class: "justify-self-start", disabled: busy(), onclick: {
                    let (runtime, matrix_id, board_id) = (runtime_handle.clone(), matrix_id.clone(), board_id.clone());
                    move |_| {
                        let (runtime, matrix_id, board_id) = (runtime.clone(), matrix_id.clone(), board_id.clone());
                        busy.set(true);
                        spawn(async move {
                            let result = apply_preset(&runtime, &matrix_id, &board_id, *preset_draft.peek(), *orientation_draft.peek()).await;
                            let _ = busy.try_write().map(|mut slot| *slot = false);
                            let _ = error.try_write().map(|mut slot| *slot = result.err());
                        });
                    }
                }, "Update assembly preset" }
            }
            if let Some((_, partner)) = &linked {
                section { class: "od-panel-section",
                    SectionHeading { title: "Mirror link".to_owned() }
                    RelationCard {
                        RelationLine {
                            label: "Pair".to_owned(),
                            value: format!("Linked to {partner}"),
                            action_label: "Unlink",
                            on_action: EventHandler::new({
                                let unlink = unlink.clone();
                                let unlink_board = unlink_board.clone();
                                let link_id = linked.as_ref().map(|(id, _)| id.clone()).unwrap_or_default();
                                move |()| {
                                    let (board_id, link_id) = (unlink_board.clone(), link_id.clone());
                                    error.set(unlink.runtime.0.commit("layout-matrix-unlink", EditResolver::new("layout-matrix-unlink", move |accepted: &AcceptedSnapshot| {
                                        let Some(mut layout) = accepted.document.layouts.iter().find(|l| l.id == link_id && l.board_id == board_id).cloned() else {
                                            return Resolution::Retire("The selected layout no longer exists.".into());
                                        };
                                        layout.mirror_link = None;
                                        Resolution::submit(vec![link_id.clone()], EditOperation::SetLayout { layout })
                                    })).err());
                                }
                            }),
                        }
                    }
                }
            }
            section { class: "od-panel-section",
                DisclosureCard { title: "Advanced".to_owned(), default_open: false,
                    TextCommitField { label: name_label, value: name, on_commit: move |next: String| {
                        let (layout_id, next) = (layout_id.clone(), next.trim().to_owned());
                        error.set(rename.commit("layout-matrix-inspector", move |accepted, matrix| {
                            if next.is_empty() {
                                return Err("Enter a non-empty matrix or layout name.".into());
                            }
                            if let Some(id) = &layout_id {
                                let mut layout = accepted.document.layouts.iter().find(|layout| layout.id == *id).cloned().ok_or("The selected layout no longer exists.")?;
                                layout.name = next.clone();
                                return Ok(EditOperation::SetLayout { layout });
                            }
                            let mut renamed = matrix.clone();
                            renamed.name = Some(next.clone());
                            Ok(EditOperation::SetMatrix { matrix: renamed, definitions: None })
                        }).err());
                    } }
                    div { class: "od-field-row",
                        {number(Field::EdgeGapX, "Edge gap X", "mm", gap.x, false)}
                        {number(Field::EdgeGapY, "Edge gap Y", "mm", gap.y, false)}
                    }
                    div { class: "grid gap-1",
                        span { class: "text-[11px] font-semibold text-muted-foreground", "Diode direction" }
                        ChoiceRow::<DiodeDirection> {
                            aria_label: "Diode direction".to_owned(),
                            value: diode_direction,
                            options: vec![
                                (DiodeDirection::Row2col, "Row → Col".to_owned()),
                                (DiodeDirection::Col2row, "Col → Row".to_owned()),
                            ],
                            on_select: move |direction| error.set(diode.commit("layout-matrix-inspector", move |_, matrix| {
                                let mut next = matrix.clone();
                                next.diode_direction = Some(direction);
                                Ok(EditOperation::SetMatrix { matrix: next, definitions: None })
                            }).err()),
                        }
                    }
                    div { class: "flex flex-wrap gap-2 pt-1",
                        Button { variant: ButtonVariant::Secondary, disabled: busy(), onclick: {
                            let (runtime, matrix_id, scope) = (runtime_handle.clone(), matrix_id.clone(), runtime_handle.scope());
                            move |_| {
                                let (runtime, matrix_id, Some(scope)) = (runtime.clone(), matrix_id.clone(), scope.clone()) else { return };
                                busy.set(true);
                                spawn(async move {
                                    let result = duplicate_variant(runtime.clone(), &scope, &matrix_id, *preset_draft.peek(), *orientation_draft.peek()).await;
                                    let _ = busy.try_write().map(|mut slot| *slot = false);
                                    if let Err(message) = result { runtime.report(message); }
                                });
                            }
                        }, "Duplicate variant" }
                        Button { variant: ButtonVariant::Secondary, onclick: move |_| {
                            let result = delete.commit("layout-matrix-delete", |_, matrix| Ok(EditOperation::RemoveMatrix { id: matrix.id.clone() }));
                            if result.is_ok() {
                                let mut selection = delete.selection;
                                selection.set(None);
                                let _ = delete.runtime.0.select_parts(
                                    Vec::new(),
                                    Vec::new(),
                                    boardstudio_application::SelectionMode::Replace,
                                );
                            }
                            error.set(result.err());
                        }, "Delete matrix" }
                    }
                }
            }
            if let Some(message) = error() { p { role: "alert", class: "od-hint text-destructive!", "{message}" } }
        }
    }
}
