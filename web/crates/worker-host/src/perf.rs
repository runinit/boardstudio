//! Lightweight WASM-only User Timing (`performance.measure`) spans for worker
//! phase attribution. Compiles to zero-cost no-ops on native targets.

/// RAII guard that records a `performance.measure(name, { start })` entry on
/// drop in WASM builds, and compiles to a no-op on native targets.
pub(crate) struct PerfSpan {
    #[cfg(target_arch = "wasm32")]
    name: &'static str,
    #[cfg(target_arch = "wasm32")]
    start: f64,
}

impl PerfSpan {
    #[inline]
    pub(crate) fn new(name: &'static str) -> Self {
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

#[inline]
pub(crate) fn now() -> f64 {
    #[cfg(target_arch = "wasm32")]
    {
        wasm::perf_now()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        -1.0
    }
}

#[inline]
pub(crate) fn elapsed_ms(start: f64) -> f64 {
    #[cfg(target_arch = "wasm32")]
    {
        let end = wasm::perf_now();
        if start >= 0.0 && end >= start {
            end - start
        } else {
            0.0
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = start;
        0.0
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
export function bsWorkerPerfNow() {
    const p = globalThis.performance;
    return p && typeof p.now === 'function' ? p.now() : -1;
}
export function bsWorkerPerfMeasure(name, start) {
    if (!(start >= 0)) return;
    const p = globalThis.performance;
    if (!p || typeof p.measure !== 'function') return;
    try {
        p.measure(name, { start });
    } catch (_) {}
}
"#)]
    extern "C" {
        #[wasm_bindgen(js_name = bsWorkerPerfNow)]
        pub(super) fn perf_now() -> f64;
        #[wasm_bindgen(js_name = bsWorkerPerfMeasure)]
        pub(super) fn perf_measure(name: &str, start: f64);
    }
}
