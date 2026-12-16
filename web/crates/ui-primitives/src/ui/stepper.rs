//! Copied from rust-ui: `app_crates/registry/src/ui/stepper.rs` at
//! <https://github.com/rust-ui/ui> commit `7120636e68556ddd023a4ec8e083663c7b745318` (MIT, see
//! `web/assets/licenses/rust-ui-MIT.txt`). Upstream changes are pulled in by hand.
//!
//! Only the vertical status display is used. The containing accordion owns navigation.

use dioxus::prelude::*;

#[component]
pub fn Stepper(active: bool, ready: bool, number: usize, title: String) -> Element {
    // Readiness is independent of the active step and of the order of steps.
    let state = if active {
        "Active"
    } else if ready {
        "Completed"
    } else {
        "Pending"
    };
    let colors = if active || ready {
        "bg-primary text-primary-foreground"
    } else {
        "bg-background text-muted-foreground"
    };
    rsx! {
        div {
            "data-slot": "stepper", "data-name": "Stepper", "data-orientation": "Vertical",
            class: "flex w-full flex-col",
            div {
                "data-slot": "stepper-item", "data-name": "StepperItem", "data-state": state,
                class: "group/stepper-item relative flex flex-1 flex-row items-start gap-2",
                span {
                    "data-slot": "stepper-indicator", "data-name": "StepperIndicator", "aria-hidden": "true",
                    class: "relative z-10 flex size-8 shrink-0 items-center justify-center rounded-full text-sm font-medium transition-colors {colors}",
                    if ready { "✓" } else { "{number}" }
                }
                div {
                    "data-slot": "stepper-title", "data-name": "StepperTitle",
                    class: "text-sm font-medium text-foreground transition-colors group-data-[state=Pending]/stepper-item:text-muted-foreground",
                    "{title}"
                }
            }
        }
    }
}
