//! Lightweight WASM-only User Timing (`performance.measure`) spans for
//! benchmark phase attribution. Compiles to zero-cost no-ops on native targets
//! and uses inline JS so `web-sys` feature sets stay untouched across the
//! workspace.

/// RAII guard that records a `performance.measure(name, { start })` entry on
/// drop in WASM builds, and compiles to a no-op on native targets.
pub struct PerfSpan {
    #[cfg(target_arch = "wasm32")]
    name: &'static str,
    #[cfg(target_arch = "wasm32")]
    start: f64,
}

impl PerfSpan {
    #[inline]
    pub fn new(name: &'static str) -> Self {
        #[cfg(target_arch = "wasm32")]
        {
            Self {
                name,
                start: wasm::perf_now(),
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = name;
            Self {}
        }
    }
}

#[cfg(target_arch = "wasm32")]
impl Drop for PerfSpan {
    #[inline]
    fn drop(&mut self) {
        wasm::perf_measure(self.name, self.start);
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen(inline_js = r#"
export function bsPerfNow() {
    const p = globalThis.performance;
    return p && typeof p.now === 'function' ? p.now() : -1;
}
export function bsPerfMeasure(name, start) {
    if (!(start >= 0)) return;
    const p = globalThis.performance;
    if (!p || typeof p.measure !== 'function') return;
    try {
        p.measure(name, { start });
    } catch (_) {}
}
"#)]
    extern "C" {
        #[wasm_bindgen(js_name = bsPerfNow)]
        pub(super) fn perf_now() -> f64;
        #[wasm_bindgen(js_name = bsPerfMeasure)]
        pub(super) fn perf_measure(name: &str, start: f64);
    }
}
