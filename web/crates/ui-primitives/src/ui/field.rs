//! Copied from rust-ui: `app_crates/registry/src/ui/field.rs` at
//! <https://github.com/rust-ui/ui> commit `7120636e68556ddd023a4ec8e083663c7b745318` (MIT, see
//! `web/assets/licenses/rust-ui-MIT.txt`). Upstream changes are pulled in by hand.
//!
//! Edits to the upstream file:
//! - built-in borders removed, cards style (theme contract section 8); focus rings kept (the choice-card border on `FieldLabel`)
//! - every root element carries a `data-slot` (theme contract section 9)

use crate::ui::class_merge::merge_classes;
use dioxus::prelude::*;

#[component]
pub fn FieldContent(#[props(into, optional)] class: Option<String>, children: Element) -> Element {
    let merged = merge_classes!(
        "group/field-content flex flex-1 flex-col gap-1.5 leading-snug",
        class.as_deref().unwrap_or("")
    );
    rsx! {
        div { "data-slot": "field-content", "data-name": "FieldContent", class: "{merged}", {children} }
    }
}

#[component]
pub fn FieldDescription(
    #[props(into, optional)] class: Option<String>,
    children: Element,
) -> Element {
    let merged = merge_classes!(
        "text-muted-foreground text-sm leading-normal font-normal group-has-[[data-orientation=horizontal]]/field:text-balance last:mt-0 nth-last-2:-mt-1 [[data-variant=legend]+&]:-mt-1.5 [&>a:hover]:text-primary [&>a]:underline [&>a]:underline-offset-4",
        class.as_deref().unwrap_or("")
    );
    rsx! { p { "data-slot": "field-description", class: "{merged}", {children} } }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum FieldVariant {
    #[default]
    Vertical,
    Horizontal,
    Responsive,
}

#[component]
pub fn Field(
    #[props(into, optional)] class: Option<String>,
    #[props(default = FieldVariant::default())] variant: FieldVariant,
    #[props(default = false)] invalid: bool,
    #[props(default = false)] disabled: bool,
    children: Element,
) -> Element {
    let variant_class = match variant {
        FieldVariant::Vertical => "flex-col [&>*]:w-full [&>.hidden]:w-auto",
        FieldVariant::Horizontal => {
            "flex-row items-center [&>[data-slot=field-label]]:flex-auto has-[>[data-name=FieldContent]]:items-start has-[>[data-name=FieldContent]]:[&>[role=checkbox],[role=radio]]:mt-px"
        }
        FieldVariant::Responsive => {
            "flex-col [&>*]:w-full [&>.hidden]:w-auto @md/field-group:flex-row @md/field-group:items-center @md/field-group:[&>*]:w-auto @md/field-group:[&>[data-slot=field-label]]:flex-auto @md/field-group:has-[>[data-name=FieldContent]]:items-start @md/field-group:has-[>[data-name=FieldContent]]:[&>[role=checkbox],[role=radio]]:mt-px"
        }
    };
    let merged = merge_classes!(
        "group/field flex gap-3 w-full data-[invalid=true]:text-destructive",
        variant_class,
        class.as_deref().unwrap_or("")
    );
    rsx! {
        div { "data-slot": "field",
            "data-name": "Field",
            class: "{merged}",
            "data-invalid": if invalid { "true" } else { "false" },
            "data-disabled": if disabled { "true" } else { "false" },
            {children}
        }
    }
}

#[component]
pub fn FieldLabel(
    #[props(into, optional)] class: Option<String>,
    #[props(into, optional)] html_for: Option<String>,
    #[props(into, optional)] r#for: Option<String>,
    children: Element,
) -> Element {
    let field_target = html_for.or(r#for).unwrap_or_default();
    let merged = merge_classes!(
        "group/field-label peer/field-label flex gap-2 leading-snug w-fit group-data-[disabled=true]/field:opacity-50 has-[>[data-name=Field]]:w-full has-[>[data-name=Field]]:flex-col has-[>[data-name=Field]]:rounded-md [&>*]:data-[name=Field]:p-4 has-data-[state=checked]:bg-primary/5 dark:has-data-[state=checked]:bg-primary/10 has-[:checked]:bg-primary/5 dark:has-[:checked]:bg-primary/10",
        "text-sm font-medium leading-none select-none peer-disabled:cursor-not-allowed peer-disabled:opacity-50",
        class.as_deref().unwrap_or("")
    );
    rsx! {
        label {
            "data-slot": "field-label",
            r#for: "{field_target}",
            class: "{merged}",
            {children}
        }
    }
}

#[component]
pub fn FieldError(
    #[props(into, optional)] class: Option<String>,
    #[props(optional)] children: Option<Element>,
    #[props(optional)] errors: Option<Vec<String>>,
) -> Element {
    let error_class = merge_classes!(
        "text-destructive text-sm font-normal",
        class.as_deref().unwrap_or("")
    );

    if let Some(c) = children {
        return rsx! {
            div { role: "alert", "data-slot": "field-error", class: "{error_class}", {c} }
        };
    }

    if let Some(errs) = errors {
        if errs.is_empty() {
            return rsx! {};
        }
        if errs.len() == 1 {
            let msg = errs.into_iter().next().unwrap_or_default();
            return rsx! {
                div { role: "alert", "data-slot": "field-error", class: "{error_class}",
                    span { "{msg}" }
                }
            };
        }
        return rsx! {
            div { role: "alert", "data-slot": "field-error", class: "{error_class}",
                ul { class: "flex flex-col gap-1 ml-4 list-disc",
                    for err in errs {
                        li { "{err}" }
                    }
                }
            }
        };
    }

    rsx! {}
}
