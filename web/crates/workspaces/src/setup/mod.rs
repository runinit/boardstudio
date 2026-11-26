//! Setup Guide, project-name editing, and new-keyboard creation settlement.
pub mod controller;
pub mod creation;
pub mod guide_ui;
pub mod project_name;

pub use boardstudio_web_ui_model::setup_guide::SetupGuidePreferencesSignal;
pub use boardstudio_web_ui_model::setup_guide::{
    CreationSettlement, GuideReveal, PanelReveal, SetupGuidePreferences, SetupGuideStage,
    creation_settlement, panel_reveal, stage_readiness,
};
pub use boardstudio_web_ui_model::state::{PendingNewKeyboard, SetupGuideRequest};

pub use controller::{SetupGuideChromeInput, use_setup_guide_chrome};
pub use creation::use_keyboard_creation;
pub use guide_ui::{
    ProjectSetupGuide, SetupHardwarePreview, activate_stage, focus_settings, read_preferences,
    reveal_panels, write_preferences,
};
pub use project_name::{SetupProjectNameEdit, use_setup_project_name};
