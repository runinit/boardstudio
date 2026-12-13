//! Reusable declarative inspector field molecules and primitive input wrappers.
use crate::dom;
use crate::ui::{
    button::{Button, ButtonVariant},
    checkbox::{Checkbox, CheckboxState},
    combobox::{Combobox, ComboboxOption},
    field::{Field, FieldContent, FieldDescription, FieldError, FieldLabel, FieldVariant},
    icons::{ChevronDown, ChevronUp},
    input::InputType,
    input_group::{
        InputGroup, InputGroupAddon, InputGroupAddonAlign, InputGroupInput, InputGroupText,
    },
    label::Label,
    select::{Select, SelectOption},
    slider::Slider,
    switch::Switch,
};
use dioxus::prelude::*;
use std::rc::Rc;

/// A draft belongs to the owner and accepted value against which it was edited.
pub struct DraftField<'a, K> {
    pub owner: &'a K,
    pub accepted_baseline: &'a str,
    pub draft: &'a str,
}

impl<K: PartialEq> DraftField<'_, K> {
    fn dirty_for(&self, owner: &K) -> bool {
        self.owner == owner && self.draft != self.accepted_baseline
    }

    pub fn display_value<'a>(&'a self, owner: &K, accepted: &'a str) -> &'a str {
        if self.dirty_for(owner) {
            self.draft
        } else {
            accepted
        }
    }
}

/// Touch-target sizing shared by inspector controls on narrow/coarse-pointer viewports.
pub const TOUCH_CLS: &str =
    "max-[960px]:min-h-control-touch [@media(pointer:coarse)]:min-h-control-touch";
const SELECT_CLS: &str = "w-full max-[960px]:[&_[data-slot=select-trigger]]:min-h-control-touch [@media(pointer:coarse)]:[&_[data-slot=select-trigger]]:min-h-control-touch";
const COMBO_CLS: &str = "max-[960px]:[&_[data-slot=combobox-input]]:min-h-control-touch [@media(pointer:coarse)]:[&_[data-slot=combobox-input]]:min-h-control-touch";

/// Parse finite user numeric text and clamp to optional inclusive bounds.
pub fn parse_clamped_f64(raw: &str, min: Option<f64>, max: Option<f64>) -> Option<f64> {
    let mut v = raw.trim().parse::<f64>().ok().filter(|v| v.is_finite())?;
    if let Some(lo) = min {
        v = v.max(lo);
    }
    if let Some(hi) = max {
        v = v.min(hi);
    }
    Some(v)
}

/// Format finite floats concisely without trailing fractional zeros.
pub fn format_numeric(value: f64, precision: usize) -> String {
    if !value.is_finite() {
        return String::new();
    }
    let text = format!("{:.precision$}", if value == 0.0 { 0.0 } else { value });
    if text.contains('.') {
        let trimmed = text.trim_end_matches('0').trim_end_matches('.');
        if trimmed == "-0" {
            "0".into()
        } else {
            trimmed.into()
        }
    } else {
        text
    }
}

struct CommitFieldSpec {
    r#type: InputType,
    draft_owner: Option<String>,
    accepted: String,
    placeholder: Option<String>,
    aria_label: Option<String>,
    disabled_reason: Option<String>,
    description: Option<String>,
    unit: Option<String>,
    min: Option<String>,
    max: Option<String>,
    step: Option<String>,
    spinner: Option<NumericSpinner>,
    error: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
struct NumericSpinner {
    step: f64,
    min: Option<f64>,
    max: Option<f64>,
    precision: Option<usize>,
}

impl NumericSpinner {
    fn next(self, raw: &str, direction: f64) -> Option<String> {
        let current = parse_clamped_f64(raw, self.min, self.max)?;
        let format = |value: f64| {
            self.precision.map_or_else(
                || value.to_string(),
                |precision| format_numeric(value, precision),
            )
        };
        let stepped = format(current + direction * self.step);
        let clamped = parse_clamped_f64(&stepped, self.min, self.max)?;
        let next = format(clamped);
        (next != format(current)).then_some(next)
    }
}

fn step_direction(key: Key) -> Option<f64> {
    match key {
        Key::ArrowUp => Some(1.0),
        Key::ArrowDown => Some(-1.0),
        _ => None,
    }
}

#[component]
fn NumberSteppers(
    id: String,
    label: String,
    value: String,
    spinner: NumericSpinner,
    #[props(default)] disabled: bool,
    on_step: EventHandler<String>,
) -> Element {
    rsx! {
        div { class: "od-number-steppers",
            for (direction, name) in [(1.0, "Increase"), (-1.0, "Decrease")] {
                {
                    let next = spinner.next(&value, direction);
                    rsx! {
                        button {
                            r#type: "button",
                            aria_label: "{name} {label}",
                            aria_controls: "{id}",
                            disabled: disabled || next.is_none(),
                            // Keep an edited value from committing on blur before the step.
                            onmousedown: move |event| event.prevent_default(),
                            onclick: move |_| {
                                if let Some(next) = next.clone() {
                                    on_step.call(next);
                                }
                            },
                            if direction > 0.0 { ChevronUp {} } else { ChevronDown {} }
                        }
                    }
                }
            }
        }
    }
}

/// Attempt a commit: no-op when pristine or stale epoch (Enter already committed
/// and cleared dirty, so a trailing blur is ignored); refuse invalid text or commit valid.
#[derive(Clone, Copy)]
struct CommitState {
    dirty_epoch: Signal<Option<u64>>,
    focused: Signal<bool>,
    failed_epoch: Signal<Option<u64>>,
}

fn attempt_commit(
    mut state: CommitState,
    draft: Signal<(u64, String)>,
    epoch: u64,
    validate: &dyn Fn(&str) -> Option<String>,
    mut commit: impl FnMut(String),
) {
    if state.dirty_epoch.replace(None) != Some(epoch) {
        state.focused.set(false);
        return;
    }
    state.focused.set(false);
    let (draft_epoch, current_draft) = draft.peek().clone();
    if draft_epoch != epoch {
        return;
    }
    if validate(&current_draft).is_some() {
        state.failed_epoch.set(Some(epoch));
    } else {
        state.failed_epoch.set(None);
        commit(current_draft);
    }
}

/// Revert an edit: restore the accepted text and clear dirty/error/focus.
fn revert_commit(
    mut state: CommitState,
    mut draft: Signal<(u64, String)>,
    epoch: u64,
    accepted: &str,
) {
    draft.set((epoch, accepted.to_owned()));
    state.dirty_epoch.set(None);
    state.failed_epoch.set(None);
    state.focused.set(false);
}

fn use_commit_field_state(
    id: &str,
    accepted: &str,
    owner: Option<&str>,
) -> (CommitState, Signal<(u64, String)>, u64) {
    let focused = use_signal(|| false);
    let draft = use_signal(|| (0u64, accepted.to_owned()));
    let dirty_epoch = use_signal(|| None::<u64>);
    let failed_epoch = use_signal(|| None::<u64>);
    let last_key = use_hook(|| {
        std::rc::Rc::new(std::cell::RefCell::new((
            id.to_owned(),
            accepted.to_owned(),
            0u64,
            owner.map(str::to_owned),
        )))
    });
    let epoch = {
        let mut prev = last_key.borrow_mut();
        if prev.0 != id || prev.1 != accepted || prev.3.as_deref() != owner {
            let current_owner = owner.map(str::to_owned);
            let draft_text = draft.peek().1.clone();
            let preserve = owner.is_some()
                && prev.0 == id
                && *dirty_epoch.peek() == Some(prev.2)
                && DraftField {
                    owner: &prev.3,
                    accepted_baseline: &prev.1,
                    draft: &draft_text,
                }
                .dirty_for(&current_owner)
                // A draft that already equals the incoming accepted value is clean:
                // there is nothing left to preserve even though it differed from
                // the previous baseline, and the stale dirty marker must not cause
                // a wasted commit on the next blur/Enter.
                && draft_text.as_str() != accepted;
            if !preserve {
                prev.2 += 1;
            }
            prev.3 = current_owner;
            prev.0 = id.to_owned();
            prev.1 = accepted.to_owned();
        }
        prev.2
    };
    (
        CommitState {
            dirty_epoch,
            focused,
            failed_epoch,
        },
        draft,
        epoch,
    )
}

/// Shared Enter/blur-commit row: `dirty_epoch` makes blur after Enter a no-op, refused
/// input keeps the draft with an inline `FieldError`, and `Escape` reverts.
fn commit_field_row(
    id: String,
    label: String,
    spec: CommitFieldSpec,
    validate: impl Fn(&str) -> Option<String> + Clone + 'static,
    on_commit_text: EventHandler<String>,
) -> Element {
    let (state, mut draft, epoch) =
        use_commit_field_state(&id, &spec.accepted, spec.draft_owner.as_deref());
    let mut focused = state.focused;
    let mut dirty_epoch = state.dirty_epoch;
    let mut failed_epoch = state.failed_epoch;
    let accepted = spec.accepted.clone();
    let focus_value = accepted.clone();
    let escape_value = accepted.clone();
    let validate_change = validate.clone();
    let validate_blur = validate.clone();
    let error_id = format!("{id}-error");
    let current_draft = if failed_epoch() == Some(epoch) || focused() {
        Some(draft())
    } else {
        None
    };
    let internal = (failed_epoch() == Some(epoch))
        .then_some(())
        .and_then(|()| current_draft.as_ref().filter(|(e, _)| *e == epoch))
        .and_then(|(_, text)| validate(text));
    let has_internal_error = internal.is_some();
    let commit = on_commit_text;
    let on_input = move |e: FormEvent| {
        focused.set(true);
        dirty_epoch.set(Some(epoch));
        draft.set((epoch, e.value()));
    };
    let on_change = move |_| {
        attempt_commit(state, draft, epoch, &validate_change, |next| {
            commit.call(next)
        });
    };
    let on_focus = move |_| {
        if *failed_epoch.peek() != Some(epoch) {
            draft.set((epoch, focus_value.clone()));
            dirty_epoch.set(None);
            failed_epoch.set(None);
        } else {
            dirty_epoch.set(Some(epoch));
        }
        focused.set(true);
    };
    let on_blur = move |_| {
        attempt_commit(state, draft, epoch, &validate_blur, |next| {
            commit.call(next)
        });
    };
    let on_step = use_callback({
        let accepted = accepted.clone();
        move |next: String| {
            revert_commit(state, draft, epoch, &accepted);
            commit.call(next);
        }
    });
    let validate_enter = validate;
    let on_key = move |e: KeyboardEvent| match e.key() {
        Key::Enter => {
            e.prevent_default();
            attempt_commit(state, draft, epoch, &validate_enter, |next| {
                commit.call(next)
            });
        }
        Key::Escape => {
            e.prevent_default();
            revert_commit(state, draft, epoch, &escape_value);
        }
        key => {
            if let (Some(spinner), Some(direction)) = (spec.spinner, step_direction(key)) {
                e.prevent_default();
                let current = draft.peek();
                let raw =
                    if *dirty_epoch.peek() == Some(epoch) || *failed_epoch.peek() == Some(epoch) {
                        &current.1
                    } else {
                        &escape_value
                    };
                let next = spinner.next(raw, direction);
                drop(current);
                if let Some(next) = next {
                    on_step.call(next);
                }
            }
        }
    };
    let message = spec.error.clone().or(internal);
    let failed = message.is_some();
    let shown = if has_internal_error || focused() {
        current_draft
            .filter(|(e, _)| *e == epoch)
            .map_or(accepted, |(_, text)| text)
    } else {
        accepted
    };
    let disabled = spec.disabled_reason.is_some();
    let help = spec.disabled_reason.or(spec.description);
    let input_label = spec.aria_label.unwrap_or_else(|| label.clone());
    rsx! {
        Field { invalid: failed, disabled, class: "gap-1 min-w-0",
            FieldLabel { html_for: id.clone(), "{label}" }
            InputGroup { class: spec.spinner.map(|_| "od-number-spinner".to_owned()),
                InputGroupInput {
                    id: id.clone(), r#type: spec.r#type, class: TOUCH_CLS, value: "{shown}", disabled,
                    placeholder: spec.placeholder, min: spec.min, max: spec.max, step: spec.step,
                    aria_label: input_label.clone(),
                    aria_invalid: failed.then_some(true),
                    aria_describedby: message.as_ref().map(|_| error_id.clone()),
                    oninput: on_input,
                    attributes: vec![
                        dioxus::events::onchange(on_change),
                        dioxus::events::onfocus(on_focus),
                        dioxus::events::onblur(on_blur),
                        dioxus::events::onkeydown(on_key),
                    ],
                }
                if let Some(u) = spec.unit { InputGroupAddon { align: InputGroupAddonAlign::InlineEnd, InputGroupText { "{u}" } } }
                if let Some(spinner) = spec.spinner {
                    NumberSteppers { id, label: input_label, value: shown, spinner, disabled, on_step }
                }
            }
            if let Some(help) = help { FieldDescription { "{help}" } }
            if let Some(reason) = message { div { id: error_id, FieldError { "{reason}" } } }
        }
    }
}

/// Stateless declarative numeric commit molecule (Enter/blur parse+clamp, Escape revert).
#[component]
pub fn NumericField(
    label: String,
    #[props(into, optional)] unit: Option<String>,
    value: f64,
    #[props(default)] min: Option<f64>,
    #[props(default)] max: Option<f64>,
    #[props(default)] step: Option<f64>,
    #[props(default = 3)] precision: usize,
    /// Preserve in-progress text across accepted changes for this owner.
    #[props(into, optional)]
    draft_owner: Option<String>,
    #[props(into, optional)] placeholder: Option<String>,
    #[props(default)] mixed: bool,
    #[props(into, optional)] disabled_reason: Option<String>,
    #[props(into, optional)] id: Option<String>,
    #[props(into, optional)] aria_label: Option<String>,
    #[props(into, optional)] description: Option<String>,
    #[props(into, optional)] error: Option<String>,
    on_commit: EventHandler<f64>,
) -> Element {
    let id = id.unwrap_or_else(|| format!("inspector-num-{}", dioxus::core::current_scope_id().0));
    let accepted = if mixed || !value.is_finite() {
        String::new()
    } else {
        format_numeric(value, precision)
    };
    let validate = move |raw: &str| {
        parse_clamped_f64(raw, min, max)
            .is_none()
            .then(|| "Enter a valid number.".to_owned())
    };
    commit_field_row(
        id,
        label,
        CommitFieldSpec {
            draft_owner,
            r#type: InputType::Number,
            accepted,
            placeholder: placeholder.or_else(|| mixed.then(|| "Mixed".to_owned())),
            aria_label,
            disabled_reason,
            description,
            error,
            unit,
            min: min.map(|v| format_numeric(v, precision)),
            max: max.map(|v| format_numeric(v, precision)),
            step: step
                .map(|v| format_numeric(v, precision))
                .or_else(|| Some("any".to_owned())),
            spinner: Some(NumericSpinner {
                step: step
                    .filter(|step| step.is_finite() && *step > 0.0)
                    .unwrap_or(1.0),
                min,
                max,
                precision: Some(precision),
            }),
        },
        validate,
        EventHandler::new(move |raw: String| {
            if let Some(next) = parse_clamped_f64(&raw, min, max)
                && (mixed || (next - value).abs() > f64::EPSILON)
            {
                on_commit.call(next);
            }
        }),
    )
}

/// Snap a slider position onto the `step` grid and clamp into `[min, max]`.
/// Non-finite positions settle on `min`; a non-positive step only clamps.
/// Mirrors the arrow/Home/End/PageUp/PageDown rounding the slider primitives
/// apply so previewed, committed, and displayed values always agree.
pub fn clamp_slider_value(raw: f64, min: f64, max: f64, step: f64) -> f64 {
    let clamped = if raw.is_finite() {
        raw.clamp(min, max)
    } else if raw > 0.0 {
        max
    } else {
        min
    };
    if step.is_finite() && step > 0.0 {
        ((clamped / step).round() * step).clamp(min, max)
    } else {
        clamped
    }
}

/// One continuous slider scrub: `None` while the field matches the committed
/// value, `Some(draft)` from the first previewed move until commit/cancel.
/// `armed` stays true even if the drag returns to the committed baseline so
/// release or Escape still notifies the controller to clear `scrub_active` and
/// restore renderer supersampling.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrubSession {
    draft: Option<f64>,
    armed: bool,
}

impl ScrubSession {
    /// Preview `value` against `committed`; returns true when the visible
    /// draft changed (a new preview frame is due).
    pub fn preview(&mut self, value: f64, committed: f64) -> bool {
        let next = (value != committed).then_some(value);
        let changed = self.draft != next;
        self.draft = next;
        if changed {
            self.armed = true;
        }
        changed
    }

    /// Whether a scrub has dispatched at least one preview since the last
    /// commit or cancel (including when dragged back onto the baseline).
    pub fn is_armed(&self) -> bool {
        self.armed
    }

    /// Take the scrub value for a single commit; `None` commits nothing.
    pub fn commit(&mut self) -> Option<f64> {
        self.armed = false;
        self.draft.take()
    }

    /// Drop the scrub; returns true when a preview was active (even if
    /// returned to baseline) and the caller must disarm/revert it.
    pub fn cancel(&mut self) -> bool {
        let had_draft = self.draft.take().is_some();
        let was_armed = std::mem::replace(&mut self.armed, false);
        had_draft || was_armed
    }

    /// The value the controls display: the scrub draft over the committed one.
    pub fn display(&self, committed: f64) -> f64 {
        self.draft.unwrap_or(committed)
    }
}

/// Continuous parametric slider: a [`Slider`] for scrubbing plus the existing
/// [`NumericField`] for exact direct entry, sharing one [`ScrubSession`].
///
/// Pointer drags and arrow/Home/End/PageUp/PageDown keys preview through
/// `on_preview` without committing; pointer release, `Enter`, or focus leaving
/// the field commits the scrub exactly once through `on_commit`; `Escape`
/// reverts through `on_cancel` (fired only while a scrub is dirty).
/// Numeric entry commits through `on_commit` on `Enter`/blur. Zero
/// `Closure::wrap`/`.forget()`; DOM access stays behind [`crate::dom`].
#[component]
pub fn ParametricSliderField(
    label: String,
    #[props(into, optional)] unit: Option<String>,
    value: f64,
    min: f64,
    #[props(default = 100.0)] max: f64,
    #[props(default = 1.0)] step: f64,
    #[props(default = 3)] precision: usize,
    #[props(into, optional)] disabled_reason: Option<String>,
    #[props(into, optional)] id: Option<String>,
    #[props(into, optional)] aria_label: Option<String>,
    #[props(into, optional)] description: Option<String>,
    on_preview: EventHandler<f64>,
    on_commit: EventHandler<f64>,
    on_cancel: EventHandler<()>,
) -> Element {
    let disabled = disabled_reason.is_some();
    let mut session = use_signal(ScrubSession::default);
    let mut escape_guard = use_signal(|| None::<crate::DomEventListener>);
    let container = use_hook(|| Rc::new(std::cell::RefCell::new(None::<dom::Element>)));
    let shown = session().display(value);
    let slider_label = aria_label
        .clone()
        .unwrap_or_else(|| format!("{label} slider"));
    let do_commit = use_callback(move |_| {
        let (next, was_armed) = session.with_mut(|session| {
            let armed = session.is_armed();
            (session.commit(), armed)
        });
        if let Some(next) = next {
            on_commit.call(next);
        } else if was_armed {
            // Dragged back to baseline: disarm controller & restore SSAA without committing.
            on_cancel.call(());
        }
    });
    let do_cancel = use_callback(move |_| {
        if session.with_mut(|session| session.cancel()) {
            on_cancel.call(());
        }
    });
    let dirty = session().is_armed();
    use_effect(use_reactive((&dirty,), move |(dirty,)| {
        escape_guard.set(
            dirty
                .then(|| dom::on_escape_key(move || do_cancel.call(())))
                .flatten(),
        );
    }));
    let mounted_container = container.clone();
    rsx! {
        div {
            class: "gap-1 min-w-0",
            onmounted: move |data| {
                *mounted_container.borrow_mut() = dom::mounted_element(&data);
            },
            onfocusout: move |event: FocusEvent| {
                // Commit a scrub only when focus truly leaves the field; moves
                // between the slider thumb and the numeric input keep it alive.
                let outside = dom::focus_related_target(&event).is_none_or(|next| {
                    container
                        .borrow()
                        .as_ref()
                        .is_none_or(|root| !dom::contains(root, &next))
                });
                if outside {
                    do_commit.call(());
                }
            },
            onpointerup: move |_| do_commit.call(()),
            onpointercancel: move |_| do_commit.call(()),
            onkeydown: move |event: KeyboardEvent| {
                match event.key() {
                    Key::Enter => do_commit.call(()),
                    Key::Escape => {
                        event.prevent_default();
                        do_cancel.call(());
                    }
                    _ => {}
                }
            },
            Slider {
                label: slider_label,
                min,
                max,
                step,
                value: Some(shown),
                disabled,
                on_value_change: move |position: f64| {
                    let next = clamp_slider_value(position, min, max, step);
                    if session.with_mut(|session| session.preview(next, value))
                    {
                        on_preview.call(next);
                    }
                },
            }
            NumericField {
                label: label.clone(),
                unit,
                value: shown,
                min: Some(min),
                max: Some(max),
                step: Some(step),
                precision,
                disabled_reason,
                id,
                aria_label,
                description,
                on_commit: move |next: f64| {
                    session.with_mut(|session| {
                        session.commit();
                    });
                    on_commit.call(next);
                },
            }
        }
    }
}

/// Numeric draft whose owner applies it together with other fields.
#[component]
pub(crate) fn NumericDraftField(
    id: String,
    label: String,
    value: String,
    on_value_change: EventHandler<String>,
) -> Element {
    let spinner = NumericSpinner {
        step: 1.0,
        min: None,
        max: None,
        precision: None,
    };
    let current = value.clone();
    rsx! {
        Field { class: "gap-1 min-w-0",
            FieldLabel { html_for: id.clone(), "{label}" }
            InputGroup { class: "od-number-spinner",
                InputGroupInput {
                    id: id.clone(), r#type: InputType::Number, class: TOUCH_CLS, value: value.clone(), step: "any",
                    oninput: move |event: FormEvent| on_value_change.call(event.value()),
                    attributes: vec![dioxus::events::onkeydown(move |event: KeyboardEvent| {
                        if let Some(direction) = step_direction(event.key()) {
                            event.prevent_default();
                            if let Some(next) = spinner.next(&current, direction) {
                                on_value_change.call(next);
                            }
                        }
                    })],
                }
                NumberSteppers { id, label, value, spinner, on_step: on_value_change }
            }
        }
    }
}

/// Stateless single-line text commit molecule (Enter/blur trim+commit, Escape revert).
#[component]
pub fn TextCommitField(
    label: String,
    value: String,
    #[props(default = false)] allow_empty: bool,
    #[props(into, optional)] placeholder: Option<String>,
    #[props(into, optional)] disabled_reason: Option<String>,
    #[props(into, optional)] id: Option<String>,
    #[props(into, optional)] aria_label: Option<String>,
    #[props(into, optional)] error: Option<String>,
    on_commit: EventHandler<String>,
) -> Element {
    let id = id.unwrap_or_else(|| format!("inspector-text-{}", dioxus::core::current_scope_id().0));
    let current = value.clone();
    let validate = move |raw: &str| {
        (!allow_empty && raw.trim().is_empty()).then(|| "This field is required.".to_owned())
    };
    commit_field_row(
        id,
        label,
        CommitFieldSpec {
            draft_owner: None,
            r#type: InputType::Text,
            accepted: value,
            placeholder,
            aria_label,
            disabled_reason,
            description: None,
            unit: None,
            min: None,
            max: None,
            step: None,
            spinner: None,
            error,
        },
        validate,
        EventHandler::new(move |raw: String| {
            let next = raw.trim().to_owned();
            if (allow_empty || !next.is_empty()) && next != current {
                on_commit.call(next);
            }
        }),
    )
}

/// Non-generic choice selector body (`Select` up to 12 options, filterable `Combobox` above)
/// so generic callers compile zero RSX/hook codegen per `T`.
#[component]
pub fn SelectFieldView(
    label: String,
    selected_index: Option<usize>,
    labels: Rc<[String]>,
    #[props(into, optional)] placeholder: Option<String>,
    #[props(into, optional)] disabled_reason: Option<String>,
    #[props(into, optional)] id: Option<String>,
    #[props(into, optional)] aria_label: Option<String>,
    #[props(default)] disabled: bool,
    #[props(default)] hide_label: bool,
    on_select_index: EventHandler<usize>,
) -> Element {
    let id =
        id.unwrap_or_else(|| format!("inspector-select-{}", dioxus::core::current_scope_id().0));
    let disabled = disabled || disabled_reason.is_some();
    let long = labels.len() > 12;
    let mut combobox_open = use_signal(|| false);
    let visible_options = if long && !combobox_open() {
        let index = selected_index.unwrap_or(labels.len()).min(labels.len());
        index..(index + 1).min(labels.len())
    } else {
        0..labels.len()
    };
    let has_match = selected_index.is_some();
    let selected_key = selected_index.map(|index| index.to_string());
    let current = use_memo(use_reactive((&selected_key,), |(s,)| s));
    let name = aria_label.unwrap_or_else(|| label.clone());
    let empty_placeholder = (!has_match).then(|| placeholder.clone()).flatten();
    let offset = usize::from(empty_placeholder.is_some());
    // Unmatched values render a disabled placeholder option under a sentinel key
    // that can never collide with a positional index key nor decode to a commit.
    const PLACEHOLDER_KEY: &str = "__unmatched__";
    let decode = move |next: Option<String>| {
        if let Some(index) = next.and_then(|key| key.parse::<usize>().ok()) {
            on_select_index.call(index);
        }
    };
    rsx! {
        Field { class: "gap-1.5 min-w-0", disabled,
            FieldLabel { html_for: id.clone(), class: if hide_label { "sr-only" } else { "" }, "{label}" }
            if long {
                Combobox {
                    id, class: COMBO_CLS, aria_label: name.clone(), list_aria_label: name,
                    placeholder: placeholder.unwrap_or_default(), value: Some(current.into()), disabled,
                    on_value_change: decode,
                    on_open_change: move |open| combobox_open.set(open),
                    for index in visible_options {
                        ComboboxOption { key: "{index}", class: TOUCH_CLS, index, value: index.to_string(), text_value: labels[index].clone(), "{labels[index]}" }
                    }
                }
            } else {
                Select {
                    id, class: SELECT_CLS, aria_label: name, value: Some(current.into()), disabled,
                    on_value_change: decode,
                    if let Some(text) = empty_placeholder {
                        SelectOption { class: TOUCH_CLS, index: 0usize, value: PLACEHOLDER_KEY.to_owned(), disabled: true, text_value: text.clone(), "{text}" }
                    }
                    for (index, t) in labels.iter().enumerate() {
                        SelectOption { class: TOUCH_CLS, index: index + offset, value: index.to_string(), text_value: t.clone(), "{t}" }
                    }
                }
            }
            if let Some(reason) = disabled_reason { FieldDescription { "{reason}" } }
        }
    }
}

/// Declarative choice selector (`Select` up to 12 options, filterable `Combobox` above).
///
/// The generic `T` never reaches RSX or `dioxus_primitives`: options are resolved to
/// positional indices and delegated to [`SelectFieldView`].
#[component]
pub fn SelectField<T: Clone + PartialEq + 'static>(
    label: String,
    value: T,
    options: Vec<(T, String)>,
    #[props(into, optional)] placeholder: Option<String>,
    #[props(into, optional)] disabled_reason: Option<String>,
    #[props(into, optional)] id: Option<String>,
    #[props(into, optional)] aria_label: Option<String>,
    #[props(default)] disabled: bool,
    #[props(default)] hide_label: bool,
    on_commit: EventHandler<T>,
) -> Element {
    let selected_index = options
        .iter()
        .position(|(candidate, _)| *candidate == value);
    let (values, labels): (Vec<T>, Vec<String>) = options.into_iter().unzip();
    SelectFieldView(SelectFieldViewProps {
        label,
        selected_index,
        labels: labels.into(),
        placeholder,
        disabled_reason,
        id,
        aria_label,
        disabled,
        hide_label,
        on_select_index: EventHandler::new(move |index: usize| {
            if let Some(next) = values.get(index).cloned() {
                on_commit.call(next);
            }
        }),
    })
}

/// Declarative boolean toggle molecule.
#[component]
pub fn ToggleField(
    label: String,
    checked: bool,
    #[props(into, optional)] description: Option<String>,
    #[props(into, optional)] disabled_reason: Option<String>,
    #[props(into, optional)] id: Option<String>,
    #[props(into, optional)] aria_label: Option<String>,
    on_commit: EventHandler<bool>,
) -> Element {
    let id =
        id.unwrap_or_else(|| format!("inspector-toggle-{}", dioxus::core::current_scope_id().0));
    let disabled = disabled_reason.is_some();
    rsx! {
        CheckboxField {
            id, label, checked: if checked { CheckboxState::Checked } else { CheckboxState::Unchecked },
            disabled, aria_label, description: disabled_reason.or(description),
            on_checked_change: move |next: CheckboxState| on_commit.call(bool::from(next)),
        }
    }
}

/// A labeled switch for an immediately applied view setting.
#[component]
pub fn SwitchField(label: String, checked: bool, on_commit: EventHandler<bool>) -> Element {
    let id = use_hook(|| format!("inspector-switch-{}", dioxus::core::current_scope_id().0));
    rsx! {
        Field { variant: FieldVariant::Horizontal,
            FieldLabel { html_for: id.clone(), "{label}" }
            Switch { id, checked: Some(checked), on_checked_change: on_commit }
        }
    }
}

#[derive(Default)]
struct TextFieldSpec {
    r#type: InputType,
    description: Option<String>,
    error: Option<String>,
    disabled: bool,
    readonly: bool,
    aria_label: Option<String>,
    placeholder: Option<String>,
    maxlength: Option<String>,
    class: Option<String>,
    control_class: Option<String>,
    aria_invalid: Option<bool>,
    message_id: Option<String>,
    plain_label: bool,
}

struct TextFieldEvents {
    oninput: EventHandler<FormEvent>,
    onblur: EventHandler<FocusEvent>,
    onkeydown: EventHandler<KeyboardEvent>,
}

fn text_input_row(
    id: String,
    label: String,
    value: String,
    s: TextFieldSpec,
    ev: TextFieldEvents,
) -> Element {
    let message_id = s.message_id.unwrap_or_else(|| format!("{id}-message"));
    let has_error = s.error.is_some();
    let mut extra = vec![
        dioxus::events::onblur(move |e| ev.onblur.call(e)),
        dioxus::events::onkeydown(move |e| ev.onkeydown.call(e)),
    ];
    if let Some(ml) = s.maxlength {
        extra.push(Attribute::new("maxlength", ml.as_str(), None, false));
    }
    rsx! {
        Field { invalid: has_error, disabled: s.disabled, class: s.class.as_deref().unwrap_or("gap-1 min-w-0"),
            if s.plain_label { Label { html_for: id.clone(), "{label}" } } else { FieldLabel { html_for: id.clone(), "{label}" } }
            InputGroup { class: s.control_class.clone(),
                InputGroupInput {
                    id,
                    r#type: s.r#type,
                    class: s.control_class.as_deref().unwrap_or(TOUCH_CLS),
                    value: "{value}",
                    disabled: s.disabled, readonly: s.readonly, placeholder: s.placeholder,
                    aria_label: s.aria_label,
                    aria_invalid: has_error.then_some(true).or(s.aria_invalid),
                    aria_describedby: has_error.then(|| message_id.clone()),
                    oninput: move |e| ev.oninput.call(e), attributes: extra,
                }
            }
            if let Some(desc) = s.description { FieldDescription { "{desc}" } }
            if let Some(err) = s.error { div { id: message_id, FieldError { "{err}" } } }
        }
    }
}

#[component]
pub fn TextField(
    id: String,
    label: String,
    value: String,
    oninput: EventHandler<FormEvent>,
    #[props(default)] r#type: InputType,
    #[props(default)] description: Option<String>,
    #[props(default)] error: Option<String>,
    #[props(default)] disabled: bool,
    #[props(into, optional)] aria_label: Option<String>,
    #[props(into, optional)] placeholder: Option<String>,
    #[props(default)] readonly: bool,
    #[props(default)] maxlength: Option<String>,
    #[props(into, optional)] class: Option<String>,
    #[props(into, optional)] control_class: Option<String>,
    #[props(default)] plain_label: bool,
    #[props(default = Some(false))] aria_invalid: Option<bool>,
    #[props(into, optional)] message_id: Option<String>,
    #[props(default)] onblur: EventHandler<FocusEvent>,
    #[props(default)] onkeydown: EventHandler<KeyboardEvent>,
) -> Element {
    text_input_row(
        id,
        label,
        value,
        TextFieldSpec {
            r#type,
            description,
            error,
            disabled,
            readonly,
            aria_label,
            placeholder,
            maxlength,
            class,
            control_class,
            aria_invalid,
            message_id,
            plain_label,
        },
        TextFieldEvents {
            oninput,
            onblur,
            onkeydown,
        },
    )
}

#[component]
pub fn TextareaField(
    label: String,
    value: String,
    oninput: EventHandler<FormEvent>,
    #[props(default)] aria_label: Option<String>,
    #[props(default)] disabled: bool,
    #[props(default = 3)] rows: u8,
    #[props(default = true)] spellcheck: bool,
    #[props(default)] placeholder: Option<String>,
    #[props(default)] error: Option<String>,
    #[props(default)] description: Option<String>,
) -> Element {
    let id = format!("inspector-textarea-{}", dioxus::core::current_scope_id().0);
    let message_id = format!("{id}-message");
    let has_error = error.is_some();
    let described_by = has_error.then(|| message_id.clone());
    rsx! {
        Field { invalid: has_error, disabled, class: "gap-1.5 min-w-0",
            FieldLabel { html_for: id.clone(), "{label}" }
            textarea { id, class: "text-foreground placeholder:text-muted-foreground flex min-h-control w-full min-w-0 rounded-md bg-field px-3 py-2 text-base md:text-sm", rows: rows as i64, spellcheck, value: "{value}", disabled, aria_label, placeholder, aria_invalid: has_error, aria_describedby: described_by, oninput: move |e| oninput.call(e) }
            if let Some(description) = description { FieldDescription { "{description}" } }
            if let Some(error) = error { div { id: message_id, FieldError { "{error}" } } }
        }
    }
}

#[component]
pub fn CheckboxField(
    id: String,
    label: String,
    checked: CheckboxState,
    on_checked_change: EventHandler<CheckboxState>,
    #[props(default)] description: Option<String>,
    #[props(default)] error: Option<String>,
    #[props(default)] disabled: bool,
    #[props(into, optional)] aria_label: Option<String>,
    #[props(default)] inline: bool,
) -> Element {
    let cb = rsx! { Checkbox { id: id.clone(), aria_label, checked: Some(checked), disabled, on_checked_change } };
    if inline {
        return rsx! { Label { html_for: id, {cb} "{label}" } };
    }
    rsx! {
        Field { variant: FieldVariant::Horizontal, invalid: error.is_some(), disabled, class: "items-center", {cb}
            FieldContent {
                FieldLabel { html_for: id, class: "max-[760px]:min-h-control-touch", "{label}" }
                if let Some(description) = description { FieldDescription { "{description}" } }
                if let Some(error) = error { FieldError { "{error}" } }
            }
        }
    }
}

/// Returns true when `raw` is an exact `#RRGGBB` ASCII hex color string.
pub fn is_valid_hex_color(raw: &str) -> bool {
    raw.len() == 7 && raw.starts_with('#') && raw[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn normalized_hex_color(raw: &str) -> String {
    if is_valid_hex_color(raw) {
        raw.to_ascii_lowercase()
    } else {
        "#000000".to_owned()
    }
}

/// Props for [`ColorSwatchPicker`].
#[derive(Props, Clone, PartialEq)]
pub struct ColorSwatchPickerProps {
    pub label: String,
    pub value: String,
    pub swatches: Vec<(String, String)>,
    #[props(into, optional)]
    pub id: Option<String>,
    #[props(into, optional)]
    pub aria_label: Option<String>,
    #[props(into, optional)]
    pub custom_aria_label: Option<String>,
    #[props(default)]
    pub disabled: bool,
    pub on_select: EventHandler<String>,
}

/// Reusable palette-swatch + custom-color picker row.
///
/// Palette buttons stay mounted as selection changes so keyboard focus stays
/// on the activated chip. The `+` chip opens a hidden native color input.
#[component]
pub fn ColorSwatchPicker(props: ColorSwatchPickerProps) -> Element {
    let base_id = props
        .id
        .unwrap_or_else(|| format!("inspector-swatch-{}", dioxus::core::current_scope_id().0));
    let input_id = format!("{base_id}-custom");
    let custom_button_id = format!("{base_id}-custom-button");
    let group_label = props.aria_label.unwrap_or_else(|| props.label.clone());
    let custom_label = props
        .custom_aria_label
        .unwrap_or_else(|| format!("Custom {}", props.label));
    let mut color_input = use_signal(|| None::<crate::dom::Element>);
    let mut return_focus = use_signal(|| None::<String>);
    use_effect({
        let custom_button_id = custom_button_id.clone();
        move || {
            let Some(id) = return_focus() else { return };
            return_focus.set(None);
            // A palette change can move the focused button or remove its color.
            // Restore only when the browser has lost focus during that update.
            if crate::dom::document_active_element()
                .is_some_and(|active| crate::dom::tag_name(&active) == "BODY")
                && let Some(button) = crate::dom::get_element_by_id(&id)
                    .or_else(|| crate::dom::get_element_by_id(&custom_button_id))
            {
                crate::dom::focus(&button);
            }
        }
    });
    let current_value = props.value;
    let last_custom = use_hook(|| {
        std::rc::Rc::new(std::cell::RefCell::new((
            current_value.clone(),
            current_value.clone(),
        )))
    });
    {
        let mut state = last_custom.borrow_mut();
        if !state.0.eq_ignore_ascii_case(&current_value) {
            state.0 = current_value.clone();
            state.1 = current_value.clone();
        }
    }
    let any_swatch_active = props
        .swatches
        .iter()
        .any(|(hex, _)| hex.eq_ignore_ascii_case(&current_value));
    let mut swatch_occurrences = std::collections::HashMap::new();
    let swatches = props.swatches.into_iter().map(|(hex, label)| {
        let identity = hex.to_ascii_lowercase();
        let occurrence = swatch_occurrences.entry(identity.clone()).or_insert(0);
        let id = format!("{base_id}-{identity}-{occurrence}");
        *occurrence += 1;
        (id, hex, label)
    });
    let custom_active = !any_swatch_active && is_valid_hex_color(&current_value);
    let picker_value = normalized_hex_color(&current_value);
    let commit_custom = {
        let on_select = props.on_select;
        let last_custom = last_custom.clone();
        move |next: String| {
            if !is_valid_hex_color(&next) {
                return;
            }
            let normalized = next.to_ascii_lowercase();
            {
                let mut state = last_custom.borrow_mut();
                if state.1.eq_ignore_ascii_case(&normalized) {
                    return;
                }
                state.1 = normalized.clone();
            }
            on_select.call(normalized);
        }
    };
    let commit_custom_input = commit_custom.clone();
    let commit_custom_change = commit_custom;

    rsx! {
        Field { class: "gap-1.5 min-w-0", disabled: props.disabled,
            FieldLabel { html_for: input_id.clone(), "{props.label}" }
            div {
                class: "od-swatch-row [&_.od-swatch]:relative [&_.od-swatch:focus-visible]:z-10 [&_.od-swatch:focus-visible]:outline-offset-[3px]! [&_.od-swatch:focus-visible]:outline-ring!",
                role: "group",
                aria_label: "{group_label}",
                onkeydown: crate::keyboard::stop_space_pan,
                for (id, hex, swatch_label) in swatches {
                    {
                        let is_active = hex.eq_ignore_ascii_case(&current_value);
                        let on_select = props.on_select;
                        let hex_for_click = hex.clone();
                        let focus_id = id.clone();
                        rsx! {
                            button {
                                key: "{id}",
                                id,
                                r#type: "button",
                                class: if is_active { "od-swatch is-active" } else { "od-swatch" },
                                style: "background: {hex}",
                                disabled: props.disabled,
                                aria_label: "{swatch_label}",
                                aria_pressed: is_active,
                                title: "{swatch_label}",
                                onclick: move |event: MouseEvent| {
                                    if !crate::dom::mouse_click_from_pointer(&event)
                                        && crate::dom::document_active_element().is_some_and(|active| {
                                            crate::dom::get_attribute(&active, "id").as_deref() == Some(focus_id.as_str())
                                        })
                                    {
                                        return_focus.set(Some(focus_id.clone()));
                                    }
                                    on_select.call(hex_for_click.clone());
                                },
                                if is_active { {swatch_checkmark()} }
                            }
                        }
                    }
                }
                span { class: "relative inline-flex",
                    button {
                        id: custom_button_id,
                        r#type: "button",
                        class: if custom_active { "od-swatch od-swatch-custom is-active" } else { "od-swatch od-swatch-custom" },
                        disabled: props.disabled,
                        aria_label: "{custom_label}",
                        aria_pressed: custom_active,
                        title: "{custom_label}",
                        onclick: move |_| {
                            if let Some(el) = color_input() {
                                crate::dom::click(&el);
                            }
                        },
                        "+"
                        if custom_active { {swatch_checkmark()} }
                    }
                    input {
                        id: "{input_id}",
                        r#type: "color",
                        class: "sr-only",
                        tabindex: "-1",
                        "aria-hidden": "true",
                        value: "{picker_value}",
                        disabled: props.disabled,
                        onmounted: move |event: MountedEvent| color_input.set(crate::dom::mounted_element(&event.data())),
                        oninput: move |event: FormEvent| commit_custom_input(event.value()),
                        onchange: move |event: FormEvent| commit_custom_change(event.value()),
                    }
                }
            }
        }
    }
}

fn swatch_checkmark() -> Element {
    rsx! {
        span {
            class: "pointer-events-none absolute -right-[3px] -bottom-[3px] grid size-3.5 place-items-center rounded-full border border-[#182331] bg-white text-[#182331]",
            aria_hidden: "true",
            crate::ui::icons::Check { class: "size-2.5 stroke-[3]" }
        }
    }
}

/// Hidden native file input behind a named button; reports the picked files and
/// resets the input so picking the same file again re-fires.
#[component]
pub fn FilePickerButton(
    label: String,
    #[props(into, optional)] accept: Option<String>,
    #[props(default)] directory: bool,
    #[props(default)] disabled: bool,
    #[props(into, optional)] aria_label: Option<String>,
    #[props(default = ButtonVariant::Secondary)] variant: ButtonVariant,
    on_files: EventHandler<Vec<dioxus::html::FileData>>,
) -> Element {
    let mut input = use_signal(|| None::<crate::dom::Element>);
    rsx! {
        Button { variant, class: TOUCH_CLS, disabled, aria_label: aria_label.clone(),
            onclick: move |_| if let Some(input) = input() { crate::dom::click(&input); }, "{label}" }
        input { r#type: "file", hidden: true, accept, multiple: directory, disabled,
            "webkitdirectory": directory.then_some(""), aria_label: aria_label.unwrap_or(label),
            onmounted: move |event: MountedEvent| input.set(crate::dom::mounted_element(&event.data())),
            onchange: move |event: FormEvent| {
                let files = event.files();
                if let Some(input) = input() {
                    crate::dom::clear_input_value(&input);
                }
                if !files.is_empty() { on_files.call(files); }
            },
        }
    }
}

/// Commit-row behavior: dirty-gated idempotent commits, Escape revert, and
/// inline `FieldError` refusal. Behavior runs through the real commit
/// functions; error wiring renders through a real `VirtualDom`.
#[cfg(test)]
mod commit_field_tests {
    use super::*;
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

    fn validate(raw: &str) -> Option<String> {
        parse_clamped_f64(raw, Some(1.0), Some(50.0))
            .is_none()
            .then(|| "Enter a valid number.".to_owned())
    }

    #[test]
    fn numeric_parse_clamp_and_format_behave_cleanly() {
        assert_eq!(
            parse_clamped_f64(" 12.5 ", Some(0.0), Some(20.0)),
            Some(12.5)
        );
        assert_eq!(parse_clamped_f64("-4", Some(0.0), Some(10.0)), Some(0.0));
        assert_eq!(parse_clamped_f64("99", Some(0.0), Some(10.0)), Some(10.0));
        assert_eq!(parse_clamped_f64("NaN", None, None), None);
        assert_eq!(format_numeric(19.0, 3), "19");
        assert_eq!(format_numeric(19.050, 3), "19.05");
        assert_eq!(format_numeric(-0.0, 2), "0");
    }

    type DraftSlot = Signal<(u64, String)>;
    struct Harness {
        _dom: VirtualDom,
        state: CommitState,
        draft: DraftSlot,
        commits: Rc<RefCell<Vec<String>>>,
    }

    thread_local! {
        static STASH: RefCell<Option<(CommitState, DraftSlot)>> = const { RefCell::new(None) };
    }

    fn fixture() -> Element {
        let state = CommitState {
            dirty_epoch: use_signal(|| None),
            focused: use_signal(|| false),
            failed_epoch: use_signal(|| None),
        };
        let draft = use_signal(|| (0u64, "19.0".to_owned()));
        STASH.set(Some((state, draft)));
        rsx! {}
    }

    fn harness() -> Harness {
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let (state, draft) = STASH.take().expect("fixture stashes commit state");
        Harness {
            _dom: dom,
            state,
            draft,
            commits: Rc::new(RefCell::new(Vec::new())),
        }
    }

    fn attempt(state: CommitState, draft: DraftSlot, commits: &Rc<RefCell<Vec<String>>>) {
        let pending = commits.clone();
        attempt_commit(state, draft, 0, &validate, |next| {
            pending.borrow_mut().push(next)
        });
    }

    #[test]
    fn enter_then_blur_commits_once() {
        let mut h = harness();
        h.state.dirty_epoch.set(Some(0));
        h.draft.set((0, "20".into()));
        attempt(h.state, h.draft, &h.commits);
        attempt(h.state, h.draft, &h.commits);
        assert_eq!(
            h.commits.borrow().as_slice(),
            ["20"],
            "Enter commit must not double-fire on blur"
        );
    }

    #[test]
    fn escape_reverts_without_commit() {
        let mut h = harness();
        h.state.dirty_epoch.set(Some(0));
        h.draft.set((0, "99".into()));
        revert_commit(h.state, h.draft, 0, "19.0");
        attempt(h.state, h.draft, &h.commits);
        assert!(
            h.commits.borrow().is_empty(),
            "Escape must revert without committing"
        );
        assert_eq!((h.draft)().1, "19.0");
        assert_eq!(*h.state.failed_epoch.peek(), None);
    }

    #[test]
    fn invalid_refusal_keeps_draft_and_valid_retry_commits() {
        let mut h = harness();
        h.state.dirty_epoch.set(Some(0));
        h.draft.set((0, "abc".into()));
        attempt(h.state, h.draft, &h.commits);
        assert!(
            h.commits.borrow().is_empty(),
            "invalid input must not commit"
        );
        assert_eq!((h.draft)().1, "abc");
        assert_eq!(*h.state.failed_epoch.peek(), Some(0));
        h.state.dirty_epoch.set(Some(0));
        h.draft.set((0, "20".into()));
        attempt(h.state, h.draft, &h.commits);
        assert_eq!(
            h.commits.borrow().as_slice(),
            ["20"],
            "valid follow-up must commit"
        );
        assert_eq!(*h.state.failed_epoch.peek(), None);
    }

    thread_local! {
        static PROBE_VAL: RefCell<Option<Signal<String>>> = const { RefCell::new(None) };
    }

    /// Text and attribute values written by `edits`, so assertions read the
    /// rendered contract instead of pinning `Debug` output.
    fn mutation_values(edits: &[dioxus_core::Mutation]) -> Vec<String> {
        use dioxus_core::{AttributeValue, Mutation};
        edits
            .iter()
            .filter_map(|edit| match edit {
                Mutation::SetText { value, .. } => Some(value.clone()),
                Mutation::SetAttribute {
                    value: AttributeValue::Text(value),
                    ..
                } => Some(value.clone()),
                _ => None,
            })
            .collect()
    }

    fn mutation_names(edits: &[dioxus_core::Mutation]) -> Vec<String> {
        use dioxus_core::Mutation;
        edits
            .iter()
            .filter_map(|edit| match edit {
                Mutation::SetAttribute { name, .. } => Some((*name).to_owned()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn external_error_renders_field_error_wiring_and_tracks_accepted() {
        #[component]
        fn Probe(value: String) -> Element {
            rsx! {
                TextCommitField {
                    label: "Name",
                    id: "probe-text",
                    value,
                    error: "Required",
                    on_commit: |_| {},
                }
            }
        }
        fn fixture() -> Element {
            let val = use_signal(|| "Initial".to_owned());
            PROBE_VAL.set(Some(val));
            rsx! { Probe { value: val() } }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        PROBE_VAL
            .take()
            .expect("probe signal stashed")
            .set("Updated".to_owned());
        let mut mutations = dioxus_core::Mutations::default();
        dom.render_immediate(&mut mutations);
        assert!(
            mutation_values(&mutations.edits).contains(&"Updated".to_owned()),
            "unfocused field with external error must track accepted updates"
        );
        let rebuilt = dom.rebuild_to_vec();
        let names = mutation_names(&rebuilt.edits);
        assert!(
            names.contains(&"aria-invalid".to_owned()),
            "error flags aria-invalid"
        );
        assert!(
            rebuilt.edits.iter().any(|edit| matches!(
                edit,
                dioxus_core::Mutation::NewEventListener { name, .. } if *name == "change"
            )),
            "commit_field_row must attach onchange so numeric stepper clicks commit immediately"
        );
        assert!(
            mutation_values(&rebuilt.edits).contains(&"probe-text-error".to_owned()),
            "error links describedby"
        );
    }

    #[test]
    fn owned_numeric_field_commits_dirty_text_after_accepted_change_and_resets_on_owner_switch() {
        type Probe = (Signal<String>, Signal<String>, CommitState, DraftSlot, u64);
        thread_local! { static STATE: Cell<Option<Probe>> = const { Cell::new(None) }; }
        fn fixture() -> Element {
            let owner = use_signal(|| "a".to_owned());
            let accepted = use_signal(|| "1".to_owned());
            let (state, draft, epoch) = use_commit_field_state("x", &accepted(), Some(&owner()));
            STATE.set(Some((owner, accepted, state, draft, epoch)));
            rsx! {}
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let (mut owner, mut accepted, mut state, mut draft, epoch) = STATE.get().unwrap();
        draft.set((epoch, "3".into()));
        state.dirty_epoch.set(Some(epoch));
        accepted.set("2".to_owned());
        dom.render_immediate_to_vec();
        let current_epoch = STATE.get().unwrap().4;
        assert_eq!(current_epoch, epoch);
        let mut submitted = None;
        attempt_commit(state, draft, current_epoch, &|_| None, |text| {
            submitted = Some(text)
        });
        assert_eq!(submitted.as_deref(), Some("3"));

        // An outside commit landing directly on the draft text makes it clean immediately.
        draft.set((current_epoch, "5".into()));
        state.dirty_epoch.set(Some(current_epoch));
        accepted.set("5".to_owned());
        dom.render_immediate_to_vec();
        let converged_epoch = STATE.get().unwrap().4;
        assert_ne!(converged_epoch, current_epoch);
        attempt_commit(state, draft, converged_epoch, &|_| None, |_| {
            panic!("converged draft must not commit")
        });

        draft.set((converged_epoch, "4".into()));
        state.dirty_epoch.set(Some(converged_epoch));
        owner.set("b".to_owned());
        dom.render_immediate_to_vec();
        let switched_epoch = STATE.get().unwrap().4;
        assert_ne!(switched_epoch, converged_epoch);
        attempt_commit(state, draft, switched_epoch, &|_| None, |_| {
            panic!("stale draft committed")
        });
    }

    #[test]
    fn refused_draft_clears_after_external_change_and_undo() {
        struct ProbeState {
            id: Signal<String>,
            accepted: Signal<String>,
            state: CommitState,
            draft: DraftSlot,
            epoch: u64,
        }
        thread_local! {
            static STATE: RefCell<Option<ProbeState>> = const { RefCell::new(None) };
        }
        fn probe_fixture() -> Element {
            let id = use_signal(|| "field-a".to_owned());
            let accepted = use_signal(|| "19".to_owned());
            let (state, draft, epoch) = use_commit_field_state(&id(), &accepted(), None);
            STATE.set(Some(ProbeState {
                id,
                accepted,
                state,
                draft,
                epoch,
            }));
            rsx! {}
        }
        let mut dom = VirtualDom::new(probe_fixture);
        dom.rebuild_in_place();
        let ProbeState {
            mut id,
            mut accepted,
            mut state,
            mut draft,
            epoch: epoch0,
        } = STATE.take().expect("probe state");
        assert_eq!(epoch0, 0);
        let commits = Rc::new(RefCell::new(Vec::new()));
        state.dirty_epoch.set(Some(epoch0));
        draft.set((epoch0, "abc".into()));
        attempt_commit(state, draft, epoch0, &validate, |next| {
            commits.borrow_mut().push(next)
        });
        assert_eq!(*state.failed_epoch.peek(), Some(epoch0));

        // External change to "20" advances epoch and clears the refusal.
        accepted.set("20".into());
        dom.render_immediate(&mut dioxus_core::Mutations::default());
        let epoch1 = STATE.take().expect("epoch1").epoch;
        assert_ne!(epoch1, epoch0);
        assert_ne!(*state.failed_epoch.peek(), Some(epoch1));

        // Undo back to "19" advances epoch again; stale "abc" at epoch0 cannot return.
        accepted.set("19".into());
        dom.render_immediate(&mut dioxus_core::Mutations::default());
        let epoch2 = STATE.take().expect("epoch2").epoch;
        assert_ne!(epoch2, epoch0);
        assert_ne!(*state.failed_epoch.peek(), Some(epoch2));

        // Switching entity ID with identical accepted "" advances epoch too.
        accepted.set(String::new());
        dom.render_immediate(&mut dioxus_core::Mutations::default());
        let epoch3 = STATE.take().expect("epoch3").epoch;
        state.failed_epoch.set(Some(epoch3));
        draft.set((epoch3, "bad".into()));
        id.set("field-b".into());
        dom.render_immediate(&mut dioxus_core::Mutations::default());
        let epoch4 = STATE.take().expect("epoch4").epoch;
        assert_ne!(epoch4, epoch3);
        assert_ne!(*state.failed_epoch.peek(), Some(epoch4));
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod combobox_tests {
    use super::*;
    use boardstudio_web_runtime::test_support::settle_vdom;
    use dioxus::{
        core::{DynamicNode, ElementId, Mutation, VNode},
        html::{HtmlEventConverter, ModifiersInteraction, PlatformEventData, set_event_converter},
    };
    use std::{cell::RefCell, future::Future};

    #[derive(Clone)]
    struct TestKey(Key);

    impl ModifiersInteraction for TestKey {
        fn modifiers(&self) -> Modifiers {
            Modifiers::empty()
        }
    }

    impl HasKeyboardData for TestKey {
        fn key(&self) -> Key {
            self.0.clone()
        }

        fn code(&self) -> Code {
            Code::Unidentified
        }

        fn location(&self) -> Location {
            Location::Standard
        }

        fn is_auto_repeating(&self) -> bool {
            false
        }

        fn is_composing(&self) -> bool {
            false
        }

        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    // Native Dioxus is built without its serialized event converter.
    struct KeyboardEventConverter;

    macro_rules! unused_events {
        ($($method:ident -> $data:ident),+ $(,)?) => {$(
            fn $method(&self, _: &PlatformEventData) -> dioxus::html::$data {
                unreachable!("the fixture dispatches only keyboard events")
            }
        )+};
    }

    impl HtmlEventConverter for KeyboardEventConverter {
        fn convert_keyboard_data(&self, event: &PlatformEventData) -> KeyboardData {
            KeyboardData::new(event.downcast::<TestKey>().unwrap().clone())
        }

        unused_events! {
            convert_animation_data -> AnimationData,
            convert_cancel_data -> CancelData,
            convert_clipboard_data -> ClipboardData,
            convert_composition_data -> CompositionData,
            convert_drag_data -> DragData,
            convert_focus_data -> FocusData,
            convert_form_data -> FormData,
            convert_image_data -> ImageData,
            convert_media_data -> MediaData,
            convert_mounted_data -> MountedData,
            convert_mouse_data -> MouseData,
            convert_pointer_data -> PointerData,
            convert_resize_data -> ResizeData,
            convert_scroll_data -> ScrollData,
            convert_selection_data -> SelectionData,
            convert_toggle_data -> ToggleData,
            convert_touch_data -> TouchData,
            convert_transition_data -> TransitionData,
            convert_visible_data -> VisibleData,
            convert_wheel_data -> WheelData,
        }
    }

    const CHOICES: usize = 15;

    fn fixture() -> Element {
        let committed = use_context::<Rc<RefCell<Vec<usize>>>>();
        let mut selected = use_signal(|| 7);
        rsx! {
            SelectField::<usize> {
                label: "Choice",
                value: selected(),
                options: (0..CHOICES).map(|i| (i, format!("Choice {i}"))).collect(),
                on_commit: move |next| {
                    committed.borrow_mut().push(next);
                    selected.set(next);
                },
            }
        }
    }

    fn mounted_options(dom: &VirtualDom) -> usize {
        fn count(node: &VNode) -> usize {
            node.dynamic_nodes
                .iter()
                .map(|child| match child {
                    DynamicNode::Component(component)
                        if component.name == std::any::type_name_of_val(&ComboboxOption) =>
                    {
                        1
                    }
                    DynamicNode::Fragment(children) => children.iter().map(count).sum(),
                    _ => 0,
                })
                .sum()
        }
        // The keyed wrappers are in the list's render tree even when its options
        // have no DOM nodes. Include the entire small fixture's scope range.
        (0..(CHOICES * 8))
            .filter_map(|id| dom.get_scope(ScopeId(id)))
            .filter_map(|scope| scope.try_root_node())
            .map(count)
            .sum()
    }

    fn key(dom: &mut VirtualDom, input: ElementId, key: Key) -> Vec<Mutation> {
        dom.runtime().handle_event(
            "keydown",
            Event::new(
                Rc::new(PlatformEventData::new(Box::new(TestKey(key)))),
                true,
            )
            .into_any(),
            input,
        );
        let mut edits = Vec::new();
        settle_vdom(|cx| {
            edits.extend(dom.render_immediate_to_vec().edits);
            std::pin::pin!(dom.wait_for_work()).poll(cx)
        });
        edits
    }

    fn sets_value(edits: &[Mutation], input: ElementId, label: &str) -> bool {
        edits.iter().any(|edit| {
            matches!(edit, Mutation::SetAttribute {
            name: "value", value: dioxus::core::AttributeValue::Text(value), id, ..
        } if *id == input && value == label)
        })
    }

    #[test]
    fn long_field_mounts_only_the_selection_until_opened_and_commits_a_choice() {
        set_event_converter(Box::new(KeyboardEventConverter));
        let commits = Rc::new(RefCell::new(Vec::<usize>::new()));
        let mut dom = VirtualDom::new(fixture);
        dom.provide_root_context(commits.clone());
        let mut edits = dom.rebuild_to_vec().edits;
        let input = edits
            .iter()
            .find_map(|edit| match edit {
                Mutation::NewEventListener { name, id } if name == "keydown" => Some(*id),
                _ => None,
            })
            .expect("combobox input keyboard listener");
        settle_vdom(|cx| {
            edits.extend(dom.render_immediate_to_vec().edits);
            std::pin::pin!(dom.wait_for_work()).poll(cx)
        });
        assert_eq!(mounted_options(&dom), 1);
        assert!(sets_value(&edits, input, "Choice 7"));

        key(&mut dom, input, Key::ArrowDown);
        assert_eq!(mounted_options(&dom), CHOICES);

        key(&mut dom, input, Key::End);
        let edits = key(&mut dom, input, Key::Enter);
        assert_eq!(&*commits.borrow(), &[CHOICES - 1]);
        assert_eq!(mounted_options(&dom), 1);
        assert!(sets_value(&edits, input, "Choice 14"));
    }
}

#[cfg(test)]
mod color_swatch_picker_tests {
    use super::*;
    use dioxus_core::{AttributeValue, Mutation};
    use std::{cell::RefCell, rc::Rc};

    fn collect_attrs(edits: &[Mutation], attr_name: &str) -> Vec<String> {
        edits
            .iter()
            .filter_map(|edit| match edit {
                Mutation::SetAttribute {
                    name,
                    value: AttributeValue::Text(val),
                    ..
                } if *name == attr_name => Some(val.clone()),
                _ => None,
            })
            .collect()
    }

    fn has_color_input(dom: &VirtualDom) -> bool {
        fn check_template(node: &dioxus_core::TemplateNode) -> bool {
            match node {
                dioxus_core::TemplateNode::Element {
                    tag: "input",
                    attrs,
                    children,
                    ..
                } => {
                    attrs.iter().any(|attr| {
                        matches!(
                            attr,
                            dioxus_core::TemplateAttribute::Static {
                                name: "type",
                                value: "color",
                                ..
                            }
                        )
                    }) || children.iter().any(check_template)
                }
                dioxus_core::TemplateNode::Element { children, .. } => {
                    children.iter().any(check_template)
                }
                _ => false,
            }
        }
        fn check_vnode(vnode: &dioxus_core::VNode) -> bool {
            vnode.template.roots.iter().any(check_template)
                || vnode.dynamic_nodes.iter().any(|dyn_node| match dyn_node {
                    dioxus_core::DynamicNode::Fragment(children) => {
                        children.iter().any(check_vnode)
                    }
                    _ => false,
                })
        }
        (0..64)
            .filter_map(|id| dom.get_scope(ScopeId(id)))
            .filter_map(|scope| scope.try_root_node())
            .any(check_vnode)
    }

    #[test]
    fn hex_validation_and_normalization_handle_valid_and_invalid_inputs() {
        assert!(is_valid_hex_color("#252a32"));
        assert!(is_valid_hex_color("#ABCDEF"));
        assert!(!is_valid_hex_color("#12345"));
        assert!(!is_valid_hex_color("252a32"));
        assert!(!is_valid_hex_color("#gggggg"));
        assert_eq!(normalized_hex_color("#ABCDEF"), "#abcdef");
        assert_eq!(normalized_hex_color("invalid"), "#000000");
    }

    #[test]
    fn renders_swatches_highlights_active_and_includes_custom_plus_chip() {
        #[component]
        fn Probe(value: String, selected: Rc<RefCell<Vec<String>>>) -> Element {
            let value = use_signal(|| value);
            use_context::<Rc<std::cell::Cell<Option<Signal<String>>>>>().set(Some(value));
            let value = value();
            let mut swatches = vec![
                ("#252a32".to_owned(), "Select #252a32".to_owned()),
                ("#8e5aa5".to_owned(), "Select #8e5aa5".to_owned()),
            ];
            if value == "#252a32" {
                swatches.reverse();
            }
            rsx! {
                ColorSwatchPicker {
                    id: "probe-color".to_owned(),
                    label: "Cap color".to_owned(),
                    aria_label: "Cap color swatches".to_owned(),
                    custom_aria_label: "Custom cap color".to_owned(),
                    value,
                    swatches,
                    on_select: move |next| selected.borrow_mut().push(next),
                }
            }
        }

        let selected = Rc::new(RefCell::new(Vec::<String>::new()));
        let value_slot = Rc::new(std::cell::Cell::new(None::<Signal<String>>));
        let mut dom = VirtualDom::new_with_props(
            Probe,
            ProbeProps {
                value: "#8E5AA5".to_owned(),
                selected,
            },
        );
        dom.provide_root_context(value_slot.clone());
        let edits = dom.rebuild_to_vec().edits;
        let classes = collect_attrs(&edits, "class");
        let aria_labels = collect_attrs(&edits, "aria-label");
        let values = collect_attrs(&edits, "value");
        assert!(aria_labels.contains(&"Cap color swatches".to_owned()));
        assert!(aria_labels.contains(&"Select #252a32".to_owned()));
        assert!(aria_labels.contains(&"Select #8e5aa5".to_owned()));
        assert!(aria_labels.contains(&"Custom cap color".to_owned()));
        assert!(classes.contains(&"od-swatch is-active".to_owned()));
        assert!(classes.contains(&"od-swatch od-swatch-custom".to_owned()));
        assert!(has_color_input(&dom));
        assert!(values.contains(&"#8e5aa5".to_owned()));

        let swatch_button = edits
            .iter()
            .find_map(|edit| match edit {
                Mutation::SetAttribute {
                    name: "aria-label",
                    value: AttributeValue::Text(label),
                    id,
                    ..
                } if label == "Select #252a32" => Some(*id),
                _ => None,
            })
            .expect("original swatch button");
        let mut value = value_slot.get().expect("picker value signal");
        value.set("#252a32".to_owned());
        let reordered = dom.render_immediate_to_vec().edits;
        assert!(
            reordered.iter().any(|edit| matches!(edit,
                Mutation::SetAttribute { name: "class", value: AttributeValue::Text(class), id, .. }
                    if *id == swatch_button && class == "od-swatch is-active"
            )),
            "activating and reordering a swatch should update its original button"
        );

        value.set("#112233".to_owned());
        let custom_edits = dom.render_immediate_to_vec().edits;
        let custom_classes = collect_attrs(&custom_edits, "class");
        assert!(custom_classes.contains(&"od-swatch od-swatch-custom is-active".to_owned()));
    }
}

/// Slider step/clamp math plus the [`ScrubSession`] commit/cancel state
/// machine behind [`ParametricSliderField`]: keyboard targets (arrows,
/// Home/End, PageUp/PageDown) flow through [`clamp_slider_value`], and only a
/// dirty scrub commits once or cancels.
#[cfg(test)]
mod parametric_slider_tests {
    use super::*;

    fn arrow_target(current: f64, direction: f64, min: f64, max: f64, step: f64) -> f64 {
        clamp_slider_value(current + direction * step, min, max, step)
    }

    fn page_target(current: f64, direction: f64, min: f64, max: f64, step: f64) -> f64 {
        clamp_slider_value(current + direction * 10.0 * step, min, max, step)
    }

    #[test]
    fn arrow_steps_snap_and_clamp_into_range() {
        assert_eq!(arrow_target(5.0, 1.0, 0.0, 15.0, 0.5), 5.5);
        assert_eq!(arrow_target(5.0, -1.0, 0.0, 15.0, 0.5), 4.5);
        // Off-grid drag positions snap before preview/commit.
        assert_eq!(clamp_slider_value(5.26, 0.0, 15.0, 0.5), 5.5);
        assert_eq!(clamp_slider_value(5.24, 0.0, 15.0, 0.5), 5.0);
        // Ends stay pinned: arrows past the bounds hold.
        assert_eq!(arrow_target(15.0, 1.0, 0.0, 15.0, 0.5), 15.0);
        assert_eq!(arrow_target(0.0, -1.0, 0.0, 15.0, 0.5), 0.0);
    }

    #[test]
    fn home_end_and_page_keys_land_on_snapped_bounds() {
        // Home/End are plain bounds.
        assert_eq!(
            clamp_slider_value(f64::NEG_INFINITY, -20.0, 20.0, 0.5),
            -20.0
        );
        assert_eq!(clamp_slider_value(f64::INFINITY, -20.0, 20.0, 0.5), 20.0);
        // PageUp/PageDown move ten steps and snap back onto the grid.
        assert_eq!(page_target(0.0, 1.0, -20.0, 20.0, 0.5), 5.0);
        assert_eq!(page_target(17.0, 1.0, -20.0, 20.0, 0.5), 20.0);
        assert_eq!(page_target(-17.0, -1.0, -20.0, 20.0, 0.5), -20.0);
        // A max off the step grid (bezel 8.0 of 0..25 x 0.5 is on-grid;
        // emulate an off-grid cap) still clamps after rounding.
        assert_eq!(clamp_slider_value(25.04, 0.0, 25.0, 0.5), 25.0);
    }

    #[test]
    fn non_finite_and_degenerate_steps_settle_safely() {
        assert_eq!(clamp_slider_value(f64::NAN, 1.0, 40.0, 0.5), 1.0);
        assert_eq!(clamp_slider_value(5.0, 1.0, 40.0, 0.0), 5.0);
        assert_eq!(clamp_slider_value(99.0, 1.0, 40.0, -0.5), 40.0);
    }

    #[test]
    fn scrub_session_previews_once_commits_once_and_cancels() {
        let mut session = ScrubSession::default();
        // A scrub away from committed opens a dirty draft and reports change.
        assert!(session.preview(5.5, 5.0));
        assert_eq!(session.display(5.0), 5.5);
        // Repeating the same position reports no change (no extra frame).
        assert!(!session.preview(5.5, 5.0));
        // Dragging back onto the committed value clears the draft but keeps the
        // session armed so release or Escape still disarms the preview controller.
        assert!(session.preview(5.0, 5.0));
        assert_eq!(session.display(5.0), 5.0);
        assert!(session.is_armed());
        assert!(session.cancel());
        assert!(!session.is_armed());
        // Escape on a clean, disarmed field cancels nothing.
        assert!(!session.cancel());
        // A fresh scrub commits exactly once, then commits nothing.
        assert!(session.preview(6.0, 5.0));
        assert_eq!(session.commit(), Some(6.0));
        assert_eq!(session.commit(), None);
        // Escape after commit cancels nothing.
        assert!(!session.cancel());
        // A scrub cancelled mid-drag reports the revert exactly once.
        assert!(session.preview(7.0, 5.0));
        assert!(session.cancel());
        assert!(!session.cancel());
        assert_eq!(session.display(5.0), 5.0);
    }

    #[test]
    fn parametric_field_renders_slider_and_numeric_with_shared_label() {
        #[derive(Clone)]
        struct Previews(Rc<std::cell::RefCell<Vec<f64>>>);
        #[derive(Clone)]
        struct Commits(Rc<std::cell::RefCell<Vec<f64>>>);

        #[component]
        fn Probe() -> Element {
            let previews = use_context::<Previews>();
            let commits = use_context::<Commits>();
            rsx! {
                ParametricSliderField {
                    label: "Wall thickness".to_owned(),
                    unit: "mm",
                    value: 2.0,
                    min: 0.001,
                    max: 50.0,
                    step: 0.1,
                    on_preview: move |next| previews.0.borrow_mut().push(next),
                    on_commit: move |next| commits.0.borrow_mut().push(next),
                    on_cancel: move |_| {},
                }
            }
        }

        let mut dom = VirtualDom::new(Probe);
        dom.provide_root_context(Previews(Rc::new(
            std::cell::RefCell::new(Vec::<f64>::new()),
        )));
        dom.provide_root_context(Commits(Rc::new(std::cell::RefCell::new(Vec::<f64>::new()))));
        let edits = dom.rebuild_to_vec().edits;
        let labels: Vec<String> = edits
            .iter()
            .filter_map(|edit| match edit {
                dioxus_core::Mutation::SetAttribute {
                    name: "aria-label",
                    value: dioxus_core::AttributeValue::Text(label),
                    ..
                } => Some(label.clone()),
                _ => None,
            })
            .collect();
        assert!(
            labels.iter().any(|label| label == "Wall thickness slider"),
            "slider carries an accessible label, got {labels:?}"
        );
        assert!(
            labels.iter().any(|label| label == "Wall thickness"),
            "numeric input keeps the visible label, got {labels:?}"
        );
    }
}
