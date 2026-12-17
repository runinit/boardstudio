//! Rust entry points for BoardStudio Core.

pub use boardstudio_core_artifact::artifact;
pub use boardstudio_core_electronics::{electrical, electrical_peripherals};
pub use boardstudio_core_engine::{
    CommittedScene, CoreEngine, EditOutcome, ResolvedDoc, archive,
    companion_placement_disabled_reason, firmware, project_document,
};
pub use boardstudio_core_kernel::matrix::kernel as layout_kernel;
pub use boardstudio_core_kernel::matrix::layout::{
    evaluated_part_pose, is_matrix_key, proposed_creation_gap,
};
pub use boardstudio_core_kernel::{document_format, generators, hash, outline_edit};
pub use boardstudio_core_mechanical::mechanical;
#[cfg(any(test, feature = "test-support"))]
pub use boardstudio_core_mechanical::test_support;
pub use boardstudio_model::case_readiness::case_preparation_ready;
pub use boardstudio_model::{electrical_jumpers, electrical_profiles, model};

