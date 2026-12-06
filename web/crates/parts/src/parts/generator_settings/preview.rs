//! Guarded transient generator preview requests for one `GeneratorForm` owner.
use super::super::state::{GeneratorPreviewDraft, GeneratorPreviewStatus};
use super::{GeneratorFormContext, prepare_generator_candidate};
use crate::parts_generator_input::effective_value;
use boardstudio_model::model::PartDefinition;
use dioxus::prelude::*;
use serde_json::Value;
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

/// Local JSON edits plus the guarded preview request boundary of one form.
#[derive(Clone)]
pub(super) struct GeneratorPreview {
    pub(super) edits: Signal<BTreeMap<String, Value>>,
    pub(super) changed_parameters: Signal<BTreeSet<String>>,
    /// Starts a fresh guarded candidate preview for the full edit map.
    pub(super) request_preview: Callback<BTreeMap<String, Value>>,
    /// Records one parameter edit and re-requests the preview.
    pub(super) change_parameter: Callback<(String, Value)>,
    alive: Rc<Cell<bool>>,
    sequence: Rc<Cell<u64>>,
}

impl GeneratorPreview {
    /// Whether the owning form is still mounted.
    pub(super) fn is_alive(&self) -> bool {
        self.alive.get()
    }

    /// Retires every in-flight preview ticket so no stale result lands, then
    /// drops the local draft (after Apply).
    pub(super) fn reset(&self, mut store: Signal<Option<GeneratorPreviewDraft>>) {
        self.sequence.set(self.sequence.get().wrapping_add(1));
        let (mut edits, mut changed) = (self.edits, self.changed_parameters);
        store.set(None);
        edits.set(BTreeMap::new());
        changed.set(BTreeSet::new());
    }
}

/// Owns the edit drafts and the `alive`/`sequence` ticket guards for the async
/// candidate preview; `use_drop` retires every in-flight ticket on unmount.
pub(super) fn use_generator_preview(
    ctx: &GeneratorFormContext,
    ready_schema: Option<&BTreeMap<String, Value>>,
    definition: &PartDefinition,
) -> GeneratorPreview {
    let mut edits = use_signal(BTreeMap::<String, Value>::new);
    let mut changed_parameters = use_signal(BTreeSet::<String>::new);
    let sequence = use_hook(|| Rc::new(Cell::new(0_u64)));
    let alive = use_hook(|| Rc::new(Cell::new(true)));
    use_drop({
        let alive = alive.clone();
        let sequence = sequence.clone();
        move || {
            alive.set(false);
            sequence.set(sequence.get().wrapping_add(1));
        }
    });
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
    let callback_ctx = ctx.clone();
    let callback_schema = ready_schema.cloned();
    let preview_alive = alive.clone();
    let preview_sequence = sequence.clone();
    let request_preview = use_callback(move |next: BTreeMap<String, Value>| {
        let Some(schema) = callback_schema.clone() else {
            return;
        };
        edits.set(next.clone());
        callback_ctx.commit.clear_error();
        let request_owner = callback_ctx.owner.clone();
        let mut store = callback_ctx.store;
        let changed_keys = changed_parameters.peek().clone();
        store.set(Some(GeneratorPreviewDraft {
            owner: request_owner.clone(),
            definition: None,
            changed_parameters: changed_keys.clone(),
            status: GeneratorPreviewStatus::Pending,
        }));
        // Upload completion can request a preview before the new props render.
        let base = callback_ctx
            .runtime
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
        let ctx = callback_ctx.clone();
        let task = preview_sequence.clone();
        let alive = preview_alive.clone();
        let ticket = task.get().wrapping_add(1);
        task.set(ticket);
        spawn(async move {
            let result = prepare_generator_candidate(base, schema, next).await;
            if !alive.get() || task.get() != ticket || !ctx.is_current() {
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
    let store = ctx.store;
    use_effect(use_reactive((&ready_schema.cloned(),), move |(ready,)| {
        if ready.is_some() {
            request_preview.call(initial_parameters.clone());
        } else {
            let mut store = store;
            store.set(None);
        }
    }));
    GeneratorPreview {
        edits,
        changed_parameters,
        request_preview,
        change_parameter,
        alive,
        sequence,
    }
}
