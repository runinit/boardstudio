//! Workbench-wide keyboard shortcuts (command palette & undo/redo).
use boardstudio_web_runtime::runtime::Runtime;
use dioxus::prelude::KeyboardEvent;
use dioxus_web::WebEventExt;
use std::rc::Rc;
use wasm_bindgen::JsCast;

pub(super) fn handle_palette_shortcut(
    state: super::command_palette::PaletteState,
    event: &KeyboardEvent,
) -> bool {
    let Some(raw) = event.data().try_as_web_event() else {
        return false;
    };
    if is_palette_shortcut(&raw) {
        event.prevent_default();
        state.show();
        return true;
    }
    false
}

pub(super) fn is_palette_shortcut(raw: &web_sys::KeyboardEvent) -> bool {
    !raw.default_prevented()
        && (raw.ctrl_key() || raw.meta_key())
        && !raw.alt_key()
        && raw.key().eq_ignore_ascii_case("k")
}

/// Mirror the workbench's history shortcuts for focused shell controls as well as canvas.
/// Canvas-specific handling runs first and marks its event prevented, so it remains the owner
/// when the canvas itself is focused and this boundary does not submit the action twice.
pub(super) fn handle_history_shortcut(runtime: Rc<Runtime>, event: KeyboardEvent) {
    let Some(raw) = event.data().try_as_web_event() else {
        return;
    };
    if raw.default_prevented() || is_typing_target(&raw) {
        return;
    }
    if !raw.ctrl_key() && !raw.meta_key() {
        return;
    }
    let key = raw.key();
    let redo = match key.to_ascii_lowercase().as_str() {
        "z" if raw.shift_key() => true,
        "z" => false,
        "y" => true,
        _ => return,
    };
    event.prevent_default();
    if redo {
        let _ = runtime.redo();
    } else {
        let _ = runtime.undo();
    }
}

fn is_typing_target(event: &web_sys::KeyboardEvent) -> bool {
    event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::HtmlElement>().ok())
        .is_some_and(|target| matches!(target.tag_name().as_str(), "INPUT" | "TEXTAREA" | "SELECT"))
}
