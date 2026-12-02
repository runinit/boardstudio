//! Workbench keyboard and focus routing for the mounted Layout SVG.

use crate::canvas_interaction::LayoutInteraction;
use crate::objects::LayoutCommandMenu;
use boardstudio_web_layout_core::interaction::{
    CanvasEvent, CanvasKey, CanvasMode, InteractionEffect,
};
use boardstudio_web_ui_shared::dom;
use dioxus::prelude::*;

#[derive(Clone, Copy, PartialEq)]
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
    use_context_provider(|| {
        boardstudio_web_ui_shared::canvas_surface::PanUiSignal(interaction.pan_ui())
    });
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
        let target = dom::event_target(event);
        let typing = target.as_ref().is_some_and(|element| {
            dom::closest(
                element,
                "input, textarea, select, [contenteditable]:not([contenteditable='false'])",
            )
            .is_some()
        });
        let mut code = CanvasKey::new(&event.key().to_string(), &event.code().to_string());
        let modifiers = event.modifiers();
        if code == CanvasKey::PanTool && (modifiers.ctrl() || modifiers.meta() || modifiers.alt()) {
            code = CanvasKey::Other;
        }
        let canvas = layout
            || (canvas
                && (code == CanvasKey::Escape
                    || target.as_ref().is_some_and(|element| {
                        dom::closest(element, "svg[role='group']").is_some()
                    })));
        // No native capture-phase keydown listener prevents default (the only
        // native keydown listener is the bubble-phase Escape closer), so the
        // synthetic flag covers every prevention this handler can observe.
        let prevented = !event.default_action_enabled();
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
        self.dispatch(CanvasEvent::KeyUp(CanvasKey::new(
            &event.key().to_string(),
            &event.code().to_string(),
        )));
    }

    pub fn focusout(self, event: FocusEvent) {
        let remains_inside = dom::event_target(&event)
            .and_then(|target| dom::closest(&target, "#m1-workbench"))
            .zip(dom::focus_related_target(&event))
            .is_some_and(|(root, related)| dom::contains(&root, &related));
        if !remains_inside {
            self.dispatch(CanvasEvent::Blur);
        }
    }

    /// Pointer motion and release anywhere in the workbench keep `control_down`
    /// honest when the keyup was missed (focus on `<body>` or the pointer outside
    /// the SVG). `sync_control` peeks, so normal motion neither subscribes nor
    /// re-renders; only an actual modifier change publishes.
    pub fn pointermove(self, event: PointerEvent) {
        self.interaction.sync_control(event.modifiers().ctrl());
    }

    pub fn pointerup(mut self, event: PointerEvent) {
        use dioxus::html::input_data::MouseButton;
        self.interaction.sync_control(event.modifiers().ctrl());
        // Dismiss the open toolbar shelf on release rather than pointerdown so
        // collapsing the 42px shelf never shifts the canvas under an active click or drag.
        if event.trigger_button() == Some(MouseButton::Primary)
            && self.menu.peek().is_some()
            && !dom::event_target(&event).is_some_and(|target| {
                dom::closest(&target, "#m1-layout-command-pill, #m1-layout-toolbar-shelf").is_some()
            })
        {
            self.menu.set(None);
        }
    }

    pub fn pointerdown(self, event: PointerEvent) {
        self.interaction.sync_control(event.modifiers().ctrl());
    }
}

pub fn focus_workbench_if_body() {
    // An open modal owns focus even when the click inside it left `<body>` active;
    // recovering the workbench then would strand keyboard input behind the dialog.
    if dom::query(
        "[data-state='open'] [aria-modal='true'], [aria-modal='true'][data-state='open'], dialog[open]",
    )
    .is_some()
    {
        return;
    }
    if dom::document_active_element().is_some_and(|element| dom::tag_name(&element) == "BODY")
        && let Some(main) = dom::get_element_by_id("m1-workbench")
    {
        dom::focus_prevent_scroll(&main);
    }
}
