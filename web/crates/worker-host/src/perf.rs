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
    use js_sys::{Function, Object, Reflect};
    use wasm_bindgen::{JsCast, JsValue};

    fn performance() -> Option<JsValue> {
        let perf = Reflect::get(&js_sys::global(), &JsValue::from_str("performance")).ok()?;
        (!perf.is_null() && !perf.is_undefined()).then_some(perf)
    }

    pub(super) fn perf_now() -> f64 {
        let Some(perf) = performance() else {
            return -1.0;
        };
        let Ok(now_fn) = Reflect::get(&perf, &JsValue::from_str("now")) else {
            return -1.0;
        };
        let Ok(now_fn) = now_fn.dyn_into::<Function>() else {
            return -1.0;
        };
        now_fn
            .call0(&perf)
            .ok()
            .and_then(|v| v.as_f64())
            .unwrap_or(-1.0)
    }

    pub(super) fn perf_measure(name: &str, start: f64) {
        if !start.is_finite() || start < 0.0 {
            return;
        }
        let Some(perf) = performance() else {
            return;
        };
        let Ok(measure_fn) = Reflect::get(&perf, &JsValue::from_str("measure")) else {
            return;
        };
        let Ok(measure_fn) = measure_fn.dyn_into::<Function>() else {
            return;
        };
        let opts = Object::new();
        let _ = Reflect::set(
            &opts,
            &JsValue::from_str("start"),
            &JsValue::from_f64(start),
        );
        let _ = measure_fn.call2(&perf, &JsValue::from_str(name), &opts);
    }

    pub(super) fn perf_measure_range(name: &str, start: f64, end: f64) {
        if !start.is_finite() || start < 0.0 || !end.is_finite() || end < start {
            return;
        }
        let Some(perf) = performance() else {
            return;
        };
        let Ok(measure_fn) = Reflect::get(&perf, &JsValue::from_str("measure")) else {
            return;
        };
        let Ok(measure_fn) = measure_fn.dyn_into::<Function>() else {
            return;
        };
        let opts = Object::new();
        let _ = Reflect::set(
            &opts,
            &JsValue::from_str("start"),
            &JsValue::from_f64(start),
        );
        let _ = Reflect::set(&opts, &JsValue::from_str("end"), &JsValue::from_f64(end));
        let _ = measure_fn.call2(&perf, &JsValue::from_str(name), &opts);
    }
}
