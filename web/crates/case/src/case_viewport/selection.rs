//! Case layer and display selection state.

use crate::case_display::{self, CaseDisplay};
use boardstudio_application::Scope;
use boardstudio_web_ui_model::finding_navigation::CaseTargetSelection;
use dioxus::prelude::*;
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
pub struct CaseSelection {
    pub target: CaseTargetSelection,
    pub display: Signal<BTreeMap<String, CaseDisplay>>,
}

impl CaseSelection {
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
