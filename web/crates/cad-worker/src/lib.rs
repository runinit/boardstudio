#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! CAD worker cdylib entry point. Implementation lives in `boardstudio-web-worker-host`.

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn start_cad_worker(
    cad_module_url: String,
    load_baked_step: Option<js_sys::Function>,
) -> Result<(), wasm_bindgen::JsValue> {
    boardstudio_web_worker_host::cad_worker::start_cad_worker(cad_module_url, load_baked_step)
}
