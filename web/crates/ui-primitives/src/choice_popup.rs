use crate::dom;
use dioxus::prelude::*;

/// Manage the open state shared by choice controls and dismiss on an outside click
/// even when that click leaves focus inside the popup.
pub(super) fn use_choice_popup(
    controlled: ReadSignal<Option<bool>>,
    default_open: bool,
    on_open_change: Callback<bool>,
) -> (Memo<bool>, Callback<bool>, Signal<Option<dom::Element>>) {
    let (open, update_open) =
        dioxus_primitives::use_controlled(controlled, default_open, on_open_change);
    let set_open = use_callback(move |next| {
        if next != open() {
            update_open.call(next);
        }
    });
    let root = use_signal(|| None::<dom::Element>);

    #[cfg(target_arch = "wasm32")]
    {
        use std::{cell::RefCell, rc::Rc};
        use wasm_bindgen::JsCast;

        let listeners = use_hook(|| {
            Rc::new(RefCell::new(
                None::<(dom::DomEventListener, dom::DomEventListener)>,
            ))
        });
        use_effect(move || {
            // Capture click before app handlers can consume it. Waiting for click
            // keeps the menu in place during a pointer drag or touch scroll.
            *listeners.borrow_mut() = if open()
                && let Some(root) = root()
            {
                let escape_root = root.clone();
                let click = dom::listen_document("click", true, move |event| {
                    let outside = event
                        .target()
                        .and_then(|target| target.dyn_into::<web_sys::Node>().ok())
                        .is_some_and(|target| !root.as_web_sys().contains(Some(&target)));
                    if outside {
                        set_open.call(false);
                    }
                });
                // Consume Escape before an enclosing popover's document listener.
                let escape = dom::listen_document("keydown", true, move |event| {
                    if let Some(key) = event.dyn_ref::<web_sys::KeyboardEvent>()
                        && key.key() == "Escape"
                        && event
                            .target()
                            .and_then(|target| target.dyn_into::<web_sys::Node>().ok())
                            .is_some_and(|target| escape_root.as_web_sys().contains(Some(&target)))
                    {
                        event.prevent_default();
                        event.stop_propagation();
                        set_open.call(false);
                    }
                });
                click.zip(escape)
            } else {
                None
            };
        });
    }

    (open, set_open, root)
}
