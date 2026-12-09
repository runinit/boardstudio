//! Inline Command adapted from rust-ui's `app_crates/registry/src/ui/command.rs`
//! at `7120636e68556ddd023a4ec8e083663c7b745318` (MIT, see
//! `web/assets/licenses/rust-ui-MIT.txt`). Dioxus Primitives owns filtering,
//! active-descendant navigation and selection without global keyboard listeners.

use dioxus::prelude::*;
use dioxus_primitives::combobox;
use dioxus_primitives::dioxus_attributes::attributes;

use super::{combobox::ComboboxEmpty, field::FieldLabel, icons::Search};

pub use super::combobox::ComboboxOption as CommandItem;

/// A searchable, inline list of actions that stays visible after selection.
#[component]
pub fn Command(
    id: String,
    label: String,
    placeholder: String,
    empty: String,
    selected: ReadSignal<Option<String>>,
    on_select: EventHandler<String>,
    children: Element,
) -> Element {
    let open = use_signal(|| Some(true));
    #[cfg(target_arch = "wasm32")]
    let observer = use_hook(|| std::rc::Rc::new(std::cell::RefCell::new(None)));
    let on_input_mounted = move |event: MountedEvent| {
        #[cfg(target_arch = "wasm32")]
        if let Some(input) = crate::dom::mounted_element(&event) {
            let target = input.clone();
            *observer.borrow_mut() =
                crate::dom::observe_mutations(&input, &["aria-activedescendant"], move || {
                    scroll_to_active_option(&target)
                });
        }
        #[cfg(not(target_arch = "wasm32"))]
        let _ = event;
    };

    rsx! {
        combobox::Combobox::<String> {
            class: "grid min-w-0 gap-1",
            "data-slot": "command",
            open: ReadSignal::from(open),
            value: Some(selected),
            on_value_change: move |value: Option<String>| {
                if let Some(value) = value {
                    on_select.call(value);
                }
            },
            FieldLabel { html_for: id.clone(), "{label}" }
            div { class: "relative min-w-0",
                Search { class: "pointer-events-none absolute left-2.5 top-1/2 size-4 -translate-y-1/2 text-muted-foreground" }
                combobox::ComboboxInput {
                    id: Some(id),
                    placeholder,
                    "data-slot": "command-input",
                    class: "h-control w-full min-w-0 rounded-md bg-field pl-8 pr-2 text-sm text-foreground outline-none placeholder:text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring/50 [@media(pointer:coarse)]:min-h-control-touch",
                    attributes: attributes!(input { onmounted: on_input_mounted }),
                }
            }
            combobox::ComboboxList {
                "data-slot": "command-list",
                "aria-label": label,
                class: "min-w-0 max-h-40 overflow-y-auto overscroll-contain rounded-md bg-card p-1 ring-1 ring-inset ring-border [&_[data-slot=combobox-option]]:min-w-0 [@media(pointer:coarse)]:[&_[data-slot=combobox-option]]:min-h-control-touch",
                ComboboxEmpty { class: "py-3", role: "status", "{empty}" }
                {children}
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn scroll_to_active_option(input: &crate::dom::Element) {
    use crate::dom;

    let find =
        |attribute| dom::get_attribute(input, attribute).and_then(|id| dom::get_element_by_id(&id));
    if let (Some(list), Some(option)) = (find("aria-controls"), find("aria-activedescendant")) {
        // Keep keyboard navigation visible within this list without scrolling the inspector.
        let list = list.as_web_sys();
        let viewport = list.get_bounding_client_rect();
        let row = option.as_web_sys().get_bounding_client_rect();
        let delta = if row.top() < viewport.top() {
            row.top() - viewport.top()
        } else {
            (row.bottom() - viewport.bottom()).max(0.0)
        };
        if delta != 0.0 {
            list.set_scroll_top(list.scroll_top() + delta.round() as i32);
        }
    }
}
