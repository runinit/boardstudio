//! Workbench keyboard and focus routing for the mounted Layout SVG.

use crate::canvas_interaction::LayoutInteraction;
use crate::objects::LayoutCommandMenu;
use boardstudio_web_layout_core::interaction::{
    CanvasEvent, CanvasKey, CanvasMode, InteractionEffect,
};
use dioxus::prelude::*;
use dioxus_web::WebEventExt;
use wasm_bindgen::JsCast;

#[derive(Clone, Copy)]
pub struct LayoutInput {
    pub keyboard: CopyValue<Option<EventHandler<KeyboardEvent>>>,
    pub cancel_placement: CopyValue<Option<EventHandler<CanvasMode>>>,
    pub relation_escape: CopyValue<Option<EventHandler<()>>>,
    pub menu: Signal<Option<LayoutCommandMenu>>,
    interaction: LayoutInteraction,
}

pub fn use_layout_input() -> LayoutInput {
    let interaction = crate::canvas_interaction::use_layout_interaction();
    use_context_provider(|| interaction);
    let input = LayoutInput {
        keyboard: use_hook(|| CopyValue::new(None)),
        cancel_placement: use_hook(|| CopyValue::new(None)),
        relation_escape: use_hook(|| CopyValue::new(None)),
        menu: use_signal(|| None),
        interaction,
    };
    use_context_provider(|| input)
}

impl LayoutInput {
    pub fn interaction(self) -> LayoutInteraction {
        self.interaction
    }

    pub fn dispatch(self, event: CanvasEvent) -> Vec<InteractionEffect> {
        let effects = self.interaction.handle(event);
        for effect in &effects {
            if let InteractionEffect::Cancel(
                mode @ (CanvasMode::PlacingPart
                | CanvasMode::PlacingMatrix
                | CanvasMode::PlacingMirroredPair),
            ) = effect
                && let Some(cancel) = *self.cancel_placement.peek()
            {
                cancel.call(*mode);
            }
        }
        effects
    }

    pub fn keydown(self, event: &KeyboardEvent, layout: bool, canvas: bool) {
        let Some(key) = event.data().try_as_web_event() else {
            return;
        };
        let target = event_target(&key);
        let typing = target.as_ref().is_some_and(|element| {
            element
                .closest(
                    "input, textarea, select, [contenteditable]:not([contenteditable='false'])",
                )
                .ok()
                .flatten()
                .is_some()
        });
        let code = CanvasKey::new(&key.key(), &key.code());
        let canvas = layout
            || (canvas
                && (code == CanvasKey::Escape
                    || target.as_ref().is_some_and(|element| {
                        element
                            .closest("svg[role='group']")
                            .ok()
                            .flatten()
                            .is_some()
                    })));
        let prevented = key.default_prevented() || !event.default_action_enabled();
        if self
            .dispatch(CanvasEvent::KeyDown {
                key: code,
                layout,
                canvas,
                typing,
                prevented,
            })
            .contains(&InteractionEffect::PreventDefault)
        {
            event.prevent_default();
        } else if layout && !typing && !prevented {
            if code == CanvasKey::Escape
                && let Some(escape) = *self.relation_escape.peek()
            {
                escape.call(());
                event.prevent_default();
            } else if let Some(keyboard) = *self.keyboard.peek() {
                keyboard.call(event.clone());
            }
        }
    }

    pub fn keyup(self, event: KeyboardEvent) {
        if let Some(key) = event.data().try_as_web_event() {
            self.dispatch(CanvasEvent::KeyUp(CanvasKey::new(&key.key(), &key.code())));
        }
    }

    pub fn focusout(self, event: FocusEvent) {
        let Some(focus) = event.data().try_as_web_event() else {
            return;
        };
        let remains_inside = event_target(&focus)
            .and_then(|target| target.closest("#m1-workbench").ok().flatten())
            .zip(
                focus
                    .related_target()
                    .and_then(|target| target.dyn_into::<web_sys::Node>().ok()),
            )
            .is_some_and(|(root, related)| root.contains(Some(&related)));
        if !remains_inside {
            self.dispatch(CanvasEvent::Blur);
        }
    }

    /// Pointer motion and release anywhere in the workbench keep `control_down`
    /// honest when the keyup was missed (focus on `<body>` or the pointer outside
    /// the SVG). `sync_control` peeks, so normal motion neither subscribes nor
    /// re-renders; only an actual modifier change publishes.
    pub fn pointermove(self, event: PointerEvent) {
        if let Some(pointer) = event.data().try_as_web_event() {
            self.interaction.sync_control(pointer.ctrl_key());
        }
    }

    pub fn pointerup(self, event: PointerEvent) {
        if let Some(pointer) = event.data().try_as_web_event() {
            self.interaction.sync_control(pointer.ctrl_key());
        }
    }

    pub fn pointerdown(mut self, event: PointerEvent) {
        let Some(pointer) = event.data().try_as_web_event() else {
            return;
        };
        self.interaction.sync_control(pointer.ctrl_key());
        if pointer.button() != 0 {
            return;
        }
        if self.menu.peek().is_some()
            && !event_target(&pointer).is_some_and(|target| {
                target
                    .closest(
                        "#m1-layout-command-pill, [data-slot='collapsible']:has(#m1-layout-snap-trigger)",
                    )
                    .ok()
                    .flatten()
                    .is_some()
            })
        {
            self.menu.set(None);
        }
    }
}

pub fn focus_workbench_if_body() {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    // An open modal owns focus even when the click inside it left `<body>` active;
    // recovering the workbench then would strand keyboard input behind the dialog.
    if document
        .query_selector(
            "[data-state='open'] [aria-modal='true'], [aria-modal='true'][data-state='open'], dialog[open]",
        )
        .ok()
        .flatten()
        .is_some()
    {
        return;
    }
    if document
        .active_element()
        .is_some_and(|element| element.tag_name() == "BODY")
        && let Some(main) = document
            .get_element_by_id("m1-workbench")
            .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok())
    {
        let options = web_sys::FocusOptions::new();
        options.set_prevent_scroll(true);
        let _ = main.focus_with_options(&options);
    }
}

fn event_target(event: &web_sys::Event) -> Option<web_sys::Element> {
    event.target()?.dyn_into().ok()
}
