#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

mod model;
pub use model::{
    AnalysisHandle, analyze_generated_body, bake_bundled_step_model, build_keycaps,
    export_cached_assembly_json, export_stl_body, preview_body_json, query_collision_mesh_pair,
    query_qualified_collision_mesh_pair, read_baked_step_model, read_step_model,
    warm_exact_body_json,
};
#[cfg(not(target_arch = "wasm32"))]
pub use model::{
    NativeKeycapBody, build_keycaps_native, clear_keycap_caches_native, keycap_geometry_key_native,
};
