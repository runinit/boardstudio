//! Setup Guide, project-name editing, and new-keyboard creation settlement.
#[cfg(any(target_arch = "wasm32", test))]
pub mod controller;
#[cfg(target_arch = "wasm32")]
pub mod creation;
#[cfg(target_arch = "wasm32")]
pub mod guide_ui;
#[cfg(target_arch = "wasm32")]
pub mod project_name;

#[cfg(target_arch = "wasm32")]
pub use boardstudio_web_ui_model::setup_guide::SetupGuidePreferencesSignal;
pub use boardstudio_web_ui_model::setup_guide::{
    CreationSettlement, GuideReveal, PanelReveal, SetupGuidePreferences, SetupGuideStage,
    SetupGuideStageStatus, accepted_name_change, creation_settlement, panel_reveal, stage_detail,
    stage_statuses,
};
pub use boardstudio_web_ui_model::state::{PendingNewKeyboard, SetupGuideRequest};

#[cfg(target_arch = "wasm32")]
pub use controller::{
    SetupGuideController, SetupGuideControllerInput, SetupGuideFeaturePanels, SetupWorkspaceState,
    use_setup_guide_controller, use_setup_workspace_state,
};
#[cfg(target_arch = "wasm32")]
pub use creation::use_keyboard_creation;
#[cfg(target_arch = "wasm32")]
pub use guide_ui::{
    ProjectSetupGuide, SetupHardwarePreview, activate_stage, focus_settings, read_preferences,
    reveal_panels, write_preferences,
};
#[cfg(target_arch = "wasm32")]
pub use project_name::{SetupProjectNameEdit, use_setup_project_name};
