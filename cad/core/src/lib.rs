//! Generated case and PCB profiles and vendor STEP import.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

#[cfg(all(feature = "bench-timing", not(target_arch = "wasm32")))]
pub mod bench_timing;

mod export;
pub use export::{StepBody, export_step, export_step_bodies, export_stl, export_stl_with_report};

pub mod mesh;
mod model;
mod profile;

pub use mesh::MeshBuffers;
pub use profile::{
    ExactModel, GeneratedAnalysisMesh, GeneratedSourceFace, mesh_profile,
    mesh_profile_for_analysis, mesh_profile_for_export, mesh_profile_with_retries,
};

#[cfg(test)]
mod test_support;

mod step;
mod vec3;
pub use step::{
    ImportedStep, StepAccuracy, StepFaceOccurrence, StepImportOptions, StepLineOccurrence,
    StepLinePresentation, StepPrecision, StepSourceFace, StepUncertainty, import_step,
    import_step_with_options, mesh_imported_step,
};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod export_tests;

#[cfg(test)]
mod step_accuracy;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod allocation_tests;

mod collision_qualification;

/// Immutable final-mesh qualification and bounded exact queries.
pub mod qualification;

mod layered;

/// Builds exact case or PCB geometry from prepared millimeter inputs.
///
/// Returns an error for unsupported feature interactions or invalid geometry.
pub use layered::build_layered_case as build_case;

/// Meshes prepared 2.5D geometry directly. Ambiguous and unsupported geometry
/// returns `None` so callers can build the exact model instead.
pub use layered::preview::build as preview_layered_mesh;
