//! Generator-backed, part-specific quick options for the Catalog footer.
//!
//! Each option edits real generator parameters and commits through the same
//! generator Apply path as Customize, so the project definition the 2D
//! preview shows is exactly the one placement uses.
use super::*;
use crate::parts::generator_settings::{
    generator_apply_resolver, owner_is_current, prepare_generator_candidate,
};
use crate::parts_custom_definition::parts_document_owner;
use crate::parts_generator_input::effective_value;
use boardstudio_model::model::PartDefinition;
use boardstudio_web_ui_model::parts_state::GeneratorEditOwner;
use boardstudio_web_ui_shared::inspector_primitives::{ChoiceStyle, OptionTogglePills};
use boardstudio_web_ui_shared::scoped_commit::{LiveOwner, use_scoped_commit};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq)]
enum QuickValue {
    Bool(bool),
    Number(f64),
}

impl QuickValue {
    fn json(self) -> Value {
        match self {
            Self::Bool(value) => Value::Bool(value),
            Self::Number(value) => serde_json::json!(value),
        }
    }

    const fn schema_type(self) -> &'static str {
        match self {
            Self::Bool(_) => "boolean",
            Self::Number(_) => "number",
        }
    }

    fn matches(self, value: &Value) -> bool {
        match self {
            Self::Bool(expected) => value.as_bool() == Some(expected),
            Self::Number(expected) => value
                .as_f64()
                .is_some_and(|value| (value - expected).abs() < 1e-6),
        }
    }
}

type QuickValues = &'static [(&'static str, QuickValue)];

#[derive(Clone, Copy, Debug, PartialEq)]
enum QuickOption {
    /// Independent boolean parameter, shown as one toggle pill.
    Toggle {
        key: &'static str,
        label: &'static str,
    },
    /// Exclusive preset over one or more parameters, shown as a mode row.
    Choice {
        label: &'static str,
        choices: &'static [(&'static str, QuickValues)],
    },
}

impl QuickOption {
    fn keys(self) -> Vec<(&'static str, QuickValue)> {
        match self {
            Self::Toggle { key, .. } => vec![(key, QuickValue::Bool(false))],
            Self::Choice { choices, .. } => choices
                .iter()
                .flat_map(|(_, values)| values.iter().copied())
                .collect(),
        }
    }
}

use QuickValue::{Bool, Number};

const SWITCH_MOUNTING: QuickOption = QuickOption::Choice {
    label: "Mounting",
    choices: &[
        (
            "Solder",
            &[("hotswap", Bool(false)), ("solder", Bool(true))],
        ),
        (
            "Hotswap",
            &[("hotswap", Bool(true)), ("solder", Bool(false))],
        ),
    ],
};

/// Quick options per generator source. Parameter names and defaults follow
/// the bundled generators (`footprints/src/generators/ceoloide/*`).
fn quick_options_for(source: &str) -> &'static [QuickOption] {
    match source {
        "ceoloide/switch_mx"
        | "ceoloide/switch_choc_v1_v2"
        | "ceoloide/switch_gateron_ks27_ks33" => &[SWITCH_MOUNTING],
        "ceoloide/rotary_encoder_ec11_ec12" => &[
            QuickOption::Toggle {
                key: "include_momentary_switch_pads",
                label: "S1/S2 push-switch pads",
            },
            QuickOption::Toggle {
                key: "include_plated_mounting_holes",
                label: "Plated mounting holes",
            },
        ],
        "ceoloide/mounting_hole_plated" => &[
            QuickOption::Choice {
                label: "Hole size",
                choices: &[
                    ("M2", &[("drill", Number(2.2))]),
                    ("M2.5", &[("drill", Number(2.7))]),
                    ("M3", &[("drill", Number(3.2))]),
                ],
            },
            QuickOption::Toggle {
                key: "include_courtyard",
                label: "Courtyard",
            },
        ],
        "ceoloide/mcu_nice_nano" => &[
            QuickOption::Toggle {
                key: "reversible",
                label: "Reversible",
            },
            QuickOption::Toggle {
                key: "reverse_mount",
                label: "Reverse mount",
            },
            QuickOption::Toggle {
                key: "include_extra_pins",
                label: "Extra pins",
            },
            QuickOption::Toggle {
                key: "show_silk_labels",
                label: "Silk labels",
            },
        ],
        _ => &[],
    }
}

/// Whether the Catalog footer should mount quick options for `definition`.
pub(super) fn offers_quick_options(definition: &PartDefinition) -> bool {
    definition
        .generator
        .as_ref()
        .is_some_and(|generator| !quick_options_for(&generator.source).is_empty())
}

/// Options whose every parameter exists in the live generator schema with
/// the expected type; anything else is hidden rather than offered blind.
fn available_options(source: &str, schema: &BTreeMap<String, Value>) -> Vec<QuickOption> {
    quick_options_for(source)
        .iter()
        .copied()
        .filter(|option| {
            option.keys().into_iter().all(|(key, value)| {
                schema
                    .get(key)
                    .and_then(|spec| spec.get("type"))
                    .and_then(Value::as_str)
                    == Some(value.schema_type())
            })
        })
        .collect()
}

fn current_value(
    definition: &PartDefinition,
    schema: &BTreeMap<String, Value>,
    key: &str,
) -> Option<Value> {
    let saved = definition
        .generator
        .as_ref()
        .and_then(|generator| generator.parameters.get(key));
    effective_value(None, saved, schema.get(key)?).cloned()
}

fn values_selected(
    definition: &PartDefinition,
    schema: &BTreeMap<String, Value>,
    values: QuickValues,
) -> bool {
    values.iter().all(|(key, expected)| {
        current_value(definition, schema, key).is_some_and(|value| expected.matches(&value))
    })
}

fn quick_edits(values: QuickValues) -> BTreeMap<String, Value> {
    values
        .iter()
        .map(|(key, value)| ((*key).to_owned(), value.json()))
        .collect()
}

#[component]
pub(super) fn GeneratorQuickOptions(
    snapshot: AcceptedSnapshot,
    scope: Option<Scope>,
    selected: PartsSelection,
    definition: Rc<PartDefinition>,
) -> Element {
    let runtime = use_context::<Rc<crate::runtime::Runtime>>();
    let workspace = use_context::<crate::WorkspaceState>().0;
    let selection_generation = use_context::<PartsSelectionGeneration>().0;
    let commit = use_scoped_commit(runtime.clone());
    let mut pending = use_signal(|| false);
    let mut failure = use_signal(|| None::<String>);
    let source = definition
        .generator
        .as_ref()
        .map(|generator| generator.source.clone())
        .unwrap_or_default();
    let schema = use_resource(use_reactive((&source,), |(source,)| async move {
        generator_parameter_schema(source).await
    }));
    let schema = schema.read().clone();
    let owner = definition
        .generator
        .as_ref()
        .map(|generator| GeneratorEditOwner {
            owner: parts_document_owner(&snapshot, scope.as_ref()),
            captured_scope: scope.clone(),
            captured_selection: selected(),
            selection_generation: Some(selection_generation()),
            definition_id: definition.id.clone(),
            base_definition: (*definition).clone(),
            source: generator.source.clone(),
            generator_version: generator.version.clone(),
            project_owned_at_start: snapshot
                .document
                .definitions
                .iter()
                .any(|accepted| accepted.id == definition.id),
        });
    let apply = use_callback({
        let (runtime, commit, owner) = (runtime.clone(), commit.clone(), owner.clone());
        let schema = schema.clone().and_then(Result::ok);
        move |edits: BTreeMap<String, Value>| {
            let (Some(owner), Some(schema)) = (owner.clone(), schema.clone()) else {
                return;
            };
            if *pending.peek() {
                return;
            }
            pending.set(true);
            failure.set(None);
            commit.clear_error();
            let (runtime, commit) = (runtime.clone(), commit.clone());
            // Dioxus cancels this task if the footer unmounts; the owner check
            // drops a result whose selection, scope or workspace moved on.
            spawn(async move {
                let changed = edits.keys().cloned().collect::<BTreeSet<_>>();
                let result =
                    prepare_generator_candidate(owner.base_definition.clone(), schema, edits).await;
                pending.set(false);
                if !owner_is_current(
                    &owner,
                    &runtime,
                    selected,
                    selection_generation(),
                    workspace(),
                ) {
                    return;
                }
                match result {
                    Ok(candidate) => {
                        let definition_id = owner.definition_id.clone();
                        commit.commit_for(
                            &owner.owner.clone().with_workspace(Workspace::Parts),
                            LiveOwner::document(runtime.scope().as_ref())
                                .with_workspace(workspace()),
                            "parts-generator-quick-option",
                            Some(&definition_id),
                            || generator_apply_resolver(owner, candidate, changed),
                        );
                    }
                    Err(error) => failure.set(Some(error)),
                }
            });
        }
    });
    let schema = match schema {
        Some(Ok(schema)) => schema,
        Some(Err(error)) => {
            return rsx! { Alert { variant: AlertVariant::Destructive, "Quick options could not be loaded: {error}" } };
        }
        None => return rsx! {},
    };
    let options = available_options(&source, &schema);
    if options.is_empty() {
        return rsx! {};
    }
    let toggles = options
        .iter()
        .filter_map(|option| match *option {
            QuickOption::Toggle { key, label } => Some((
                key,
                label.to_owned(),
                current_value(&definition, &schema, key)
                    .is_some_and(|value| value.as_bool() == Some(true)),
            )),
            QuickOption::Choice { .. } => None,
        })
        .collect::<Vec<_>>();
    let busy = pending();
    let error = failure().or_else(|| commit.error_for(&definition.id));
    let name = preferred_label(&definition).to_owned();
    rsx! {
        div { class: "grid min-w-0 gap-1.5", role: "group", aria_label: "Quick options for {name}",
            for option in options.iter().copied() {
                if let QuickOption::Choice { label, choices } = option {
                    ChoiceRow::<usize> {
                        key: "{label}",
                        aria_label: format!("{label} for {name}"),
                        value: choices
                            .iter()
                            .position(|(_, values)| values_selected(&definition, &schema, values))
                            .unwrap_or(usize::MAX),
                        options: choices.iter().enumerate().map(|(index, (label, _))| (index, (*label).to_owned())).collect(),
                        disabled: busy,
                        disabled_reason: busy.then(|| "Updating footprint".to_owned()),
                        choice_style: ChoiceStyle::Mode,
                        on_select: move |index: usize| {
                            if let Some((_, values)) = choices.get(index) {
                                apply.call(quick_edits(values));
                            }
                        },
                    }
                }
            }
            if !toggles.is_empty() {
                OptionTogglePills::<&'static str> {
                    aria_label: format!("Options for {name}"),
                    options: toggles,
                    disabled: busy,
                    disabled_reason: busy.then(|| "Updating footprint".to_owned()),
                    on_toggle: move |(key, enabled): (&'static str, bool)| {
                        apply.call(BTreeMap::from([(key.to_owned(), Value::Bool(enabled))]));
                    },
                }
            }
            if busy {
                div { role: "status", class: "flex items-center gap-2 text-xs text-muted-foreground", Spinner {} "Updating footprint…" }
            } else {
                p { class: "od-hint", "Applies to this part in the project, including placed copies." }
            }
            if let Some(error) = error {
                Alert { variant: AlertVariant::Destructive, "{error}" }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCES: [&str; 6] = [
        "ceoloide/switch_mx",
        "ceoloide/switch_choc_v1_v2",
        "ceoloide/switch_gateron_ks27_ks33",
        "ceoloide/rotary_encoder_ec11_ec12",
        "ceoloide/mounting_hole_plated",
        "ceoloide/mcu_nice_nano",
    ];

    #[tokio::test]
    async fn every_quick_option_matches_the_bundled_generator_schema_and_catalogue() {
        let generators = boardstudio_web_catalogue::catalogue::load_bundled_generators(false)
            .expect("bundled generators");
        for source in SOURCES {
            let schema = generator_parameter_schema(source.to_owned())
                .await
                .expect("generator schema");
            assert_eq!(
                available_options(source, &schema),
                quick_options_for(source).to_vec(),
                "{source} quick options must all exist in its schema"
            );
            assert!(
                generators.iter().any(|definition| definition
                    .generator
                    .as_ref()
                    .is_some_and(|generator| generator.source == source)),
                "{source} must be in the bundled catalogue"
            );
        }
    }

    #[tokio::test]
    async fn defaults_drive_the_pressed_state() {
        let generators = boardstudio_web_catalogue::catalogue::load_bundled_generators(false)
            .expect("bundled generators");
        let encoder = generators
            .iter()
            .find(|definition| {
                definition.generator.as_ref().is_some_and(|generator| {
                    generator.source == "ceoloide/rotary_encoder_ec11_ec12"
                })
            })
            .expect("EC11 generator");
        let schema = generator_parameter_schema("ceoloide/rotary_encoder_ec11_ec12".into())
            .await
            .expect("schema");
        assert_eq!(
            current_value(encoder, &schema, "include_momentary_switch_pads"),
            Some(Value::Bool(true))
        );
        let hole = generators
            .iter()
            .find(|definition| {
                definition
                    .generator
                    .as_ref()
                    .is_some_and(|generator| generator.source == "ceoloide/mounting_hole_plated")
            })
            .expect("plated hole generator");
        let schema = generator_parameter_schema("ceoloide/mounting_hole_plated".into())
            .await
            .expect("schema");
        assert!(values_selected(hole, &schema, &[("drill", Number(2.2))]));
        assert!(!values_selected(hole, &schema, &[("drill", Number(3.2))]));
        assert_eq!(
            quick_edits(&[("hotswap", Bool(true)), ("solder", Bool(false))]),
            BTreeMap::from([
                ("hotswap".to_owned(), Value::Bool(true)),
                ("solder".to_owned(), Value::Bool(false)),
            ])
        );
    }

    #[test]
    fn unknown_or_mismatched_parameters_are_not_offered() {
        let schema = BTreeMap::from([(
            "include_momentary_switch_pads".to_owned(),
            serde_json::json!({"type": "number"}),
        )]);
        assert!(available_options("ceoloide/rotary_encoder_ec11_ec12", &schema).is_empty());
        assert!(quick_options_for("ceoloide/unknown").is_empty());
    }
}
