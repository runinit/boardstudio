use boardstudio_application::{Scope, SnapshotToken};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeTransition {
    pub previous_scope: Option<Scope>,
    pub previous_token: Option<SnapshotToken>,
    pub next_scope: Option<Scope>,
    pub next_token: Option<SnapshotToken>,
}

impl ScopeTransition {
    pub fn matches_current(
        &self,
        observed: Option<&Self>,
        accepted_token: Option<SnapshotToken>,
    ) -> bool {
        observed == Some(self) && accepted_token == self.next_token
    }
}
