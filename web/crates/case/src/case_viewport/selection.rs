//! Case layer and display selection state.

use crate::case_display::{self, CaseDisplay};
use boardstudio_application::{Scope, SnapshotToken};
use dioxus::prelude::*;
use std::collections::BTreeMap;

pub use boardstudio_web_ui_model::finding_navigation::LayerSelection;

#[derive(Clone, Copy)]
pub struct CaseSelection {
    pub layer: Signal<Option<LayerSelection>>,
    pub display: Signal<BTreeMap<String, CaseDisplay>>,
}

impl CaseSelection {
    pub fn layer_id(self, scope: &Scope) -> String {
        self.layer
            .read()
            .as_ref()
            .filter(|selection| &selection.scope == scope)
            .map(|selection| selection.id.clone())
            .unwrap_or_default()
    }

    pub fn select_layer(mut self, scope: Scope, id: String) {
        self.layer.set(Some(LayerSelection {
            scope,
            id,
            focus: None,
        }));
    }

    pub fn focus_layer(mut self, scope: Scope, token: SnapshotToken, revision: u64, id: String) {
        self.layer.set(Some(LayerSelection {
            scope,
            id,
            focus: Some((token, revision)),
        }));
    }

    pub fn clear_layer_for_scope(mut self, scope: &Scope) {
        if self
            .layer
            .read()
            .as_ref()
            .is_some_and(|selection| &selection.scope == scope)
        {
            self.layer.set(None);
        }
    }

    pub fn display_value(self, scope: &Scope) -> CaseDisplay {
        let key = case_display::display_storage_key(scope);
        self.display
            .read()
            .get(&key)
            .cloned()
            .unwrap_or_else(|| case_display::load_display(&key))
    }

    pub fn save_display(mut self, scope: &Scope, display: CaseDisplay) {
        let key = case_display::display_storage_key(scope);
        self.display.write().insert(key.clone(), display.clone());
        case_display::store_display(&key, &display);
    }
}
