//! Parts-owned retained generator settings drafts and their accepted edit boundary.
use super::state::{
    GeneratorDraftStore, GeneratorEditOwner, GeneratorPreviewDraft, GeneratorPreviewStatus,
    PartsSelectionGeneration,
};
use crate::parts_custom_definition::{parts_document_owner, parts_scope_is_current};
use crate::parts_generator_input::{apply_input, effective_value};
use crate::{presentation::WorkspaceState, runtime::Runtime};
use boardstudio_application::{AcceptedSnapshot, Scope};
use boardstudio_model::model::PartDefinition;
use boardstudio_web_catalogue::catalogue;
use boardstudio_web_ui_model::{ScopedOwner, Workspace};
use boardstudio_web_ui_shared::inspector_fields::{
    FilePickerButton, NumericField, SelectField, TOUCH_CLS, TextCommitField, TextareaField,
};
use boardstudio_web_ui_shared::inspector_primitives::{
    OptionTogglePills, PanelAccordion, PanelSection, SubSection,
};
use boardstudio_web_ui_shared::scoped_commit::{LiveOwner, ScopedCommit, use_scoped_commit};
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertVariant},
    button::{Button, ButtonVariant},
    field::{FieldError, FieldLabel},
    spinner::Spinner,
};
use boardstudio_web_ui_shared::use_owner_generation;
use dioxus::html::FileData;
use dioxus::prelude::*;
use serde_json::Value;
use std::{collections::BTreeMap, rc::Rc};

mod model_import;
mod preview;
mod resolvers;
use model_import::use_generator_model_import;
use preview::use_generator_preview;
pub use resolvers::{generator_apply_resolver, generator_model_upload_resolver};

#[derive(Clone, Debug, PartialEq)]
struct GeneratorParameter {
    key: String,
    label: String,
    kind: String,
    group: &'static str,
    value: Value,
}

pub fn owner_is_current(
    owner: &GeneratorEditOwner,
    runtime: &Runtime,
    selected: Signal<Option<(Option<Scope>, String)>>,
    selection_generation: u64,
    workspace: Workspace,
) -> bool {
    owner_context_is_current(owner, runtime, selected, selection_generation, workspace)
        && generator_lineage_is_current(owner, runtime)
}

/// The accepted definition still carries the captured generator source/version
/// (or, for a catalogue-only owner, is still absent from the project).
fn generator_lineage_is_current(owner: &GeneratorEditOwner, runtime: &Runtime) -> bool {
    let Some(snapshot) = runtime.model().accepted else {
        return false;
    };
    match snapshot
        .document
        .definitions
        .iter()
        .find(|definition| definition.id == owner.definition_id)
    {
        Some(definition) => definition.generator.as_ref().is_some_and(|generator| {
            generator.source == owner.source && generator.version == owner.generator_version
        }),
        None => !owner.project_owned_at_start,
    }
}

fn owner_context_is_current(
    owner: &GeneratorEditOwner,
    runtime: &Runtime,
    selected: Signal<Option<(Option<Scope>, String)>>,
    selection_generation: u64,
    workspace: Workspace,
) -> bool {
    let live_selection = selected();
    if live_selection != owner.captured_selection
        || owner
            .selection_generation
            .is_some_and(|generation| generation != selection_generation)
    {
        return false;
    }
    runtime.model().accepted.as_ref().is_some_and(|snapshot| {
        parts_scope_is_current(
            &owner.owner,
            owner.captured_scope.as_ref(),
            runtime.scope().as_ref(),
            snapshot,
            Some(workspace),
        )
    })
}

/// Captured owner identity shared by `GeneratorForm` and its async hooks.
#[derive(Clone)]
struct GeneratorFormContext {
    owner: GeneratorEditOwner,
    runtime: Rc<Runtime>,
    selected: Signal<Option<(Option<Scope>, String)>>,
    selection_generation: Signal<u64>,
    workspace: Signal<Workspace>,
    store: Signal<Option<GeneratorPreviewDraft>>,
    commit: ScopedCommit,
}

impl GeneratorFormContext {
    /// Full owner check: live selection/scope plus the accepted generator lineage.
    fn is_current(&self) -> bool {
        self.context_is_current() && generator_lineage_is_current(&self.owner, &self.runtime)
    }

    /// Selection/scope check only; tolerates accepted generator revisions.
    fn context_is_current(&self) -> bool {
        owner_context_is_current(
            &self.owner,
            &self.runtime,
            self.selected,
            (self.selection_generation)(),
            (self.workspace)(),
        )
    }

    /// ADR-0005 document-scoped commit owner: checks session + document +
    /// scope/workspace lineage only, so queued generator edits survive revision advances.
    fn commit_owner(&self) -> ScopedOwner {
        self.owner.owner.clone().with_workspace(Workspace::Parts)
    }
}

pub(crate) fn make_owner(
    snapshot: &AcceptedSnapshot,
    scope: Option<Scope>,
    selection: Option<(Option<Scope>, String)>,
    definition: &PartDefinition,
    selection_generation: u64,
) -> Option<GeneratorEditOwner> {
    let generator = definition.generator.as_ref()?;
    if selection
        .as_ref()
        .is_some_and(|(_, selected_id)| selected_id != &definition.id)
    {
        return None;
    }
    Some(GeneratorEditOwner {
        owner: parts_document_owner(snapshot, scope.as_ref()),
        captured_scope: scope,
        captured_selection: selection,
        selection_generation: Some(selection_generation),
        definition_id: definition.id.clone(),
        base_definition: definition.clone(),
        source: generator.source.clone(),
        generator_version: generator.version.clone(),
        project_owned_at_start: snapshot
            .document
            .definitions
            .iter()
            .any(|accepted| accepted.id == definition.id),
    })
}

fn parameters(
    definition: &PartDefinition,
    schema: &BTreeMap<String, Value>,
) -> Vec<GeneratorParameter> {
    let Some(generator) = definition.generator.as_ref() else {
        return Vec::new();
    };
    let mut entries = schema
        .iter()
        .filter_map(|(key, spec)| {
            let kind = spec.get("type")?.as_str()?.to_owned();
            let value = effective_value(None, generator.parameters.get(key), spec)
                .cloned()
                .unwrap_or(Value::Null);
            Some(GeneratorParameter {
                key: key.clone(),
                label: if key == "side" {
                    "Board side".into()
                } else {
                    parameter_label(key)
                },
                group: parameter_group(key, &kind, &definition.kind),
                kind,
                value,
            })
        })
        .collect::<Vec<_>>();
    entries.sort_unstable_by(|left, right| left.key.cmp(&right.key));
    entries
}

fn parameter_label(key: &str) -> String {
    key.replace('_', " ")
        .split_whitespace()
        .map(|word| match word.to_ascii_lowercase().as_str() {
            "pcb" => "PCB".to_owned(),
            "xyz" => "XYZ".to_owned(),
            "led" => "LED".to_owned(),
            "rgb" => "RGB".to_owned(),
            _ => {
                let mut chars = word.chars();
                chars
                    .next()
                    .map(|first| first.to_uppercase().chain(chars).collect())
                    .unwrap_or_default()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn parameter_group(
    key: &str,
    kind: &str,
    part_kind: &boardstudio_model::model::PartKind,
) -> &'static str {
    if key.contains("3dmodel") || key.starts_with("model_") {
        "3D model placement"
    } else if kind == "net" {
        "Connections"
    } else if matches!(key, "keycap_width" | "keycap_height" | "keycap_depth") {
        "Keycap dimensions"
    } else if matches!(
        key,
        "side"
            | "reversible"
            | "hotswap"
            | "solder"
            | "include_keycap"
            | "choc_v1_support"
            | "choc_v2_support"
            | "name"
            | "text"
    ) || (matches!(part_kind, boardstudio_model::model::PartKind::Utility)
        && !key.contains("pad")
        && !key.contains("trace")
        && !key.contains("drill")
        && matches!(kind, "number" | "string" | "boolean"))
    {
        "Footprint options"
    } else {
        "Advanced footprint options"
    }
}

fn input_value(value: &Value, kind: &str) -> String {
    match (value, kind) {
        (Value::String(value), _) => value.clone(),
        (Value::Null, _) => String::new(),
        (Value::Array(_) | Value::Object(_), _) => {
            serde_json::to_string_pretty(value).unwrap_or_default()
        }
        _ => value.to_string(),
    }
}

pub async fn prepare_generator_candidate(
    definition: PartDefinition,
    schema: BTreeMap<String, Value>,
    edits: BTreeMap<String, Value>,
) -> Result<PartDefinition, String> {
    let candidate = apply_input(&definition, &schema, &edits)?;
    let normalized = catalogue::normalize_generator_definition(candidate).await?;
    let Some(_drawings) =
        crate::presentation::footprint_graphics::generator_drawings(normalized.clone(), None, None)
            .await
            .map_err(|error| format!("Generator preview failed: {error}"))?
    else {
        return Err("The retained generator did not produce a preview for this definition.".into());
    };
    Ok(normalized)
}

/// Dynamic settings form. Each field remains a local JSON draft until Apply; every
/// candidate preview uses the same retained generator renderer as the Parts canvas.
#[component]
pub fn GeneratorSettingsEditor(
    snapshot: AcceptedSnapshot,
    scope: Option<Scope>,
    selected: Signal<Option<(Option<Scope>, String)>>,
    definition: PartDefinition,
) -> Element {
    let selection_generation = use_context::<PartsSelectionGeneration>().0;
    let owner = make_owner(
        &snapshot,
        scope,
        selected(),
        &definition,
        selection_generation(),
    );
    let generation = use_owner_generation(&(owner.clone(), selection_generation(), selected()));
    rsx! { if let Some(owner) = owner {
        for key in [generation] {
            GeneratorForm { key: "{key}", owner: owner.clone(), definition: definition.clone(), selected, selection_generation }
        }
    } }
}

#[component]
fn GeneratorForm(
    owner: GeneratorEditOwner,
    definition: PartDefinition,
    selected: Signal<Option<(Option<Scope>, String)>>,
    selection_generation: Signal<u64>,
) -> Element {
    let runtime = use_context::<Rc<Runtime>>();
    let store = use_context::<GeneratorDraftStore>().0;
    let workspace = use_context::<WorkspaceState>().0;
    if let Some(app) = boardstudio_web_ui_model::store::try_use_app_store() {
        let _ = app.document.read();
        let _ = app.scope.read();
    }
    let generator_source = definition
        .generator
        .as_ref()
        .map(|generator| generator.source.clone())
        .unwrap_or_default();
    let schema = use_resource(use_reactive((&generator_source,), |(source,)| async move {
        catalogue::generator_parameter_schema(&source).await
    }));
    let schema_result = schema.read().clone();
    let commit: ScopedCommit = use_scoped_commit(runtime.clone());
    let ctx = GeneratorFormContext {
        owner: owner.clone(),
        runtime,
        selected,
        selection_generation,
        workspace,
        store,
        commit: commit.clone(),
    };
    let ready_schema = schema_result
        .as_ref()
        .and_then(|result| result.as_ref().ok());
    let preview = use_generator_preview(&ctx, ready_schema, &definition);
    let (import_model, model_uploading) = use_generator_model_import(&ctx, &preview);
    let schema = match schema_result {
        Some(Ok(schema)) => schema,
        Some(Err(error)) => {
            return rsx! { Alert { variant: AlertVariant::Destructive, "Generator settings could not be loaded: {error}" } };
        }
        None => {
            return rsx! { div { role: "status", class: "flex items-center gap-2", Spinner {} "Loading generator settings…" } };
        }
    };
    let entries = parameters(&definition, &schema);

    // The stored draft is admitted only for this form's owner, so Apply always
    // commits against `owner`.
    let active_draft = store().filter(|draft| draft.owner == owner);
    let candidate = active_draft
        .as_ref()
        .filter(|draft| draft.status == GeneratorPreviewStatus::Ready)
        .and_then(|draft| draft.definition.clone());
    let feedback = commit
        .error_for(&owner.definition_id)
        .filter(|_| ctx.context_is_current());
    let (edits, change_parameter) = (preview.edits, preview.change_parameter);
    let on_apply = {
        let (ctx, candidate) = (ctx.clone(), candidate.clone());
        move |_| {
            let Some(candidate) = candidate.clone().filter(|_| ctx.context_is_current()) else {
                return;
            };
            // ADR-0005 document-scoped commit: the Apply rebases onto the
            // accepted document; failures surface through the shared commit feedback.
            let definition_id = ctx.owner.definition_id.clone();
            let changed = (preview.changed_parameters)();
            ctx.commit.commit_for(
                &ctx.commit_owner(),
                LiveOwner::document(ctx.runtime.scope().as_ref()).with_workspace((ctx.workspace)()),
                "parts-generator-settings",
                Some(&definition_id),
                || generator_apply_resolver(ctx.owner.clone(), candidate, changed),
            );
            preview.reset(ctx.store);
        }
    };

    let groups = [
        "Footprint options",
        "Keycap dimensions",
        "Connections",
        "3D model placement",
        "Advanced footprint options",
    ];
    if entries.is_empty() {
        return rsx! {};
    }
    let current_edits = edits();
    rsx! {
        PanelSection {
            title: "Footprint options".to_owned(),
            aria_label: "Generator settings".to_owned(),
            for group in groups {
                {
                    let (boolean_entries, field_entries): (Vec<_>, Vec<_>) = entries
                        .iter()
                        .filter(|entry| entry.group == group)
                        .cloned()
                        .partition(|entry| entry.kind == "boolean");
                    if boolean_entries.is_empty() && field_entries.is_empty() {
                        rsx! {}
                    } else {
                        let group_count = boolean_entries.len() + field_entries.len();
                        let grid_class = if group == "Keycap dimensions" {
                            "grid min-w-0 grid-cols-2 gap-2"
                        } else {
                            "grid min-w-0 gap-2"
                        };
                        let collapsible = matches!(
                            group,
                            "Connections" | "3D model placement" | "Advanced footprint options"
                        );
                        let fields = rsx! {
                            div {
                                role: "group",
                                class: "{grid_class}",
                                "aria-label": "{group}",
                                if !boolean_entries.is_empty() {
                                    OptionTogglePills::<String> {
                                        aria_label: format!("{group} toggles"),
                                        options: boolean_entries
                                            .iter()
                                            .map(|entry| {
                                                let pressed = current_edits
                                                    .get(&entry.key)
                                                    .unwrap_or(&entry.value)
                                                    .as_bool()
                                                    .unwrap_or(false);
                                                (entry.key.clone(), entry.label.clone(), pressed)
                                            })
                                            .collect(),
                                        on_toggle: move |(key, enabled): (String, bool)| {
                                            change_parameter.call((key, Value::Bool(enabled)));
                                        },
                                    }
                                }
                                for entry in field_entries.iter() {
                                    GeneratorParameterField {
                                        key: "{entry.key}",
                                        entry: entry.clone(),
                                        value: current_edits.get(&entry.key).cloned().unwrap_or_else(|| entry.value.clone()),
                                        on_change: EventHandler::new({ let key = entry.key.clone(); move |value| change_parameter.call((key.clone(), value)) }),
                                        on_import: import_model,
                                        busy: model_uploading(),
                                        feedback: feedback.clone(),
                                    }
                                }
                            }
                        };
                        if collapsible {
                            rsx! {
                                PanelAccordion {
                                    key: "{group}",
                                    title: group.to_owned(),
                                    badge: group_count.to_string(),
                                    default_open: false,
                                    {fields}
                                }
                            }
                        } else if group == "Footprint options" {
                            rsx! { Fragment { key: "{group}", {fields} } }
                        } else {
                            rsx! {
                                SubSection {
                                    key: "{group}",
                                    title: group.to_owned(),
                                    {fields}
                                }
                            }
                        }
                    }
                }
            }
            if let Some(draft) = active_draft.as_ref() {
                match &draft.status {
                    GeneratorPreviewStatus::Pending => rsx! { div { role: "status", class: "flex items-center gap-2 text-xs text-muted-foreground", Spinner {} "Generating footprint preview…" } },
                    GeneratorPreviewStatus::Ready => rsx! { div { role: "status", class: "od-hint", "Current generator preview is ready to apply." } },
                    GeneratorPreviewStatus::Failed(error) => rsx! { Alert { variant: AlertVariant::Destructive, "Generator preview failed: {error}" } },
                }
            }
            if model_uploading() { div { role: "status", class: "flex items-center gap-2 text-xs text-muted-foreground", Spinner {} "Reading and saving generator model…" } }
            if let Some(message) = feedback.as_ref() {
                Alert { variant: AlertVariant::Destructive, "{message}" }
            }
            Button {
                variant: ButtonVariant::Default,
                class: TOUCH_CLS,
                disabled: candidate.is_none(),
                onclick: on_apply,
                "Apply generator settings"
            }
        }
    }
}

#[component]
fn GeneratorParameterField(
    entry: GeneratorParameter,
    value: Value,
    on_change: EventHandler<Value>,
    on_import: EventHandler<(String, FileData)>,
    busy: bool,
    feedback: Option<String>,
) -> Element {
    let key = entry.key.clone();
    let label = entry.label.clone();
    if key.to_ascii_lowercase().ends_with("3dmodel_filename") {
        let current = input_value(&value, &entry.kind);
        let field_error = feedback.filter(|message| {
            message
                .to_ascii_lowercase()
                .starts_with(&key.replace('_', " ").to_ascii_lowercase())
        });
        return rsx! {
            div { class: "grid min-w-0 gap-1.5",
                FieldLabel { "{label}" }
                p { class: "m-0 min-w-0 break-all font-mono text-[11px] text-muted-foreground",
                    if current.is_empty() { "None attached" } else { "{current}" }
                }
                div { class: "flex flex-wrap items-center gap-2",
                    FilePickerButton {
                        label: "Attach STEP / STL / WRL",
                        accept: ".step,.stp,.stl,.wrl,model/step,model/stl,model/vrml",
                        disabled: busy,
                        on_files: move |files: Vec<FileData>| if let Some(file) = files.into_iter().next() {
                            on_import.call((key.clone(), file));
                        },
                    }
                    if !current.is_empty() {
                        Button {
                            variant: ButtonVariant::Outline,
                            class: TOUCH_CLS,
                            disabled: busy,
                            onclick: move |_| on_change.call(Value::String(String::new())),
                            "Remove model"
                        }
                    }
                }
                if let Some(message) = field_error { FieldError { "{message}" } }
            }
        };
    }
    if key == "side" && matches!(value.as_str(), Some("F" | "B")) {
        let selected = value.as_str().unwrap_or("F").to_owned();
        return rsx! {
            SelectField::<String> {
                label: label.clone(),
                aria_label: "side",
                value: selected,
                options: vec![("F".to_owned(), "Front".to_owned()), ("B".to_owned(), "Back".to_owned())],
                on_commit: move |value: String| on_change.call(Value::String(value)),
            }
        };
    }
    match entry.kind.as_str() {
        "array" | "object" | "anchor" => {
            let lower_key = key.to_ascii_lowercase();
            if lower_key.ends_with("_xyz_offset")
                || lower_key.ends_with("_xyz_rotation")
                || lower_key.ends_with("_xyz_scale")
            {
                let default_axis = if lower_key.ends_with("_xyz_scale") {
                    1.0
                } else {
                    0.0
                };
                let axes = value
                    .as_array()
                    .and_then(|arr| {
                        (arr.len() == 3).then(|| {
                            [
                                arr[0].as_f64().unwrap_or(default_axis),
                                arr[1].as_f64().unwrap_or(default_axis),
                                arr[2].as_f64().unwrap_or(default_axis),
                            ]
                        })
                    })
                    .unwrap_or([default_axis; 3]);
                let unit = if lower_key.ends_with("_xyz_offset") {
                    "mm"
                } else if lower_key.ends_with("_xyz_rotation") {
                    "°"
                } else {
                    ""
                };
                return rsx! {
                    div { class: "grid min-w-0 gap-1",
                        FieldLabel { "{label}" }
                        div { class: "grid min-w-0 grid-cols-3 gap-1.5",
                            for (index, axis_name) in [(0, "X"), (1, "Y"), (2, "Z")] {
                                NumericField {
                                    key: "{axis_name}",
                                    label: axis_name.to_owned(),
                                    unit: unit.to_owned(),
                                    aria_label: format!("{label} {axis_name}"),
                                    value: axes[index],
                                    on_commit: move |next_val: f64| {
                                        let mut updated = axes;
                                        updated[index] = next_val;
                                        on_change.call(serde_json::json!([updated[0], updated[1], updated[2]]));
                                    },
                                }
                            }
                        }
                    }
                };
            }
            let current = input_value(&value, &entry.kind);
            rsx! {
                div { class: "min-w-0 w-full",
                    TextareaField {
                        label: "{label}",
                        aria_label: Some(key.clone()),
                        rows: 3,
                        spellcheck: false,
                        value: "{current}",
                        oninput: move |event: FormEvent| on_change.call(Value::String(event.value())),
                    }
                }
            }
        }
        "number" => {
            let current = input_value(&value, "number");
            rsx! {
                NumericField {
                    label: "{label}",
                    aria_label: "{label}",
                    value: current.parse::<f64>().unwrap_or_default(),
                    mixed: current.is_empty(), placeholder: "Enter a number",
                    on_commit: move |value: f64| on_change.call(Value::from(value)),
                }
            }
        }
        _ => {
            let current = input_value(&value, &entry.kind);
            rsx! {
                div { class: "grid min-w-0 gap-1",
                    TextCommitField {
                        label: "{label}", aria_label: "{key}", value: "{current}",
                        on_commit: move |value: String| on_change.call(Value::String(value)),
                    }
                    if !current.is_empty() {
                        div { class: "flex justify-end",
                            Button {
                                variant: ButtonVariant::Ghost,
                                class: "h-6 px-2 text-[11px] text-muted-foreground hover:text-foreground",
                                onclick: move |_| on_change.call(Value::String(String::new())),
                                "Clear {label}"
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview_logic::test_fixtures::{collect_dom_attrs, definition as mx_definition};
    use boardstudio_web_runtime::test_support::{TestDoc, new_native_runtime, settle_vdom};
    use dioxus::core::{AttributeValue, ElementId, Mutation, VirtualDom};
    use dioxus::html::{
        HasMouseData, HtmlEventConverter, InteractionElementOffset, InteractionLocation,
        ModifiersInteraction, MouseData, PlatformEventData, PointerInteraction, geometry::*,
        input_data::*, set_event_converter,
    };
    use std::cell::RefCell;

    struct TestMouse;
    impl ModifiersInteraction for TestMouse {
        fn modifiers(&self) -> Modifiers {
            Modifiers::empty()
        }
    }
    macro_rules! zero_coords {
        ($($method:ident -> $ty:ty),+ $(,)?) => {$(fn $method(&self) -> $ty { <$ty>::default() })+};
    }
    impl InteractionLocation for TestMouse {
        zero_coords!(client_coordinates -> ClientPoint, screen_coordinates -> ScreenPoint, page_coordinates -> PagePoint);
    }
    impl InteractionElementOffset for TestMouse {
        zero_coords!(element_coordinates -> ElementPoint);
    }
    impl PointerInteraction for TestMouse {
        fn trigger_button(&self) -> Option<MouseButton> {
            Some(MouseButton::Primary)
        }
        fn held_buttons(&self) -> MouseButtonSet {
            MouseButtonSet::empty()
        }
    }
    impl HasMouseData for TestMouse {
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    struct MouseEventConverter;
    macro_rules! unused_events {
        ($($method:ident -> $data:ident),+ $(,)?) => {$(
            fn $method(&self, _: &PlatformEventData) -> dioxus::html::$data {
                unreachable!("mouse-only test converter")
            }
        )+};
    }
    impl HtmlEventConverter for MouseEventConverter {
        fn convert_mouse_data(&self, _: &PlatformEventData) -> MouseData {
            MouseData::new(TestMouse)
        }
        unused_events! {
            convert_animation_data -> AnimationData, convert_cancel_data -> CancelData, convert_clipboard_data -> ClipboardData, convert_composition_data -> CompositionData,
            convert_drag_data -> DragData, convert_focus_data -> FocusData, convert_form_data -> FormData, convert_image_data -> ImageData,
            convert_keyboard_data -> KeyboardData, convert_media_data -> MediaData, convert_mounted_data -> MountedData, convert_pointer_data -> PointerData,
            convert_resize_data -> ResizeData, convert_scroll_data -> ScrollData, convert_selection_data -> SelectionData, convert_toggle_data -> ToggleData,
            convert_touch_data -> TouchData, convert_transition_data -> TransitionData, convert_visible_data -> VisibleData, convert_wheel_data -> WheelData,
        }
    }

    fn fixture_snapshot() -> (Rc<Runtime>, AcceptedSnapshot) {
        let runtime = new_native_runtime();
        let _ = runtime.open_project(TestDoc::new("doc").board("board", &[]).build());
        let snapshot = runtime.model().accepted.expect("accepted snapshot");
        (runtime, snapshot)
    }

    #[test]
    fn make_owner_enforces_selection_id_matching() {
        let definition = mx_definition();
        let (_runtime, snapshot) = fixture_snapshot();
        let mismatch = Some((None, "other-id".into()));
        let matched = Some((None, definition.id.clone()));
        assert!(make_owner(&snapshot, None, mismatch, &definition, 3).is_none());
        let owner = make_owner(&snapshot, None, matched, &definition, 3).expect("owner");
        assert_eq!(owner.definition_id, definition.id);
        assert_eq!(owner.selection_generation, Some(3));
    }

    #[test]
    fn boolean_generator_parameters_render_and_toggle_via_option_toggle_pills() {
        set_event_converter(Box::new(MouseEventConverter));
        type DraftOut = Rc<RefCell<Option<Signal<Option<GeneratorPreviewDraft>>>>>;
        type RootInput = (AcceptedSnapshot, Option<Scope>, PartDefinition, DraftOut);
        fn fixture() -> Element {
            let (snapshot, scope, definition, draft_out) = use_context::<RootInput>();
            let store = use_signal(|| None);
            let sel_gen = use_signal(|| 1_u64);
            let ws = use_signal(|| Workspace::Parts);
            use_context_provider(|| GeneratorDraftStore(store));
            use_context_provider(|| PartsSelectionGeneration(sel_gen));
            use_context_provider(|| WorkspaceState(ws));
            *draft_out.borrow_mut() = Some(store);
            let selected = use_signal(|| Some((scope.clone(), definition.id.clone())));
            rsx! { GeneratorSettingsEditor { snapshot, scope, selected, definition } }
        }

        let definition = mx_definition();
        let (runtime, snapshot) = fixture_snapshot();
        let draft_out: DraftOut = Rc::new(RefCell::new(None));
        let mut dom = VirtualDom::new(fixture);
        dom.provide_root_context(runtime.clone());
        dom.provide_root_context((snapshot, runtime.scope(), definition, draft_out.clone()));

        let settle = |dom: &mut VirtualDom, out: &mut Vec<Mutation>| {
            settle_vdom(|cx| {
                out.extend(dom.render_immediate_to_vec().edits);
                std::pin::pin!(dom.wait_for_work()).poll(cx)
            });
        };
        let mut edits = dom.rebuild_to_vec().edits;
        settle(&mut dom, &mut edits);

        let root = dom.base_scope().root_node();
        let attrs = |attr: &str| {
            let mut vals = Vec::new();
            collect_dom_attrs(&dom, root, root.template.roots, attr, &mut vals);
            vals
        };
        assert!(!attrs("role").iter().any(|v| v == "checkbox"));
        assert!(!attrs("type").iter().any(|v| v == "checkbox"));
        assert!(
            attrs("aria-label")
                .iter()
                .any(|v| v == "Footprint options toggles")
        );

        let find_pressed = |mutations: &[Mutation], target: Option<ElementId>| {
            mutations.iter().rev().find_map(|edit| match edit {
                Mutation::SetAttribute {
                    name: "aria-pressed",
                    value: AttributeValue::Bool(v),
                    id,
                    ..
                } if target.is_none_or(|want| want == *id) => Some((*id, *v)),
                _ => None,
            })
        };
        let (pill_id, initial_pressed) = find_pressed(&edits, None).expect("aria-pressed pill");
        let click = Event::new(Rc::new(PlatformEventData::new(Box::new(()))), true).into_any();
        dom.runtime().handle_event("click", click, pill_id);
        let mut click_edits = Vec::new();
        settle(&mut dom, &mut click_edits);

        assert_eq!(
            find_pressed(&click_edits, Some(pill_id)),
            Some((pill_id, !initial_pressed))
        );
        let signal = draft_out.borrow().expect("draft");
        let draft = signal.peek();
        let draft = draft.as_ref().expect("preview draft");
        assert!(
            !draft.changed_parameters.is_empty() && draft.status == GeneratorPreviewStatus::Ready
        );
    }
}
