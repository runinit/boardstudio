//! Look copied from rust-ui: `app_crates/registry/src/ui/dropdown_menu.rs` at
//! <https://github.com/rust-ui/ui> commit `7120636e68556ddd023a4ec8e083663c7b745318` (MIT, see
//! `web/assets/licenses/rust-ui-MIT.txt`). Upstream changes are pulled in by hand.
//!
//! Behaviour uses the public `dioxus_primitives::popover` and controlled-state hooks (rev
//! `9a758255`), with menu keyboard/focus handling here: DropdownMenu's focus collection is private.
//! Edits to the upstream file:
//! - upstream's own state, inline `<script>` and document listeners are replaced by the primitive;
//! - rust-ui classes go on the primitive's parts through `merge_attributes`, so a caller's `class` is
//!   appended, not `merge_classes`d;
//! - every part carries a `data-slot` (theme contract section 9);
//! - built-in trigger and floating-content borders removed, cards style (theme contract section 8); focus rings kept;
//! - control height reads the shared theme-independent metric;
//! - menu roles, initial/return focus and typeahead meet ticket 007's accessibility floor;
//! - checkbox/radio items use `role` and `aria_checked` on Item; selection stays caller-owned;
//! - submenus and links are outside the action-menu mapping.

use crate::ui::class_merge::merge_classes;
use dioxus::prelude::*;
use dioxus_primitives::dropdown_menu::{
    DropdownMenuContentProps, DropdownMenuItemProps, DropdownMenuProps, DropdownMenuTriggerProps,
};
use dioxus_primitives::{dioxus_attributes::attributes, merge_attributes, popover, use_controlled};
use std::{cell::Cell, rc::Rc};

use crate::{dom, keyboard::stop_space_pan};

#[derive(Clone, Copy)]
struct MenuContext {
    open: Memo<bool>,
    set_open: Callback<bool>,
    disabled: ReadSignal<bool>,
    roving_loop: ReadSignal<bool>,
    trigger_id: Signal<String>,
    trigger: Signal<Option<dom::Element>>,
    content: Signal<Option<dom::Element>>,
    search: Signal<(String, f64)>,
    tabbed_out: Signal<bool>,
}

fn menu_items(content: &dom::Element) -> Vec<dom::Element> {
    let items: Vec<dom::Element> =
        dom::query_all_in(content, "[role^=menuitem]:not([aria-disabled=true])");
    // Unindexed items keep DOM order: tie-break by query position.
    let mut indexed = items.into_iter().enumerate().collect::<Vec<_>>();
    indexed.sort_unstable_by_key(|(index, item)| {
        (
            dom::get_attribute(item, "data-menu-index")
                .and_then(|index| index.parse::<usize>().ok()),
            *index,
        )
    });
    indexed.into_iter().map(|(_, item)| item).collect()
}

fn focus_item(items: &[dom::Element], index: usize) {
    for (position, item) in items.iter().enumerate() {
        dom::set_tab_index(item, if position == index { 0 } else { -1 });
    }
    if let Some(item) = items.get(index) {
        dom::focus(item);
    }
}

fn item_name(item: &dom::Element) -> String {
    let name = dom::get_attribute(item, "aria-label").unwrap_or_else(|| {
        if let Some(ids) = dom::get_attribute(item, "aria-labelledby") {
            ids.split_whitespace()
                .filter_map(dom::get_element_by_id)
                .filter_map(|label| dom::text_content(&label))
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            dom::text_content(item).unwrap_or_default()
        }
    });
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn navigate(mut ctx: MenuContext, event: KeyboardEvent) {
    match event.key() {
        Key::Escape => {
            event.prevent_default();
            event.stop_propagation();
            ctx.set_open.call(false);
        }
        Key::Tab => ctx.tabbed_out.set(true),
        _ => navigate_dom(ctx, event),
    }
}

fn navigate_dom(mut ctx: MenuContext, event: KeyboardEvent) {
    let Some(content) = (ctx.content)() else {
        return;
    };
    let items = menu_items(&content);
    if items.is_empty() {
        return;
    }
    let active = dom::owner_active_element(&content);
    let current = items.iter().position(|item| Some(item) == active.as_ref());
    let last = items.len() - 1;
    let target = match event.key() {
        Key::ArrowDown => Some(current.map_or(0, |index| {
            if index < last {
                index + 1
            } else if (ctx.roving_loop)() {
                0
            } else {
                last
            }
        })),
        Key::ArrowUp => Some(current.map_or(last, |index| {
            if index > 0 {
                index - 1
            } else if (ctx.roving_loop)() {
                last
            } else {
                0
            }
        })),
        Key::Home => Some(0),
        Key::End => Some(last),
        Key::Character(character)
            if character.chars().count() == 1
                && character != " "
                && !event
                    .modifiers()
                    .intersects(Modifiers::CONTROL | Modifiers::META | Modifiers::ALT) =>
        {
            let now = dom::now_ms();
            let (mut prefix, previous) = ctx.search.peek().clone();
            if now - previous > 700.0 {
                prefix.clear();
            }
            prefix.push_str(&character.to_lowercase());
            // Repeating one letter cycles matches; different letters build a prefix.
            let repeated = prefix.chars().all(|ch| prefix.starts_with(ch));
            let query = if repeated {
                character.to_lowercase()
            } else {
                prefix.clone()
            };
            ctx.search.set((query.clone(), now));
            let start = if query.chars().count() > 1 {
                current.unwrap_or(0)
            } else {
                current.map_or(0, |index| (index + 1) % items.len())
            };
            (0..items.len())
                .map(|offset| (start + offset) % items.len())
                .find(|&index| item_name(&items[index]).starts_with(&query))
        }
        _ => return,
    };
    event.prevent_default();
    event.stop_propagation();
    if let Some(index) = target {
        focus_item(&items, index);
    }
}

#[component]
pub fn DropdownMenu(props: DropdownMenuProps) -> Element {
    let (open, update_open) = use_controlled(props.open, props.default_open, props.on_open_change);
    let set_open = use_callback(move |next| {
        if next != open() {
            update_open.call(next);
        }
    });
    let trigger_id =
        use_signal(|| format!("action-menu-trigger-{}", dioxus::core::current_scope_id().0));
    let ctx = use_context_provider(|| MenuContext {
        open,
        set_open,
        disabled: props.disabled,
        roving_loop: props.roving_loop,
        trigger_id,
        trigger: Signal::new(None),
        content: Signal::new(None),
        search: Signal::new((String::new(), 0.0)),
        tabbed_out: Signal::new(false),
    });
    let previous_open = use_hook(|| Rc::new(Cell::new(false)));
    use_effect(move || {
        let was_open = previous_open.replace(open());
        if open() {
            if let Some(content) = (ctx.content)() {
                focus_item(&menu_items(&content), 0);
            }
        } else if was_open {
            let mut search = ctx.search;
            search.set((String::new(), 0.0));
            let active = dom::document_active_element();
            let inside = (ctx.content)().is_some_and(|content| {
                active
                    .as_ref()
                    .is_some_and(|active| dom::contains(&content, active))
            });
            let mut tabbed_out = ctx.tabbed_out;
            // Tab and outside dismissal keep the newly focused control.
            if !tabbed_out.take()
                && (inside || active == dom::body() || active.is_none())
                && let Some(trigger) = (ctx.trigger)()
            {
                dom::focus_prevent_scroll(&trigger);
            }
        }
    });
    let base = attributes!(div {
        class: "relative inline-block", "data-slot": "dropdown-menu",
        "data-disabled": (props.disabled)(),
    });
    let merged = merge_attributes(vec![base, props.attributes.clone()]);
    let id = merged
        .iter()
        .find(|attribute| attribute.name == "id")
        .and_then(|attribute| {
            if let dioxus::core::AttributeValue::Text(value) = &attribute.value {
                Some(value.clone())
            } else {
                None
            }
        });
    let primitive_open = use_memo(move || Some(open()));
    rsx! {
        popover::PopoverRoot {
            id,
            open: ReadSignal::from(primitive_open),
            on_open_change: set_open,
            is_modal: false,
            attributes: merged,
            {props.children}
        }
    }
}

#[component]
pub fn DropdownMenuTrigger(props: DropdownMenuTriggerProps) -> Element {
    #[allow(unused_mut)] // DOM mount handlers update the context.
    let mut ctx: MenuContext = use_context();
    let base = attributes!(button {
        class: "px-4 py-2 h-control inline-flex justify-center items-center text-sm font-medium whitespace-nowrap rounded-md transition-colors w-fit focus-visible:outline-hidden focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50 [&_svg:not([class*='size-'])]:size-4 bg-secondary text-secondary-foreground hover:bg-accent hover:text-accent-foreground",
        "data-slot": "dropdown-menu-trigger",
        "data-state": if (ctx.open)() { "open" } else { "closed" },
        "data-disabled": (ctx.disabled)(),
        id: "{ctx.trigger_id}",
        r#type: "button",
        disabled: (ctx.disabled)(),
        aria_haspopup: "menu",
        aria_expanded: (ctx.open)(),
        aria_controls: {
            if (ctx.open)() { (ctx.content)().map(|content| dom::id(&content)) } else { None }
        },
        onclick: move |event: MouseEvent| {
            event.stop_propagation();
            if !(ctx.disabled)() { ctx.set_open.call(!(ctx.open)()); }
        },
        onkeydown: move |event: KeyboardEvent| {
            if !(ctx.disabled)() && (matches!(event.key(), Key::Enter | Key::ArrowDown | Key::ArrowUp)
                || event.key() == Key::Character(" ".to_string())) {
                event.prevent_default();
                event.stop_propagation();
                stop_space_pan(event);
                ctx.set_open.call(true);
            }
        },
        onmounted: move |event: MountedEvent| {
            ctx.trigger.set(dom::mounted_element(&event.data()));
        },
    });
    let merged = merge_attributes(vec![base, props.attributes]);
    if let Some(render) = props.r#as {
        render.call(merged)
    } else {
        rsx! { popover::PopoverTrigger { attributes: merged, {props.children} } }
    }
}

#[component]
pub fn DropdownMenuContent(props: DropdownMenuContentProps) -> Element {
    #[allow(unused_mut)] // DOM mount handlers update the context.
    let mut ctx: MenuContext = use_context();
    let base = attributes!(div {
        class: "absolute top-full left-0 mt-1 z-50 p-1 min-w-[180px] rounded-md bg-card shadow-md h-fit",
        "data-slot": "dropdown-menu-content",
        role: "menu",
        // Dioxus 0.7 serializes inert=false as a present attribute, which still disables focus.
        inert: (!(ctx.open)()).then_some(""),
        aria_labelledby: {
            (ctx.trigger)().map(|trigger| dom::id(&trigger))
        },
        onkeydown: move |event: KeyboardEvent| navigate(ctx, event),
        onmounted: move |event: MountedEvent| {
            ctx.content.set(dom::mounted_element(&event.data()));
        },
    });
    let merged = merge_attributes(vec![base, props.attributes.clone()]);
    rsx! {
        popover::PopoverContent { id: props.id, attributes: merged, {props.children} }
    }
}

/// Non-generic menu item shell so generic `DropdownMenuItem<T>` instantiates
/// only a thin value-capture closure with zero generic RSX/attribute codegen.
#[component]
pub fn DropdownMenuItemView(
    #[props(default)] index: ReadSignal<usize>,
    #[props(default)] disabled: ReadSignal<bool>,
    #[props(default)] keep_open: bool,
    on_activate: EventHandler<()>,
    #[props(extends = GlobalAttributes)] attributes: Vec<Attribute>,
    children: Element,
) -> Element {
    let ctx: MenuContext = use_context();
    let is_disabled = move || (ctx.disabled)() || disabled();
    let activate = move || {
        if (ctx.open)() && !is_disabled() {
            if !keep_open {
                ctx.set_open.call(false);
            }
            on_activate.call(());
        }
    };
    let base = attributes!(button {
        class: "flex gap-2 items-center w-full rounded-sm border-0 bg-transparent px-2 py-1.5 text-start text-sm cursor-pointer outline-none motion-safe:transition-colors text-popover-foreground hover:bg-accent hover:text-accent-foreground focus-visible:bg-accent focus-visible:text-accent-foreground disabled:pointer-events-none disabled:opacity-50 [&_svg:not([class*='size-'])]:size-4",
        "data-slot": "dropdown-menu-item",
        role: "menuitem",
        r#type: "button",
        disabled: is_disabled(),
        tabindex: "-1",
        "data-menu-index": index(),
        "data-disabled": is_disabled(),
        aria_disabled: is_disabled(),
        onclick: move |event: MouseEvent| {
            event.stop_propagation();
            activate();
        },
        onkeydown: stop_space_pan,
    });
    let merged = merge_attributes(vec![base, attributes]);
    rsx! {
        button { ..merged, {children} }
    }
}

#[component]
pub fn DropdownMenuItem<T: Clone + PartialEq + 'static>(
    props: DropdownMenuItemProps<T>,
) -> Element {
    let value = props.value;
    let on_select = props.on_select;
    DropdownMenuItemView(DropdownMenuItemViewProps {
        index: props.index,
        disabled: props.disabled,
        keep_open: false,
        on_activate: EventHandler::new(move |()| on_select.call(value())),
        attributes: props.attributes,
        children: props.children,
    })
}

#[component]
pub fn DropdownMenuLabel(
    #[props(into, optional)] class: Option<String>,
    children: Element,
) -> Element {
    let merged = merge_classes!(
        "px-2 py-1.5 text-sm font-medium data-inset:pl-8 mb-1",
        class.as_deref().unwrap_or("")
    );
    rsx! { span { "data-slot": "dropdown-menu-label", class: "{merged}", {children} } }
}

#[component]
pub fn DropdownMenuGroup(
    #[props(into, optional)] class: Option<String>,
    children: Element,
) -> Element {
    let merged = merge_classes!("group", class.as_deref().unwrap_or(""));
    rsx! { div { "data-slot": "dropdown-menu-group", role: "group", class: "{merged}", {children} } }
}

#[component]
pub fn DropdownMenuSeparator(#[props(into, optional)] class: Option<String>) -> Element {
    let merged = merge_classes!("-mx-1 my-1 h-px bg-border", class.as_deref().unwrap_or(""));
    rsx! { div { "data-slot": "dropdown-menu-separator", role: "separator", class: "{merged}" } }
}
