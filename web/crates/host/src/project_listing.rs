//! Portable saved-project listing types shared by the browser store and the
//! native memory store, so UI crates name one type on every target.
use boardstudio_model::model::ProjectDoc;

/// Saved documents plus the records that failed to decode.
#[derive(Clone, Debug, Default)]
pub struct ProjectListing {
    pub documents: Vec<ProjectDoc>,
    pub unreadable: Vec<UnreadableProject>,
}

/// A saved record that failed to decode; the key re-opens it for raw download
/// or deletion.
#[derive(Clone, Debug)]
pub struct UnreadableProject {
    pub key: RawProjectKey,
    pub label: String,
    pub error: String,
}

/// Opaque saved-record key: the IndexedDB key on wasm. Never constructed
/// natively because the memory store only holds decoded documents.
#[derive(Clone, Debug)]
pub struct RawProjectKey {
    #[cfg(target_arch = "wasm32")]
    inner: wasm_bindgen::JsValue,
    #[cfg(not(target_arch = "wasm32"))]
    #[allow(dead_code)]
    inner: (),
}

#[cfg(target_arch = "wasm32")]
impl RawProjectKey {
    pub(crate) fn from_js(key: wasm_bindgen::JsValue) -> Self {
        Self { inner: key }
    }

    pub(crate) fn as_js(&self) -> &wasm_bindgen::JsValue {
        &self.inner
    }
}
