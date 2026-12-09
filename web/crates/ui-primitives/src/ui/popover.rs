//! Look copied from rust-ui: `app_crates/registry/src/ui/popover.rs` at
//! <https://github.com/rust-ui/ui> commit `7120636e68556ddd023a4ec8e083663c7b745318` (MIT, see
//! `web/assets/licenses/rust-ui-MIT.txt`). Upstream changes are pulled in by hand.
//!
//! Behaviour is `dioxus_primitives::popover` (rev `9a758255`); the wrapper shape follows that
//! crate's styled preview component. Edits to the upstream file:
//! - upstream's own state, inline `<script>` and document listeners are replaced by the primitive;
//! - rust-ui classes go on the primitive's parts through `merge_attributes`, so a caller's `class` is
//!   appended, not `merge_classes`d;
//! - every part carries a `data-slot` (theme contract section 9);
//! - upstream's CSS anchor positioning is replaced by placement classes keyed to the primitive's `data-side`;
//! - built-in trigger and floating-content borders removed, cards style (theme contract section 8); focus rings kept;
//! - control height reads the shared theme-independent metric.

use crate::{dom, keyboard::stop_space_pan, ui::class_merge::merge_classes};
use dioxus::prelude::*;
use dioxus_primitives::popover::{
    self, PopoverContentProps, PopoverRootProps, PopoverTriggerProps,
};
use dioxus_primitives::{dioxus_attributes::attributes, merge_attributes, use_controlled};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy)]
struct PopoverFocus {
    open: Memo<bool>,
    trigger: Signal<Option<dom::Element>>,
    content: Signal<Option<dom::Element>>,
}

#[component]
pub fn Popover(props: PopoverRootProps) -> Element {
    let (open, update_open) = use_controlled(props.open, props.default_open, props.on_open_change);
    let shown = use_memo(move || Some(open()));
    let focus = use_context_provider(|| PopoverFocus {
        open,
        trigger: Signal::new(None),
        content: Signal::new(None),
    });
    let previous_open = use_hook(|| Rc::new(Cell::new(false)));
    use_effect(move || {
        let was_open = previous_open.replace(open());
        if open() {
            if let Some(content) = (focus.content)()
                && dom::is_connected(&content)
            {
                dom::focus_prevent_scroll(&content);
            }
        } else if was_open {
            let active = dom::document_active_element();
            let inside = (focus.content)().is_some_and(|content| {
                active
                    .as_ref()
                    .is_some_and(|active| dom::contains(&content, active))
            });
            if (inside || active.is_none() || active == dom::body())
                && let Some(trigger) = (focus.trigger)()
            {
                dom::focus_prevent_scroll(&trigger);
            }
        }
    });
    let base = attributes!(div { class: "relative inline-block", "data-slot": "popover" });
    let merged = merge_attributes(vec![base, props.attributes]);
    rsx! {
        popover::PopoverRoot {
            is_modal: props.is_modal,
            id: props.id,
            open: ReadSignal::from(shown),
            on_open_change: move |next| {
                if next != open() {
                    update_open.call(next);
                }
            },
            attributes: merged,
            {props.children}
        }
    }
}

#[component]
pub fn PopoverTrigger(props: PopoverTriggerProps) -> Element {
    let mut focus: PopoverFocus = use_context();
    let base = attributes!(button {
        class: "px-4 py-2 h-control inline-flex justify-center items-center text-sm font-medium whitespace-nowrap rounded-md transition-colors w-fit focus-visible:outline-hidden focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50 [&_svg:not(:last-child)]:mr-2 [&_svg:not(:first-child)]:ml-2 bg-secondary text-secondary-foreground hover:bg-accent hover:text-accent-foreground",
        "data-slot": "popover-trigger",
        aria_haspopup: "dialog",
        aria_expanded: (focus.open)(),
        aria_controls: (focus.open)().then(|| (focus.content)().map(|content| dom::id(&content))).flatten(),
        onmounted: move |event| focus.trigger.set(dom::mounted_element(&event)),
        onkeydown: stop_space_pan,
    });
    let merged = merge_attributes(vec![base, props.attributes]);
    rsx! {
        popover::PopoverTrigger { attributes: merged, {props.children} }
    }
}

#[component]
pub fn PopoverContent(props: PopoverContentProps) -> Element {
    let mut focus: PopoverFocus = use_context();
    let base = attributes!(div {
        "data-slot": "popover-content",
        inert: (!(focus.open)()).then_some(""),
        tabindex: "-1",
        onmounted: move |event| focus.content.set(dom::mounted_element(&event)),
    });
    let merged = merge_attributes(vec![base, props.attributes]);
    let class = format!(
        "absolute z-50 p-4 rounded-md bg-card text-card-foreground shadow-md w-[250px] data-[side=bottom]:top-full data-[side=bottom]:mt-2 data-[side=top]:bottom-full data-[side=top]:mb-2 data-[side=bottom]:left-1/2 data-[side=bottom]:-translate-x-1/2 data-[side=top]:left-1/2 data-[side=top]:-translate-x-1/2 data-[side=right]:left-full data-[side=right]:ml-2 data-[side=left]:right-full data-[side=left]:mr-2 data-[side=right]:top-1/2 data-[side=right]:-translate-y-1/2 data-[side=left]:top-1/2 data-[side=left]:-translate-y-1/2 {}",
        props.class.unwrap_or_default()
    );
    rsx! {
        popover::PopoverContent {
            class,
            id: props.id,
            side: props.side,
            align: props.align,
            attributes: merged,
            {props.children}
        }
    }
}

#[component]
pub fn PopoverTitle(#[props(into, optional)] class: Option<String>, children: Element) -> Element {
    let merged = merge_classes!(
        "leading-none font-medium mb-3",
        class.as_deref().unwrap_or("")
    );
    rsx! { h3 { "data-slot": "popover-title", class: "{merged}", {children} } }
}

#[component]
pub fn PopoverDescription(
    #[props(into, optional)] class: Option<String>,
    children: Element,
) -> Element {
    let merged = merge_classes!(
        "text-muted-foreground text-sm",
        class.as_deref().unwrap_or("")
    );
    rsx! { p { "data-slot": "popover-description", class: "{merged}", {children} } }
}
