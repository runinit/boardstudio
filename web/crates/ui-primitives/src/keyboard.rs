//! Shared keyboard-event guards for canvas-adjacent controls.
use crate::dom::raw_stop_propagation_event;
use dioxus::prelude::KeyboardEvent;

/// Keep Space activation on controls from starting canvas pan: native control
/// activation must not become the canvas's Space-pan shortcut.
pub fn stop_space_pan(event: KeyboardEvent) {
    if event.key().to_string() == " " {
        event.stop_propagation();
        raw_stop_propagation_event(&event);
    }
}
