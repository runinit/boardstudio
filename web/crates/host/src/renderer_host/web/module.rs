use crate::dom::js_error;
use js_sys::{Function, Object, Promise, Reflect};
use std::cell::RefCell;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

thread_local! {
    static RENDERER_MODULE: RefCell<Option<Promise>> = const { RefCell::new(None) };
    static RENDERER_MODULE_READY: RefCell<Option<JsValue>> = const { RefCell::new(None) };
}

/// Loaded renderer module namespace. Viewport code holds it opaquely;
/// only the wasm backend unwraps it for `mount`.
pub struct RendererModule(JsValue);

impl RendererModule {
    pub(super) fn renderer_constructor(&self) -> Result<Function, String> {
        Reflect::get(&self.0, &"Renderer".into())
            .and_then(JsCast::dyn_into::<Function>)
            .map_err(js_error)
    }

    /// Test seam for the page suite's renderer tests, which mount a mock module.
    pub fn for_tests(module: JsValue) -> Self {
        Self(module)
    }
}

/// Synchronously return the prewarmed renderer module when it has already loaded,
/// avoiding a JS Promise microtask + Dioxus `spawn` round-trip on warm 3D mounts.
pub fn cached_renderer_module() -> Option<RendererModule> {
    RENDERER_MODULE_READY.with(|slot| slot.borrow().clone().map(RendererModule))
}

pub async fn renderer_module() -> Result<RendererModule, String> {
    if let Some(module) = cached_renderer_module() {
        return Ok(module);
    }
    renderer_module_js().await.map(RendererModule)
}

/// Raw module namespace for `JsValue`-native consumers (model decoding);
/// viewport code uses the opaque [`RendererModule`] instead.
pub async fn renderer_module_js() -> Result<JsValue, String> {
    if let Some(ready) = RENDERER_MODULE_READY.with(|slot| slot.borrow().clone()) {
        return Ok(ready);
    }
    let promise = RENDERER_MODULE.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some(promise) = slot.as_ref() {
            return Ok(promise.clone());
        }
        let url = resource_url("assets/renderer/boardstudio_renderer_wasm.js")?;
        let load = Function::new_with_args(
            "url",
            "return import(url).then(async module => { await module.default(); return module; })",
        );
        let promise = load
            .call1(&JsValue::NULL, &url.into())
            .and_then(JsCast::dyn_into::<Promise>)
            .map_err(js_error)?;
        *slot = Some(promise.clone());
        let settle_promise = promise.clone();
        // Attach settlement off the caller's future so cancelling
        // `prewarm_renderer_module()` never misses marking the module ready
        // (or clearing a failed promise for retry).
        wasm_bindgen_futures::spawn_local(async move {
            match JsFuture::from(settle_promise.clone()).await {
                Ok(module) => {
                    RENDERER_MODULE_READY.with(|ready| {
                        *ready.borrow_mut() = Some(module);
                    });
                }
                Err(_) => {
                    RENDERER_MODULE.with(|cached| {
                        let mut cached = cached.borrow_mut();
                        if cached.as_ref().is_some_and(|existing| {
                            Object::is(existing.as_ref(), settle_promise.as_ref())
                        }) {
                            cached.take();
                        }
                    });
                }
            }
        });
        Ok::<_, String>(promise)
    })?;
    let result = JsFuture::from(promise.clone()).await.map_err(js_error);
    match &result {
        Ok(module) => {
            RENDERER_MODULE_READY.with(|slot| {
                *slot.borrow_mut() = Some(module.clone());
            });
        }
        Err(_) => {
            RENDERER_MODULE.with(|slot| {
                let mut slot = slot.borrow_mut();
                if slot
                    .as_ref()
                    .is_some_and(|cached| Object::is(cached.as_ref(), promise.as_ref()))
                {
                    slot.take();
                }
            });
        }
    }
    result
}

fn resource_url(path: &str) -> Result<String, String> {
    let location = web_sys::window()
        .ok_or("Renderer window unavailable")?
        .location();
    let path_name = location.pathname().map_err(js_error)?;
    let origin = location.origin().map_err(js_error)?;
    let base = if path_name.starts_with("/boardstudio/") || path_name == "/boardstudio" {
        "/boardstudio"
    } else {
        ""
    };
    Ok(format!("{origin}{base}/{path}"))
}
