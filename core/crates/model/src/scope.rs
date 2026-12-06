//! Session-epoch and document/board/instance scope identifiers shared across
//! the headless application session, browser host services, and UI crates.
//!
//! Lives in `boardstudio-model` so `boardstudio-web-host` can key warm 3D/CAD
//! caches by `Scope` and `SessionEpoch` without depending on `boardstudio-application`.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionEpoch(pub u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    pub session_epoch: SessionEpoch,
    pub scope_epoch: u64,
    pub document_id: String,
    pub board_id: String,
    pub instance_id: Option<String>,
}

impl Scope {
    /// Location equality ignoring visit epoch (`scope_epoch`), for display/synthetic scopes.
    pub fn same_location(&self, other: &Self) -> bool {
        self.session_epoch == other.session_epoch
            && self.document_id == other.document_id
            && self.board_id == other.board_id
            && self.instance_id == other.instance_id
    }

    /// Board-level location equality ignoring visit epoch (`scope_epoch`) and focused
    /// instance, for Stage 2 `WiringPlanIdentity` keys.
    pub fn board_location_eq(&self, other: &Self) -> bool {
        self.session_epoch == other.session_epoch
            && self.document_id == other.document_id
            && self.board_id == other.board_id
    }

    pub fn with_board_only(&self) -> Self {
        Self {
            instance_id: None,
            ..self.clone()
        }
    }
}
