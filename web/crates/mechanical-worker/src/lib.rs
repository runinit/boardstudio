#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! Mechanical worker cdylib entry point. Implementation lives in `boardstudio-web-worker-host`.

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn resolve_accepted_mechanical_frame(
    frame: &[u8],
    send_preview: &js_sys::Function,
) -> Result<Vec<u8>, wasm_bindgen::JsError> {
    boardstudio_web_worker_host::accepted_mechanical::resolve_accepted_mechanical_frame(
        frame,
        send_preview,
    )
}
