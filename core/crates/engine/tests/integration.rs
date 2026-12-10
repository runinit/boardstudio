//! Engine integration suites linked as one test binary.

#[path = "derived_mirror.rs"]
mod derived_mirror;
#[path = "gasket_tabs_through_engine.rs"]
mod gasket_tabs_through_engine;
#[path = "matrix_through_engine.rs"]
mod matrix_through_engine;
#[path = "mechanical_through_engine.rs"]
mod mechanical_through_engine;
#[path = "workspace_perf_bench.rs"]
mod workspace_perf_bench;
