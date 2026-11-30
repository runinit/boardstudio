#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

mod model;
pub use model::{
    AnalysisHandle, analyze_generated_body, bake_bundled_step_model, build_assembly,
    build_assembly_json, build_case, build_case_json, build_keycaps, export_cached_assembly,
    export_cached_assembly_json, export_stl_body, preview_body, preview_body_json,
    query_collision_mesh_pair, query_qualified_collision_mesh_pair, read_baked_step_model,
    read_step_model, warm_exact_body_json,
};
