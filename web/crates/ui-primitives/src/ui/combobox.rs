//! Look in the style of rust-ui (`app_crates/registry/src/ui/combobox.rs` at
//! <https://github.com/rust-ui/ui> commit `7120636e68556ddd023a4ec8e083663c7b745318`) (MIT, see
//! `web/assets/licenses/rust-ui-MIT.txt`). Upstream changes are pulled in by hand.
//!
//! Behaviour is `dioxus_primitives::combobox` (rev `9a758255`); the wrapper shape follows that
//! crate's styled preview component. Edits:
//! - upstream's own state, inline `<script>` and document listeners are replaced by the primitive;
//! - rust-ui classes go on the primitive's parts through `merge_attributes`, so a caller's `class` is
//!   appended, not `merge_classes`d;
//! - every part carries a `data-slot` (theme contract section 9);
//! - rust-ui has no combobox file at this commit; the input takes `Input`'s classes (filled with `bg-field`,
//! -   no border) and the list and options take `select.rs`'s classes;
//! - icons come from `crate::ui::icons` (ticket 004).
//! - an existing root `id` targets the actual input for native label association (ticket 016);
//!   the primitive still owns its generated fallback, list and active-descendant identities.
//! - non-namespaced `aria-invalid` / `aria-describedby` also target that input (ticket 016).

use dioxus::prelude::*;
use dioxus_primitives::combobox::{
    self, ComboboxEmptyProps, ComboboxOptionProps, default_combobox_filter,
};
use dioxus_primitives::{dioxus_attributes::attributes, merge_attributes};

use crate::{
    dom,
    ui::{
        choice_popup::use_choice_popup,
        icons::{Check, ChevronsUpDown},
    },
};

// Concrete over `String`: `dioxus_primitives::combobox` is instantiated exactly once.
// Callers with other key types map `T <-> String` (see `SelectField`'s index keys).
#[derive(Props, Clone, PartialEq)]
pub struct ComboboxProps {
    #[props(default)]
    pub value: Option<ReadSignal<Option<String>>>,
    #[props(default)]
    pub default_value: Option<String>,
    #[props(default)]
    pub on_value_change: Callback<Option<String>>,
    #[props(default)]
    pub disabled: ReadSignal<bool>,
    #[props(default)]
    pub open: ReadSignal<Option<bool>>,
    #[props(default)]
    pub default_open: ReadSignal<bool>,
    #[props(default)]
    pub on_open_change: Callback<bool>,
    #[props(default)]
    pub query: ReadSignal<Option<String>>,
    #[props(default)]
    pub default_query: ReadSignal<String>,
    #[props(default)]
    pub on_query_change: Callback<String>,
    #[props(default = ReadSignal::new(Signal::new(true)))]
    pub roving_loop: ReadSignal<bool>,
    #[props(default = Callback::new(|(q, t): (String, String)| default_combobox_filter(&q, &t)))]
    pub filter: Callback<(String, String), bool>,
    #[props(default)]
    pub placeholder: ReadSignal<String>,
    #[props(default)]
    pub aria_label: Option<String>,
    #[props(default)]
    pub list_aria_label: Option<String>,
    #[props(extends = GlobalAttributes)]
    pub attributes: Vec<Attribute>,
    pub children: Element,
}

#[component]
pub fn Combobox(props: ComboboxProps) -> Element {
    let (open, set_open, mut root) =
        use_choice_popup(props.open, (props.default_open)(), props.on_open_change);
    let primitive_open = use_memo(move || Some(open()));
    let (input_identity, root_attributes): (Vec<_>, Vec<_>) = props
        .attributes
        .into_iter()
        .partition(|attribute| attribute.name == "id" && attribute.namespace.is_none());
    let input_id = input_identity.into_iter().last().and_then(|attribute| {
        if let dioxus::core::AttributeValue::Text(id) = attribute.value {
            Some(id)
        } else {
            None
        }
    });
    let (input_validation, root_attributes): (Vec<_>, Vec<_>) =
        root_attributes.into_iter().partition(|attribute| {
            attribute.namespace.is_none()
                && matches!(attribute.name, "aria-invalid" | "aria-describedby")
        });
    let base = attributes!(div {
        class: "relative inline-block w-full", "data-slot": "combobox",
        onmounted: move |event| root.set(dom::mounted_element(&event)),
    });
    let merged = merge_attributes(vec![base, root_attributes]);
    rsx! {
        combobox::Combobox {
            value: props.value,
            default_value: props.default_value,
            on_value_change: props.on_value_change,
            disabled: props.disabled,
            open: ReadSignal::from(primitive_open),
            on_open_change: set_open,
            query: props.query,
            default_query: props.default_query,
            on_query_change: props.on_query_change,
            roving_loop: props.roving_loop,
            filter: props.filter,
            attributes: merged,
            div { class: "relative", "data-slot": "combobox-input-wrapper",
                combobox::ComboboxInput {
                    id: input_id,
                    attributes: input_validation,
                    class: "text-foreground placeholder:text-muted-foreground selection:bg-primary selection:text-primary-foreground flex h-control w-full min-w-0 rounded-md bg-field pl-3 pr-8 py-1 text-base transition-[color,box-shadow] outline-none disabled:pointer-events-none disabled:cursor-not-allowed disabled:opacity-50 md:text-sm focus-visible:ring-ring/50 focus-visible:ring-2",
                    "data-slot": "combobox-input",
                    placeholder: props.placeholder,
                    aria_label: props.aria_label.clone(),
                }
                ChevronsUpDown { class: "pointer-events-none absolute right-2 top-1/2 -translate-y-1/2 size-4 text-muted-foreground" }
            }
            combobox::ComboboxList {
                class: "absolute top-[calc(100%+0.25rem)] start-0 w-full z-50 p-1 rounded-md border border-border bg-card shadow-md max-h-[min(18.75rem,50dvh)] overflow-y-auto overscroll-contain",
                "data-slot": "combobox-list",
                inert: (!open()).then_some(""),
                aria_label: props.list_aria_label.clone(),
                {props.children}
            }
        }
    }
}

#[component]
pub fn ComboboxEmpty(props: ComboboxEmptyProps) -> Element {
    let base = attributes!(div { class: "py-6 text-center text-sm text-muted-foreground", "data-slot": "combobox-empty" });
    let merged = merge_attributes(vec![base, props.attributes]);
    rsx! {
        combobox::ComboboxEmpty { attributes: merged, {props.children} }
    }
}

#[component]
pub fn ComboboxOption(props: ComboboxOptionProps<String>) -> Element {
    let base = attributes!(div {
        class: "flex gap-2 items-center w-full rounded-sm px-2 py-1.5 text-sm cursor-pointer outline-none transition-colors duration-200 text-popover-foreground hover:bg-accent hover:text-accent-foreground data-[highlighted=true]:bg-accent data-[highlighted=true]:text-accent-foreground data-[disabled=true]:pointer-events-none data-[disabled=true]:opacity-50",
        "data-slot": "combobox-option",
    });
    let merged = merge_attributes(vec![base, props.attributes]);
    rsx! {
        combobox::ComboboxOption::<String> {
            value: props.value,
            text_value: props.text_value,
            disabled: props.disabled,
            id: props.id,
            index: props.index,
            aria_label: props.aria_label,
            aria_roledescription: props.aria_roledescription,
            attributes: merged,
            {props.children}
            combobox::ComboboxItemIndicator {
                Check { class: "ml-auto size-4 text-muted-foreground" }
            }
        }
    }
}
