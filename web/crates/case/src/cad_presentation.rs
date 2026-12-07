//! Canvas lifetime and case controls consume immutable session snapshots.
mod actions;
mod auto_generation;
mod panel;
mod toolbar;

#[cfg(test)]
pub(crate) use actions::CaseBuildReadinessCard;
pub(crate) use actions::{CaseActions, CaseActionsSlot, CaseBuildOutputCard, compute_case_actions};
pub use panel::CasePanel;
pub use toolbar::CaseToolbar;
pub(crate) use toolbar::use_case_toolbar_parts;

use crate::case_generation_lifecycle::{
    AutomaticCaseGeneration, CaseGenerationOwner, CaseGeometryStatus, CaseSceneFidelity,
    case_generation_title,
};
use crate::case_viewport::use_case_scenes;
use crate::mechanical_settings::{MechanicalSettingsSlot, MechanicalSettingsState};
use crate::runtime::{CadScene, MechanicalPackageScope, Runtime};
use crate::shared_viewer::{CaseViewport, CaseViewportSource};
use crate::viewport_camera::current_exact_case;
use boardstudio_application::{AcceptedSnapshot, Durability, GenerationStatus, Lifecycle, Scope};
use boardstudio_model::model::{Finding, MechanicalAssembly, Severity};
use boardstudio_web_runtime::platform;
use boardstudio_web_ui_model::mechanical_export::{
    MechanicalExportOptions, mechanical_export_options_if_cached,
};
use boardstudio_web_ui_model::{ScopedOwner, store::PtrRc, use_app_store};
use boardstudio_web_ui_shared::inspector_primitives::{
    PanelAccordion, PanelSection, StatusBadge, StatusBadgeTone, SummaryCard,
};
use boardstudio_web_ui_shared::stage_toolbar::{
    StageToolbarConfig, StageToolbarGroup, StageToolbarParts, render_stage_toolbar,
    stage_choice_shelf, stage_separator, use_stage_toolbar_state,
};
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertDescription, AlertVariant},
    button::{Button, ButtonVariant},
    checkbox::{Checkbox, CheckboxState},
    field::FieldLabel,
};
use boardstudio_web_ui_shared::viewport_3d::{
    AssemblyView, CameraViewPreset, RenderMode, TransientView, Viewport3dControlBridge,
};
use dioxus::prelude::*;
use std::rc::Rc;

/// Case-scoped transient 3D view state (`Assembled | Exploded | Section`, render
/// mode, hidden lines) shared strictly between [`CaseToolbar`] and `CaseViewport`.
#[derive(Clone, Copy)]
pub(crate) struct CaseTransientView(pub Signal<TransientView>);

#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) mod test_support;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
