//! CAD core integration suites linked as one test binary.

#[path = "layered_case.rs"]
mod layered_case;
#[path = "step_import.rs"]
mod step_import;
#[path = "step_occurrence_budget.rs"]
mod step_occurrence_budget;
#[path = "step_zero_repair.rs"]
mod step_zero_repair;
