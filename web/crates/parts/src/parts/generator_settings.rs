//! Parts-owned retained generator settings drafts and their accepted edit boundary.
use super::state::{
    GeneratorDraftStore, GeneratorEditOwner, GeneratorPreviewDraft, GeneratorPreviewStatus,
    PartsSelectionGeneration,
};
use crate::parts_custom_definition::{parts_document_owner, parts_scope_is_current};
use crate::parts_generator_input::{apply_input, effective_value};
use crate::{
    presentation::{WorkspaceState, model_asset_import::read_model_file},
    runtime::Runtime,
};
use boardstudio_application::{AcceptedSnapshot, Scope};
use boardstudio_model::model::{Asset, PartDefinition};
use boardstudio_web_catalogue::catalogue;
use boardstudio_web_ui_model::Workspace;
use boardstudio_web_ui_shared::inspector_fields::{
    FilePickerButton, TOUCH_CLS, TextareaField, ToggleField,
};
use boardstudio_web_ui_shared::inspector_fields::{NumericField, SelectField, TextCommitField};
use boardstudio_web_ui_shared::scoped_commit::{LiveOwner, ScopedCommit, use_scoped_commit};
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertVariant},
    button::{Button, ButtonVariant},
    field::FieldError,
    spinner::Spinner,
};
use boardstudio_web_ui_shared::use_owner_generation;
use dioxus::html::FileData;
use dioxus::prelude::*;
use serde_json::Value;
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

mod resolvers;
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
    if !owner_context_is_current(owner, runtime, selected, selection_generation, workspace) {
        return false;
    }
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

fn make_owner(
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
    let edits = use_signal(BTreeMap::<String, Value>::new);
    let mut changed_parameters = use_signal(BTreeSet::<String>::new);
    let commit: ScopedCommit = use_scoped_commit(runtime.clone());

    let sequence = use_hook(|| Rc::new(Cell::new(0_u64)));
    let alive = use_hook(|| Rc::new(Cell::new(true)));
    let mut model_uploading = use_signal(|| false);
    use_drop({
        let alive = alive.clone();
        let sequence = sequence.clone();
        move || {
            alive.set(false);
            sequence.set(sequence.get().wrapping_add(1));
        }
    });
    // ADR-0005 document-scoped commit owner: checks session + document +
    // scope/workspace lineage only, so queued generator edits survive revision advances.
    let commit_owner = owner.owner.clone().with_workspace(Workspace::Parts);
    let ready_schema = schema_result
        .as_ref()
        .and_then(|result| result.as_ref().ok());
    let initial_parameters = ready_schema
        .into_iter()
        .flatten()
        .filter_map(|(key, spec)| {
            let saved = definition
                .generator
                .as_ref()
                .and_then(|generator| generator.parameters.get(key));
            effective_value(None, saved, spec).map(|value| (key.clone(), value.clone()))
        })
        .collect::<BTreeMap<_, _>>();
    let mut changed = edits;
    let callback_owner = owner.clone();
    let callback_runtime = runtime.clone();
    let callback_schema = ready_schema.cloned();
    let preview_alive = alive.clone();
    let preview_sequence = sequence.clone();
    let request_commit = commit.clone();
    let request_preview = use_callback(move |next: BTreeMap<String, Value>| {
        let Some(schema) = callback_schema.clone() else {
            return;
        };
        changed.set(next.clone());
        request_commit.clear_error();
        let request_owner = callback_owner.clone();
        let mut preview_store = store;
        let changed_keys = changed_parameters.peek().clone();
        preview_store.set(Some(GeneratorPreviewDraft {
            owner: request_owner.clone(),
            definition: None,
            changed_parameters: changed_keys.clone(),
            status: GeneratorPreviewStatus::Pending,
        }));
        // Upload completion can request a preview before the new props render.
        let base = callback_runtime
            .with_model(|model| {
                model.accepted.as_ref().and_then(|snapshot| {
                    snapshot
                        .document
                        .definitions
                        .iter()
                        .find(|item| item.id == request_owner.definition_id)
                        .cloned()
                })
            })
            .unwrap_or_else(|| request_owner.base_definition.clone());
        let selection_generation = selection_generation;
        let selected = selected;
        let workspace = workspace;
        let runtime = callback_runtime.clone();
        let mut store = store;
        let task = preview_sequence.clone();
        let alive = preview_alive.clone();
        let ticket = task.get().wrapping_add(1);
        task.set(ticket);
        spawn(async move {
            let result = prepare_generator_candidate(base, schema, next).await;
            if !alive.get()
                || task.get() != ticket
                || !owner_is_current(
                    &request_owner,
                    &runtime,
                    selected,
                    selection_generation(),
                    workspace(),
                )
            {
                return;
            }
            store.set(Some(match result {
                Ok(candidate) => GeneratorPreviewDraft {
                    owner: request_owner,
                    definition: Some(candidate),
                    changed_parameters: changed_keys,
                    status: GeneratorPreviewStatus::Ready,
                },
                Err(error) => GeneratorPreviewDraft {
                    owner: request_owner,
                    definition: None,
                    changed_parameters: changed_keys,
                    status: GeneratorPreviewStatus::Failed(error),
                },
            }));
        });
    });
    let change_parameter = use_callback(move |(key, value): (String, Value)| {
        let mut next = edits();
        changed_parameters.write().insert(key.clone());
        next.insert(key, value);
        request_preview.call(next);
    });
    // The form and its first transient preview must use the same saved/default values.
    // Owner changes also retire the previous draft and start a fresh guarded request.
    use_effect(use_reactive((&ready_schema.cloned(),), move |(ready,)| {
        if ready.is_some() {
            request_preview.call(initial_parameters.clone());
        } else {
            let mut store = store;
            store.set(None);
        }
    }));
    let model_import_runtime = runtime.clone();
    let model_import_owner = owner.clone();
    let model_import_commit = commit.clone();
    let model_import_commit_owner = commit_owner.clone();
    let import_generator_model = use_callback(move |(parameter, file): (String, FileData)| {
        let runtime = model_import_runtime.clone();
        let owner = model_import_owner.clone();
        let commit = model_import_commit.clone();
        let commit_owner = model_import_commit_owner.clone();
        if model_uploading() || !parameter.ends_with("3dmodel_filename") {
            return;
        }
        if !owner_is_current(
            &owner,
            &runtime,
            selected,
            selection_generation(),
            workspace(),
        ) {
            return;
        }
        commit.clear_error();
        model_uploading.set(true);
        let error_prefix = parameter_label(&parameter).to_ascii_lowercase();
        let alive = alive.clone();
        let mut edits = edits;
        let mut changed_parameters = changed_parameters;
        let commit = commit.clone();
        spawn(async move {
            let current = || {
                owner_is_current(
                    &owner,
                    &runtime,
                    selected,
                    selection_generation(),
                    workspace(),
                )
            };
            let result = async {
                let imported = read_model_file(file).await?;
                if !current() {
                    return Err(
                        "The selected generator changed while reading the model.".to_owned()
                    );
                }
                imported.store(&runtime.store).await?;
                if !current() {
                    return Err(
                        "The selected generator changed before attaching the model.".to_owned()
                    );
                }
                let snapshot = runtime
                    .model()
                    .accepted
                    .ok_or("The accepted project is unavailable.")?;
                let definition = snapshot
                    .document
                    .definitions
                    .iter()
                    .find(|definition| definition.id == owner.definition_id)
                    .cloned()
                    .unwrap_or_else(|| owner.base_definition.clone());
                Ok((imported, definition))
            }
            .await;
            model_uploading.set(false);
            let (imported, latest_definition) = match result {
                Ok(imported) => imported,
                Err(message) => {
                    if owner_context_is_current(
                        &owner,
                        &runtime,
                        selected,
                        selection_generation(),
                        workspace(),
                    ) {
                        commit.set_error(
                            Some(&owner.definition_id),
                            format!("{error_prefix}: {message}"),
                        );
                    }
                    return;
                }
            };
            // The bytes are already stored by hash; the resolver chooses the asset
            // identity against the accepted assets and adds only the Asset metadata.
            let asset = Asset {
                id: String::new(),
                name: imported.filename.clone(),
                media_type: imported.media_type.clone(),
                sha256: imported.sha256.clone(),
                license: None,
                source: Some("local file".into()),
            };
            let asset_seed = runtime.operation().0;
            // ADR-0005 document-scoped commit: the model upload resolves against
            // whatever document is accepted when it runs; a moved-on project
            // rejects silently before landing blindly.
            let definition_id = owner.definition_id.clone();
            let outcome = commit.commit_for(
                &commit_owner,
                LiveOwner::document(runtime.scope().as_ref()).with_workspace(workspace()),
                "parts-generator-settings",
                Some(&definition_id),
                || {
                    generator_model_upload_resolver(
                        owner.clone(),
                        latest_definition,
                        parameter.clone(),
                        asset,
                        asset_seed,
                    )
                },
            );
            if outcome.is_some_and(|result| result.is_ok()) && alive.get() && current() {
                edits.write().remove(&parameter);
                changed_parameters.write().remove(&parameter);
                let remaining = edits.peek().clone();
                request_preview.call(remaining);
            }
        });
    });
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

    let active_draft = store().filter(|draft| draft.owner == owner);
    let preview_ready = active_draft.as_ref().is_some_and(|draft| {
        draft.status == GeneratorPreviewStatus::Ready && draft.definition.is_some()
    });
    let on_apply = {
        let runtime = runtime.clone();
        let commit = commit.clone();
        let apply_commit_owner = commit_owner.clone();
        let sequence = sequence.clone();
        let mut store = store;
        let mut edits = edits;
        let current_owner = active_draft
            .as_ref()
            .map(|draft| draft.owner.clone())
            .unwrap_or_else(|| owner.clone());
        let selected = selected;
        let active_draft = active_draft.clone();
        move |_| {
            let Some(candidate) = active_draft
                .as_ref()
                .filter(|draft| draft.status == GeneratorPreviewStatus::Ready)
                .and_then(|draft| draft.definition.clone())
            else {
                return;
            };
            if !owner_context_is_current(
                &current_owner,
                &runtime,
                selected,
                selection_generation(),
                workspace(),
            ) {
                return;
            }
            // ADR-0005 document-scoped commit: the Apply rebases onto the
            // accepted document; failures surface through the shared commit feedback.
            let definition_id = current_owner.definition_id.clone();
            commit.commit_for(
                &apply_commit_owner,
                LiveOwner::document(runtime.scope().as_ref()).with_workspace(workspace()),
                "parts-generator-settings",
                Some(&definition_id),
                || generator_apply_resolver(current_owner.clone(), candidate, changed_parameters()),
            );
            sequence.set(sequence.get().wrapping_add(1));
            store.set(None);
            edits.set(BTreeMap::new());
            changed_parameters.set(BTreeSet::new());
        }
    };

    let groups = [
        "Footprint options",
        "Keycap dimensions",
        "Connections",
        "3D model placement",
        "Advanced footprint options",
    ];
    let has_any_group = groups
        .iter()
        .any(|group| entries.iter().any(|entry| entry.group == *group));
    if !has_any_group {
        return rsx! {};
    }
    rsx! {
        boardstudio_web_ui_shared::inspector_primitives::PanelSection {
            title: "Footprint options".to_owned(),
            aria_label: "Generator settings".to_owned(),
            for group in groups {
                {
                    let group_entries: Vec<_> = entries
                        .iter()
                        .filter(|entry| entry.group == group)
                        .cloned()
                        .collect();
                    if group_entries.is_empty() {
                        rsx! {}
                    } else {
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
                                for entry in group_entries.iter() {
                                    GeneratorParameterField {
                                        key: "{entry.key}",
                                        entry: entry.clone(),
                                        value: edits().get(&entry.key).cloned().unwrap_or_else(|| entry.value.clone()),
                                        on_change: EventHandler::new({ let key = entry.key.clone(); move |value| change_parameter.call((key.clone(), value)) }),
                                        on_import: import_generator_model,
                                        busy: model_uploading(),
                                        feedback: commit
                                            .error_for(&owner.definition_id)
                                            .filter(|_| owner_context_is_current(
                                                &owner,
                                                &runtime,
                                                selected,
                                                selection_generation(),
                                                workspace(),
                                            )),
                                    }
                                }
                            }
                        };
                        if collapsible {
                            rsx! {
                                boardstudio_web_ui_shared::inspector_primitives::PanelAccordion {
                                    key: "{group}",
                                    title: group.to_owned(),
                                    badge: group_entries.len().to_string(),
                                    default_open: false,
                                    {fields}
                                }
                            }
                        } else if group == "Footprint options" {
                            rsx! { Fragment { key: "{group}", {fields} } }
                        } else {
                            rsx! {
                                boardstudio_web_ui_shared::inspector_primitives::SubSection {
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
            if let Some(message) = commit
                .error_for(&owner.definition_id)
                .filter(|_| owner_context_is_current(
                    &owner,
                    &runtime,
                    selected,
                    selection_generation(),
                    workspace(),
                )) {
                Alert { variant: AlertVariant::Destructive, "{message}" }
            }
            Button {
                variant: ButtonVariant::Default,
                class: TOUCH_CLS,
                disabled: !preview_ready,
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
                boardstudio_web_ui_shared::ui::field::FieldLabel { "{label}" }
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
        "boolean" => rsx! {
            ToggleField {
                id: format!("generator-toggle-{key}-{}", dioxus::core::current_scope_id().0),
                label: "{label}",
                aria_label: key.clone(),
                checked: value.as_bool().unwrap_or(false),
                on_commit: move |checked| on_change.call(Value::Bool(checked)),
            }
        },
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
                        boardstudio_web_ui_shared::ui::field::FieldLabel { "{label}" }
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
