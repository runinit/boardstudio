//! Native-testable state transitions shared by the mounted mirrored-pair owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairFormStage {
    Setup,
    Preparing,
    Placement,
    Pending,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PairFormState<T> {
    pub stage: PairFormStage,
    pub values: T,
}

impl<T> PairFormState<T> {
    pub fn new(values: T) -> Self {
        Self {
            stage: PairFormStage::Setup,
            values,
        }
    }

    pub fn setup_is_visible(&self) -> bool {
        self.stage != PairFormStage::Placement
    }

    pub fn setup_is_editable(&self) -> bool {
        self.stage == PairFormStage::Setup
    }
}

pub fn pair_cancel_is_allowed(active_owner: bool, save_pending: bool) -> bool {
    active_owner && !save_pending
}
