//! Copied from rust-ui: `app_crates/registry/src/ui/item.rs` at
//! <https://github.com/rust-ui/ui> commit `7120636e68556ddd023a4ec8e083663c7b745318` (MIT, see
//! `web/assets/licenses/rust-ui-MIT.txt`). Upstream changes are pulled in by hand.
//!
//! Edits to the upstream file:
//! - built-in borders removed, cards style (theme contract section 8); focus rings kept
//! - every root element carries a `data-slot` (theme contract section 9)

use crate::ui::class_merge::merge_classes;
use dioxus::prelude::*;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum ItemVariant {
    #[default]
    Default,
    Outline,
    Muted,
}

impl ItemVariant {
    #[must_use]
    pub const fn class(self) -> &'static str {
        match self {
            Self::Default | Self::Outline => "bg-transparent",
            Self::Muted => "bg-muted/50",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum ItemSize {
    #[default]
    Default,
    Sm,
    Xs,
}

impl ItemSize {
    #[must_use]
    pub const fn class(self) -> &'static str {
        match self {
            Self::Default => "p-4 gap-4",
            Self::Sm => "py-3 px-4 gap-2.5",
            Self::Xs => "py-2 px-3 gap-2",
        }
    }
}

const ITEM_BASE: &str = "group/item flex items-center text-sm rounded-md transition-colors [a]:hover:bg-accent/50 [a]:transition-colors duration-100 flex-wrap outline-none focus-visible:border-ring focus-visible:ring-ring/50 focus-visible:ring-[3px]";

#[component]
pub fn Item(
    #[props(into, optional)] class: Option<String>,
    #[props(default = ItemVariant::Default)] variant: ItemVariant,
    #[props(default = ItemSize::Default)] size: ItemSize,
    #[props(into, optional)] href: Option<String>,
    children: Element,
) -> Element {
    let c = merge_classes!(
        ITEM_BASE,
        variant.class(),
        size.class(),
        class.as_deref().unwrap_or("")
    );

    if let Some(href) = href {
        rsx! { a { "data-slot": "item", "data-name": "Item", class: "{c}", href: "{href}", {children} } }
    } else {
        rsx! { div { "data-slot": "item", "data-name": "Item", class: "{c}", {children} } }
    }
}

#[component]
pub fn ItemGroup(#[props(into, optional)] class: Option<String>, children: Element) -> Element {
    let c = merge_classes!(
        "group/item-group flex flex-col",
        class.as_deref().unwrap_or("")
    );
    rsx! { div { "data-slot": "item-group", "data-name": "ItemGroup", class: "{c}", {children} } }
}

#[component]
pub fn ItemContent(#[props(into, optional)] class: Option<String>, children: Element) -> Element {
    let c = merge_classes!(
        "flex flex-1 flex-col gap-1 [&+[data-slot=item-content]]:flex-none",
        class.as_deref().unwrap_or("")
    );
    rsx! { div { "data-name": "ItemContent", "data-slot": "item-content", class: "{c}", {children} } }
}

#[component]
pub fn ItemDescription(
    #[props(into, optional)] class: Option<String>,
    children: Element,
) -> Element {
    let c = merge_classes!(
        "text-muted-foreground line-clamp-2 text-sm leading-normal font-normal text-balance [&>a:hover]:text-primary [&>a]:underline [&>a]:underline-offset-4",
        class.as_deref().unwrap_or("")
    );
    rsx! { p { "data-name": "ItemDescription", "data-slot": "item-description", class: "{c}", {children} } }
}
