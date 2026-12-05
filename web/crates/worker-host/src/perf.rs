//! Lightweight WASM-only User Timing (`performance.measure`) spans for
//! benchmark phase attribution in the page and workers. Compiles to zero-cost
//! no-ops on native targets.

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
            Self { name, start: now() }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = name;
            Self {}
        }
    }
}

/// Current `performance.now()` timestamp in milliseconds on WASM (`-1.0` on native).
#[inline]
pub fn now() -> f64 {
    #[cfg(target_arch = "wasm32")]
    {
        wasm::perf_now()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        -1.0
    }
}

/// Record a `performance.measure(name, { start, end: start + duration_ms })` entry on WASM.
#[inline]
pub fn record_duration(name: &str, start: f64, duration_ms: f64) {
    #[cfg(target_arch = "wasm32")]
    {
        if start >= 0.0 && duration_ms >= 0.0 {
            wasm::perf_measure_range(name, start, start + duration_ms);
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = (name, start, duration_ms);
    }
}

#[cfg(feature = "mechanical")]
#[inline]
pub(crate) fn elapsed_ms(start: f64) -> f64 {
    #[cfg(target_arch = "wasm32")]
    {
        let end = now();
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
export function bsWorkerPerfMeasureRange(name, start, end) {
    if (!(start >= 0) || !(end >= start)) return;
    const p = globalThis.performance;
    if (!p || typeof p.measure !== 'function') return;
    try {
        p.measure(name, { start, end });
    } catch (_) {}
}
"#)]
    extern "C" {
        #[wasm_bindgen(js_name = bsWorkerPerfNow)]
        pub(super) fn perf_now() -> f64;
        #[wasm_bindgen(js_name = bsWorkerPerfMeasure)]
        pub(super) fn perf_measure(name: &str, start: f64);
        #[wasm_bindgen(js_name = bsWorkerPerfMeasureRange)]
        pub(super) fn perf_measure_range(name: &str, start: f64, end: f64);
    }
}
