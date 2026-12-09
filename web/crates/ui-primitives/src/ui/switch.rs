//! Track and thumb adapted from Rust UI at 7120636e68556ddd023a4ec8e083663c7b745318.
//! See `web/assets/licenses/rust-ui-MIT.txt`. Dioxus Primitives owns switch behavior.

use crate::keyboard::stop_space_pan;
use dioxus::prelude::*;
use dioxus_primitives::switch::{self, SwitchProps};
use dioxus_primitives::{dioxus_attributes::attributes, merge_attributes};

#[component]
pub fn Switch(props: SwitchProps) -> Element {
    let base = attributes!(button {
        class: "group inline-flex h-control-compact min-w-10 shrink-0 cursor-pointer items-center justify-center rounded-md border-0 bg-transparent outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50 max-[960px]:min-h-control-touch max-[960px]:min-w-control-touch [@media(pointer:coarse)]:min-h-control-touch [@media(pointer:coarse)]:min-w-control-touch",
        "data-slot": "switch",
        onkeydown: move |event: KeyboardEvent| {
            if event.key() == Key::Enter {
                event.prevent_default();
            }
            stop_space_pan(event);
        },
    });
    let merged = merge_attributes(vec![base, props.attributes]);
    rsx! {
        switch::Switch {
            checked: props.checked,
            default_checked: props.default_checked,
            disabled: props.disabled,
            required: props.required,
            name: props.name,
            value: props.value,
            on_checked_change: props.on_checked_change,
            attributes: merged,
            span {
                class: "pointer-events-none inline-flex h-5.5 w-10 items-center rounded-full bg-input p-[0.1875rem] motion-safe:transition-colors group-data-[state=checked]:bg-primary",
                "aria-hidden": "true",
                switch::SwitchThumb {
                    "data-slot": "switch-thumb",
                    class: "block size-4 rounded-full bg-background shadow-sm motion-safe:transition-transform group-data-[state=checked]:translate-x-[1.125rem] rtl:group-data-[state=checked]:-translate-x-[1.125rem]",
                }
            }
        }
    }
}
