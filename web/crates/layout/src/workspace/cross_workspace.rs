//! Cross-workspace components exported by Layout for PCB, Export, and Setup Guide.

use crate::objects;
use crate::workspace::runtime_providers::LayoutRuntimeHandle;
use dioxus::prelude::*;

/// Inline matrix setup panel mounted inside the Setup Guide Layout step.
#[component]
pub fn GuideMatrixSetupPanel() -> Element {
    let bundle = use_context::<LayoutRuntimeHandle>().current();
    let matrix_setup = bundle.matrix_setup;
    let Some(mut projection) = matrix_setup.projection.clone() else {
        return rsx! {};
    };
    projection.can_cancel &= bundle.matrix_count > 0;
    rsx! {
        objects::MatrixSetup {
            projection,
            on_cancel: matrix_setup.on_cancel,
            on_create: matrix_setup.on_create,
        }
    }
}
