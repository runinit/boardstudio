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

use boardstudio_web_ui_shared::viewport_3d::TransientView;
use dioxus::prelude::*;

/// Case-scoped transient 3D view state (`Assembled | Exploded | Section`, render
/// mode, hidden lines) shared strictly between [`CaseToolbar`] and `CaseViewport`.
#[derive(Clone, Copy)]
pub(crate) struct CaseTransientView(pub Signal<TransientView>);

#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) mod test_support;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
