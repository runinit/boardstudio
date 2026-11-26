//! Copied from rust-ui: `app_crates/registry/src/ui/input_group.rs` at
//! <https://github.com/rust-ui/ui> commit `7120636e68556ddd023a4ec8e083663c7b745318` (MIT, see
//! `web/assets/licenses/rust-ui-MIT.txt`). Upstream changes are pulled in by hand.
//!
//! Edits to the upstream file:
//! - built-in borders removed, cards style (theme contract section 8); focus rings kept; filled with `bg-field`, no shadow
//! - every root element carries a `data-slot` (theme contract section 9)

use crate::ui::class_merge::merge_classes;
use dioxus::prelude::*;

use crate::ui::input::InputType;

#[component]
pub fn InputGroup(#[props(into, optional)] class: Option<String>, children: Element) -> Element {
    let merged = merge_classes!(
        "group/input-group bg-field relative flex w-full items-center rounded-md transition-[color,box-shadow] outline-none h-control min-w-0 has-[>textarea]:h-auto has-[>[data-align=inline-start]]:[&>input]:pl-2 has-[>[data-align=inline-end]]:[&>input]:pr-2 has-[>[data-align=block-start]]:h-auto has-[>[data-align=block-start]]:flex-col has-[>[data-align=block-start]]:[&>input]:pb-3 has-[>[data-align=block-end]]:h-auto has-[>[data-align=block-end]]:flex-col has-[>[data-align=block-end]]:[&>input]:pt-3 has-[[data-slot=input-group-control]:focus-visible]:border-ring has-[[data-slot=input-group-control]:focus-visible]:ring-ring/50 has-[[data-slot=input-group-control]:focus-visible]:ring-[3px] has-[[data-slot][aria-invalid=true]]:ring-destructive/20 has-[[data-slot][aria-invalid=true]]:border-destructive dark:has-[[data-slot][aria-invalid=true]]:ring-destructive/40",
        class.as_deref().unwrap_or("")
    );
    rsx! {
        div { "data-name": "InputGroup", "data-slot": "input-group", role: "group", class: "{merged}",
            {children}
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default, strum::IntoStaticStr)]
#[strum(serialize_all = "kebab-case")]
pub enum InputGroupAddonAlign {
    #[default]
    InlineStart,
    InlineEnd,
    BlockStart,
    BlockEnd,
}

impl InputGroupAddonAlign {
    fn as_str(self) -> &'static str {
        self.into()
    }

    const fn class(self) -> &'static str {
        match self {
            Self::InlineStart => {
                "order-first pl-3 has-[>button]:ml-[-0.45rem] has-[>kbd]:ml-[-0.35rem]"
            }
            Self::InlineEnd => {
                "order-last pr-3 has-[>button]:mr-[-0.45rem] has-[>kbd]:mr-[-0.35rem]"
            }
            Self::BlockStart => {
                "order-first w-full justify-start px-3 pt-3 [.border-b]:pb-3 group-has-[>input]/input-group:pt-2.5"
            }
            Self::BlockEnd => {
                "order-last w-full justify-start px-3 pb-3 [.border-t]:pt-3 group-has-[>input]/input-group:pb-2.5"
            }
        }
    }
}

#[component]
pub fn InputGroupAddon(
    #[props(default = InputGroupAddonAlign::default())] align: InputGroupAddonAlign,
    #[props(into, optional)] class: Option<String>,
    children: Element,
) -> Element {
    let merged = merge_classes!(
        "text-muted-foreground flex h-auto cursor-text items-center justify-center gap-2 py-1.5 text-sm font-medium select-none [&>svg:not([class*='size-'])]:size-4 [&>kbd]:rounded-[calc(var(--radius)-5px)] group-data-[disabled=true]/input-group:opacity-50",
        align.class(),
        class.as_deref().unwrap_or("")
    );
    rsx! {
        div {
            "data-name": "InputGroupAddon",
            "data-slot": "input-group-addon",
            "data-align": align.as_str(),
            role: "group",
            class: "{merged}",
            {children}
        }
    }
}

#[component]
pub fn InputGroupText(
    #[props(into, optional)] class: Option<String>,
    children: Element,
) -> Element {
    let merged = merge_classes!(
        "text-muted-foreground flex items-center gap-2 text-sm [&_svg]:pointer-events-none [&_svg:not([class*='size-'])]:size-4",
        class.as_deref().unwrap_or("")
    );
    rsx! { span { "data-slot": "input-group-text", class: "{merged}", {children} } }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum InputGroupButtonVariant {
    #[default]
    Ghost,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum InputGroupButtonSize {
    Xs,
    #[default]
    Sm,
    IconXs,
    IconSm,
}

impl InputGroupButtonSize {
    const fn class(self) -> &'static str {
        match self {
            Self::Xs => {
                "h-6 gap-1 px-2 rounded-[calc(var(--radius)-5px)] [&>svg:not([class*='size-'])]:size-3.5 has-[>svg]:px-2"
            }
            Self::Sm => "h-control-compact px-2.5 gap-1.5 rounded-md has-[>svg]:px-2.5",
            Self::IconXs => "size-6 rounded-[calc(var(--radius)-5px)] p-0 has-[>svg]:p-0",
            Self::IconSm => "size-control-compact p-0 has-[>svg]:p-0",
        }
    }
}

#[component]
pub fn InputGroupButton(
    #[props(default = InputGroupButtonVariant::default())] variant: InputGroupButtonVariant,
    #[props(default = InputGroupButtonSize::default())] size: InputGroupButtonSize,
    #[props(into, optional)] class: Option<String>,
    #[props(into, optional)] aria_label: Option<String>,
    #[props(optional)] onclick: Option<EventHandler<MouseEvent>>,
    children: Element,
) -> Element {
    let _ = variant;
    let merged = merge_classes!(
        "text-sm shadow-none flex gap-2 items-center",
        size.class(),
        class.as_deref().unwrap_or("")
    );
    rsx! {
        button { "data-slot": "input-group-button",
            r#type: "button",
            class: "{merged}",
            aria_label: aria_label,
            onclick: move |e| {
                if let Some(handler) = &onclick {
                    handler.call(e);
                }
            },
            {children}
        }
    }
}

/// Native input with extra global attributes/events. Explicit props own same-name attributes,
/// even when optional props are omitted; use those props for value, constraints and the label.
/// Blur/key/mount listeners and validation ARIA stay on this native input.
#[component]
pub fn InputGroupInput(
    #[props(into, optional)] class: Option<String>,
    #[props(default = InputType::default())] r#type: InputType,
    #[props(into, optional)] placeholder: Option<String>,
    #[props(into, optional)] name: Option<String>,
    #[props(into, optional)] id: Option<String>,
    #[props(into, optional)] value: Option<String>,
    #[props(into, optional)] autocomplete: Option<String>,
    #[props(optional)] disabled: bool,
    #[props(optional)] readonly: bool,
    #[props(optional)] required: bool,
    #[props(into, optional)] step: Option<String>,
    #[props(into, optional)] min: Option<String>,
    #[props(into, optional)] max: Option<String>,
    #[props(into, optional)] aria_label: Option<String>,
    #[props(optional)] oninput: Option<EventHandler<FormEvent>>,
    #[props(extends = GlobalAttributes)] attributes: Vec<Attribute>,
) -> Element {
    let merged = merge_classes!(
        "flex-1 rounded-none border-0 bg-transparent shadow-none focus-visible:ring-0 dark:bg-transparent",
        "placeholder:text-muted-foreground h-control w-full min-w-0 px-3 py-1 text-base outline-none transition-[color,box-shadow]",
        "disabled:pointer-events-none disabled:cursor-not-allowed disabled:opacity-50",
        class.as_deref().unwrap_or("")
    );
    // Explicit props, including omitted options, own their native attributes and input listener.
    // RSX requires the spread last; namespaced style properties and other events/ARIA pass through.
    let mut attributes = attributes
        .into_iter()
        .filter(|attribute| {
            attribute.namespace.is_some()
                || !matches!(
                    attribute.name,
                    "data-slot"
                        | "type"
                        | "class"
                        | "placeholder"
                        | "name"
                        | "id"
                        | "value"
                        | "autocomplete"
                        | "step"
                        | "min"
                        | "max"
                        | "aria-label"
                        | "disabled"
                        | "readonly"
                        | "required"
                        | "oninput"
                )
        })
        .collect::<Vec<_>>();
    // Dioxus diffs each completed spread as a name-sorted list.
    attributes.sort_unstable_by(|a, b| {
        a.name
            .as_str()
            .cmp(b.name.as_str())
            .then_with(|| a.namespace.cmp(&b.namespace))
    });
    rsx! {
        input {
            "data-slot": "input-group-control",
            r#type: r#type.as_str(),
            class: "{merged}",
            placeholder: placeholder,
            name: name,
            id: id,
            value: value,
            autocomplete: autocomplete,
            step: step,
            min: min,
            max: max,
            aria_label: aria_label,
            disabled: disabled,
            readonly: readonly,
            required: required,
            oninput: move |e| {
                if let Some(handler) = &oninput {
                    handler.call(e);
                }
            },
            ..attributes,
        }
    }
}

/// Native textarea with extra global attributes/events. Explicit props own same-name attributes,
/// even when optional props are omitted; use those props for value, constraints and the label.
/// Blur/key/mount listeners and validation ARIA stay on this native textarea.
#[component]
pub fn InputGroupTextarea(
    #[props(into, optional)] class: Option<String>,
    #[props(into, optional)] placeholder: Option<String>,
    #[props(into, optional)] name: Option<String>,
    #[props(into, optional)] id: Option<String>,
    #[props(into, optional)] value: Option<String>,
    #[props(into, optional)] rows: Option<String>,
    #[props(optional)] disabled: bool,
    #[props(optional)] readonly: bool,
    #[props(optional)] required: bool,
    #[props(into, optional)] aria_label: Option<String>,
    #[props(optional)] oninput: Option<EventHandler<FormEvent>>,
    #[props(extends = GlobalAttributes)] attributes: Vec<Attribute>,
) -> Element {
    let merged = merge_classes!(
        "flex-1 resize-none rounded-none border-0 bg-transparent py-3 shadow-none focus-visible:ring-0 dark:bg-transparent",
        "placeholder:text-muted-foreground w-full min-w-0 px-3 text-base outline-none transition-[color,box-shadow]",
        "disabled:pointer-events-none disabled:cursor-not-allowed disabled:opacity-50",
        class.as_deref().unwrap_or("")
    );
    // Explicit props, including omitted options, own their native attributes and input listener.
    // RSX requires the spread last; namespaced style properties and other events/ARIA pass through.
    let mut attributes = attributes
        .into_iter()
        .filter(|attribute| {
            attribute.namespace.is_some()
                || !matches!(
                    attribute.name,
                    "data-slot"
                        | "class"
                        | "placeholder"
                        | "name"
                        | "id"
                        | "value"
                        | "rows"
                        | "aria-label"
                        | "disabled"
                        | "readonly"
                        | "required"
                        | "oninput"
                )
        })
        .collect::<Vec<_>>();
    // Dioxus diffs each completed spread as a name-sorted list.
    attributes.sort_unstable_by(|a, b| {
        a.name
            .as_str()
            .cmp(b.name.as_str())
            .then_with(|| a.namespace.cmp(&b.namespace))
    });
    rsx! {
        textarea {
            "data-slot": "input-group-control",
            class: "{merged}",
            placeholder: placeholder,
            name: name,
            id: id,
            value: value,
            rows: rows,
            aria_label: aria_label,
            disabled: disabled,
            readonly: readonly,
            required: required,
            oninput: move |e| {
                if let Some(handler) = &oninput {
                    handler.call(e);
                }
            },
            ..attributes,
        }
    }
}
