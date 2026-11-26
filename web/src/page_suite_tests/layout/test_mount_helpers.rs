//! Shared browser mounting and Editor fixtures for the page tests.
use super::*;
use futures_util::future::{AbortHandle, Abortable};
use std::ops::Deref;

pub(super) mod canvas;

pub(super) struct MountedRoot {
    root: web_sys::Element,
    renderer: AbortHandle,
}

impl Deref for MountedRoot {
    type Target = web_sys::Element;

    fn deref(&self) -> &Self::Target {
        &self.root
    }
}

impl Drop for MountedRoot {
    fn drop(&mut self) {
        self.renderer.abort();
        self.root.remove();
    }
}

pub(super) fn mount(dom: VirtualDom, id: Option<&str>) -> MountedRoot {
    let document = web_sys::window().unwrap().document().unwrap();
    let root = document.create_element("div").unwrap();
    if let Some(id) = id {
        root.set_id(id);
    }
    document.body().unwrap().append_child(&root).unwrap();
    let config = dioxus_web::Config::new().rootnode(root.clone().into());
    let (renderer, registration) = AbortHandle::new_pair();
    wasm_bindgen_futures::spawn_local(async move {
        let _ = Abortable::new(dioxus_web::run(dom, config), registration).await;
    });
    MountedRoot { root, renderer }
}
