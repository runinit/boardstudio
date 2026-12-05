#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! The bundled component catalogue: loading, generator normalization and the physical
//! setup proposals built from it. Plain logic (no Dioxus), shared by Parts, Layout, PCB and
//! Case so none of them depends on another for catalogue access.

pub mod bundled;
pub mod case_settings;
pub mod catalogue;
pub mod matrix_input;
pub mod matrix_setup_operation;
pub mod mirror_pair;
pub mod module_index;
pub mod physical_setup;
