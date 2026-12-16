//! Copied from rust-ui: `app_crates/registry/src/ui/card.rs` at
//! <https://github.com/rust-ui/ui> commit `7120636e68556ddd023a4ec8e083663c7b745318` (MIT, see
//! `web/assets/licenses/rust-ui-MIT.txt`). Upstream changes are pulled in by hand.
//!
//! Edits to the upstream file:
//! - built-in borders removed, cards style (theme contract section 8); focus rings kept
//! - every root element carries a `data-slot` (theme contract section 9)

use crate::ui::class_merge::merge_classes;
use dioxus::prelude::*;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum CardSize {
    #[default]
    Default,
    Sm,
}

#[component]
pub fn Card(
    #[props(into, optional)] class: Option<String>,
    #[props(default = CardSize::default())] size: CardSize,
    children: Element,
) -> Element {
    let size_classes = match size {
        CardSize::Default => "py-6 gap-4",
        CardSize::Sm => "py-4 gap-3",
    };
    let data_size = match size {
        CardSize::Default => "default",
        CardSize::Sm => "sm",
    };
    let merged_class = merge_classes!(
        "bg-card text-card-foreground flex flex-col rounded-xl shadow-sm",
        size_classes,
        class.as_deref().unwrap_or("")
    );

    rsx! {
        div { "data-slot": "card", "data-name": "Card", "data-size": data_size, class: "{merged_class}", {children} }
    }
}
