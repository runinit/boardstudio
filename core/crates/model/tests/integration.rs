//! Model integration suites linked as one test binary.

#[allow(dead_code)]
mod common;

#[path = "constraints_endpoints.rs"]
mod constraints_endpoints;
#[path = "constraints_relation.rs"]
mod constraints_relation;
#[path = "constraints_retune.rs"]
mod constraints_retune;
#[path = "courtyard.rs"]
mod courtyard;
#[path = "electrical_jumpers.rs"]
mod electrical_jumpers;
#[path = "electrical_profiles.rs"]
mod electrical_profiles;
#[path = "mechanical_change.rs"]
mod mechanical_change;
#[path = "mechanical_foundation.rs"]
mod mechanical_foundation;
#[path = "mechanical_pair.rs"]
mod mechanical_pair;
#[path = "model_constraint.rs"]
mod model_constraint;
