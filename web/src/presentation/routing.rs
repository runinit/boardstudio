use super::*;

/// Stable session-wide action callbacks provided via Dioxus context above both
/// `RoutedWorkspace` and `WorkspaceOutlet`.
#[derive(Clone, Copy)]
pub(crate) struct WorkbenchActions {
    pub(crate) select_tree: EventHandler<objects::TreeSelectRequest>,
    pub(crate) navigate: EventHandler<(Scope, String, Option<String>)>,
    pub(crate) nudge_tree: EventHandler<objects::TreeNudgeRequest>,
    pub(crate) browse_parts: EventHandler<()>,
    pub(crate) select_module: EventHandler<String>,
}
