//! Look copied from rust-ui: `app_crates/registry/src/ui/select.rs` at
//! <https://github.com/rust-ui/ui> commit `7120636e68556ddd023a4ec8e083663c7b745318` (MIT, see
//! `web/assets/licenses/rust-ui-MIT.txt`). Upstream changes are pulled in by hand.
//!
//! Behaviour is `dioxus_primitives::select` (rev `9a758255`); the wrapper shape follows that
//! crate's styled preview component. Edits to the upstream file:
//! - upstream's own state, inline `<script>` and document listeners are replaced by the primitive;
//! - rust-ui classes go on the primitive's parts through `merge_attributes`, so a caller's `class` is
//!   appended, not `merge_classes`d;
//! - every part carries a `data-slot` (theme contract section 9);
//! - triggers use the theme field fill and app control height, with the Rust/UI border and chevron;
//! - control height reads the shared theme-independent metric;
//! - upstream's scroll arrows (`use_can_scroll_vertical`) are dropped: the list scrolls natively;
//! - icons come from `crate::ui::icons` (ticket 004);
//! - Field identity and ARIA go to the trigger; its label also names the listbox;
//! - outside clicks dismiss the menu. Focus returns to the trigger when it has
//!   not already moved to another control;
//! - Enter and Space open on keydown and prevent a second native click (ticket 006).
//! - opening Space also stops the raw event before a host window pan listener (ticket 016).
//!
//! Set `text_value` on options when their visible label differs from their value; the primitive
//! uses it for the selected label and typeahead without changing the caller's value.

use dioxus::prelude::*;
use dioxus_primitives::select::{self, SelectGroupLabelProps, SelectOptionProps, SelectProps};
use dioxus_primitives::{dioxus_attributes::attributes, merge_attributes};

pub use dioxus_primitives::select::SelectGroup;

use crate::{
    dom,
    ui::{
        choice_popup::use_choice_popup,
        icons::{Check, ChevronDown},
    },
};

#[derive(Clone, Copy)]
struct SelectActivation(Callback<Option<String>>);

// Concrete over `String`: `dioxus_primitives::select` is instantiated exactly once.
// Callers with other key types map `T <-> String` (see `SelectField`'s index keys).
#[component]
pub fn Select(props: SelectProps) -> Element {
    let (open, set_open, mut root) =
        use_choice_popup(props.open, (props.default_open)(), props.on_open_change);
    let primitive_open = use_memo(move || Some(open()));
    let mut internal_value = use_signal(|| props.default_value);
    let value = use_memo(move || {
        props
            .value
            .map_or_else(|| internal_value(), |value| value())
    });
    let choose = use_callback(move |value: Option<String>| {
        if open() && !(props.disabled)() {
            // Close before calling the owner, which can replace the field or its options.
            set_open.call(false);
            internal_value.set(value.clone());
            props.on_value_change.call(value);
        }
    });
    use_context_provider(|| SelectActivation(choose));

    let mut trigger = use_signal(|| None::<dom::Element>);
    let mut tabbed_out = use_signal(|| false);
    let was_open = use_hook(|| std::rc::Rc::new(std::cell::Cell::new(false)));
    use_effect(move || {
        let is_open = open();
        if was_open.replace(is_open)
            && !is_open
            && !tabbed_out.take()
            && let Some(trigger) = trigger()
        {
            let active = dom::document_active_element();
            if active.is_none()
                || active == dom::body()
                || root().is_some_and(|root| {
                    active
                        .as_ref()
                        .is_some_and(|active| dom::contains(&root, active))
                })
            {
                dom::focus_prevent_scroll(&trigger);
            }
        }
    });
    let base = attributes!(div {
        class: "relative min-w-0", "data-slot": "select",
        onmounted: move |event| root.set(dom::mounted_element(&event)),
        onkeydown: move |event: KeyboardEvent| {
            if open() && event.key() == Key::Tab {
                // Blur can close the list before the browser finishes moving focus.
                tabbed_out.set(true);
            } else if !open() && !(props.disabled)()
                && (event.key() == Key::Enter || event.key() == Key::Character(" ".into()))
            {
                set_open.call(true);
                event.prevent_default();
                event.stop_propagation();
                if event.key() == Key::Character(" ".into()) {
                    crate::dom::raw_stop_propagation_event(&event);
                }
            }
        },
    });
    // Field identity and ARIA describe the interactive trigger, not the layout wrapper.
    let (trigger_attributes, root_attributes): (Vec<_>, Vec<_>) = props
        .attributes
        .into_iter()
        .partition(|attribute| attribute.name == "id" || attribute.name.starts_with("aria-"));
    let list_attributes = trigger_attributes
        .iter()
        .filter(|attribute| matches!(attribute.name, "aria-label" | "aria-labelledby"))
        .cloned()
        .collect::<Vec<_>>();
    let trigger_attributes = merge_attributes(vec![
        attributes!(button {
            onmounted: move |event| trigger.set(dom::mounted_element(&event))
        }),
        trigger_attributes,
    ]);
    let merged = merge_attributes(vec![base, root_attributes]);
    rsx! {
        select::Select {
            value: Some(value.into()),
            on_value_change: choose,
            disabled: props.disabled,
            open: ReadSignal::from(primitive_open),
            on_open_change: set_open,
            name: props.name,
            roving_loop: props.roving_loop,
            typeahead_timeout: props.typeahead_timeout,
            attributes: merged,
            select::SelectTrigger {
                class: "w-full p-2 h-control inline-flex items-center justify-between gap-2 text-sm font-medium text-start rounded-md border border-input bg-field outline-none motion-safe:transition-colors focus-visible:ring-[3px] focus-visible:ring-ring/50 disabled:cursor-not-allowed disabled:opacity-50 enabled:hover:bg-accent enabled:hover:text-accent-foreground",
                "data-slot": "select-trigger",
                attributes: trigger_attributes,
                select::SelectValue { class: "min-w-0 truncate data-[placeholder=true]:text-muted-foreground", "data-slot": "select-value" }
                ChevronDown { class: "choice-chevron size-4 shrink-0 text-muted-foreground pointer-events-none" }
            }
            select::SelectList {
                class: "absolute top-[calc(100%+0.25rem)] start-0 w-full z-50 p-1 rounded-md border border-border bg-card shadow-md max-h-[min(18.75rem,50dvh)] overflow-y-auto overscroll-contain",
                "data-slot": "select-content",
                inert: (!open()).then_some(""),
                attributes: list_attributes,
                {props.children}
            }
        }
    }
}

#[component]
pub fn SelectGroupLabel(props: SelectGroupLabelProps) -> Element {
    let base = attributes!(div { class: "px-2 py-1.5 text-sm font-medium mb-1", "data-slot": "select-label" });
    let merged = merge_attributes(vec![base, props.attributes]);
    rsx! {
        select::SelectGroupLabel { id: props.id, attributes: merged, {props.children} }
    }
}

#[component]
pub fn SelectOption(props: SelectOptionProps<String>) -> Element {
    let activation = use_context::<SelectActivation>();
    let base = attributes!(div {
        class: "group flex gap-2 items-center w-full rounded-sm px-2 py-1.5 text-sm cursor-pointer outline-none motion-safe:transition-colors text-card-foreground hover:bg-accent hover:text-accent-foreground focus-visible:bg-accent focus-visible:text-accent-foreground data-[disabled=true]:pointer-events-none data-[disabled=true]:opacity-50 [&_svg:not([class*='size-'])]:size-4",
        "data-slot": "select-option",
        onclick: move |event| {
            // Pointer gestures already go through the primitive's press/release
            // checks. A click from assistive technology has no pointer sequence.
            if !dom::mouse_click_from_pointer(&event) && !(props.disabled)() {
                activation.0.call(Some(props.value.cloned()));
            }
        },
    });
    let merged = merge_attributes(vec![base, props.attributes]);
    rsx! {
        select::SelectOption::<String> {
            value: props.value,
            text_value: props.text_value,
            disabled: props.disabled,
            id: props.id,
            index: props.index,
            aria_label: props.aria_label,
            aria_roledescription: props.aria_roledescription,
            attributes: merged,
            {props.children}
            select::SelectItemIndicator {
                Check { class: "ms-auto size-4 shrink-0 text-muted-foreground" }
            }
        }
    }
}
