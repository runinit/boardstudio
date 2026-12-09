//! Look in the style of rust-ui (`app_crates/registry/src/ui/toast.rs` at
//! <https://github.com/rust-ui/ui> commit `7120636e68556ddd023a4ec8e083663c7b745318`) (MIT, see
//! `web/assets/licenses/rust-ui-MIT.txt`). Upstream changes are pulled in by hand.
//!
//! Behaviour is `dioxus_primitives::toast` (rev `9a758255`); the wrapper shape follows that
//! crate's styled preview component. Edits to the upstream file:
//! - upstream's own state, inline `<script>` and document listeners are replaced by the primitive;
//! - rust-ui classes go on the primitive's parts through `merge_attributes`, so a caller's `class` is
//!   appended, not `merge_classes`d;
//! - every part carries a `data-slot` (theme contract section 9);
//! - upstream's `show_toast` builds toasts with `document::eval` and a script outside the registry; here the
//! -   primitive's provider and `use_toast()` drive a lower-left stack using Arc UI's
//! -   overlapping cards and hover/focus reveal (https://uiarc.dev/components/toast-stack);
//! - ticket 008 uses one atomic status announcement; Escape stays with the surrounding workspace.

use std::time::Duration;

use dioxus::prelude::*;
use dioxus_primitives::toast::{self, ToastProps, ToastType};
use dioxus_primitives::{dioxus_attributes::attributes, merge_attributes};

use super::icons::{Check, CircleDot, TriangleAlert, X};

pub use dioxus_primitives::toast::{ToastOptions, use_toast};

#[component]
fn StyledToast(props: ToastProps) -> Element {
    let (kind, icon) = match props.toast_type {
        ToastType::Success => ("Success", rsx! { Check {} }),
        ToastType::Error => ("Error", rsx! { TriangleAlert {} }),
        ToastType::Warning => ("Warning", rsx! { TriangleAlert {} }),
        ToastType::Info => ("Info", rsx! { CircleDot {} }),
    };
    let base = attributes!(div {
        class: "workbench-toast-card",
        "data-slot": "toast",
        role: "status",
        aria_atomic: "true",
        aria_modal: Option::<String>::None,
        tabindex: "-1",
    });
    let merged = merge_attributes(vec![base, props.attributes]);
    rsx! {
        toast::Toast {
            id: props.id,
            index: props.index,
            title: props.title,
            description: props.description,
            toast_type: props.toast_type,
            on_close: props.on_close,
            permanent: props.permanent,
            duration: props.duration,
            attributes: merged,
            span { class: "workbench-toast-icon", "aria-hidden": "true", {icon} }
            toast::ToastContent { role: "none", "data-slot": "toast-content",
                span { class: "sr-only", "{kind}: " }
                toast::ToastTitle { "data-slot": "toast-title" }
                toast::ToastDescription { "data-slot": "toast-description" }
            }
            toast::ToastCloseButton {
                "data-slot": "toast-close",
                aria_label: "Dismiss notification",
                X {}
            }
        }
    }
}

#[component]
pub fn ToastProvider(
    #[props(default = ReadSignal::new(Signal::new(Some(Duration::from_secs(5)))))] default_duration: ReadSignal<
        Option<Duration>,
    >,
    #[props(default = ReadSignal::new(Signal::new(10)))] max_toasts: ReadSignal<usize>,
    #[props(extends = GlobalAttributes)] attributes: Vec<Attribute>,
    children: Element,
) -> Element {
    let base = attributes!(div {
        class: "workbench-toast-stack",
        "data-slot": "toast-provider",
    });
    let merged = merge_attributes(vec![base, attributes]);
    let render_toast = use_callback(|p: toast::ToastPropsWithOwner| rsx! { StyledToast { ..p } });
    rsx! {
        toast::ToastProvider {
            default_duration,
            max_toasts,
            render_toast,
            attributes: merged,
            {children}
        }
    }
}
