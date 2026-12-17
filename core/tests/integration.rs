//! Core's integration tests, linked as one binary instead of one per file.
//!
//! Each module is a former `tests/<name>.rs` test crate, included in place so its
//! relative `include_str!` fixtures and `#[path]` helpers keep resolving.

#[allow(dead_code)] // Not every module uses every shared helper.
#[path = "support.rs"]
mod support;

// Core engine, document integrity, contracts, schema, firmware, keymap, keycap, outline suites.
#[path = "constraint_depth.rs"]
mod constraint_depth;
#[path = "contracts.rs"]
mod contracts;
#[path = "core.rs"]
mod core_engine;
#[path = "document_integrity.rs"]
mod document_integrity;
#[path = "firmware_hardware.rs"]
mod firmware_hardware;
#[path = "firmware_local_build.rs"]
mod firmware_local_build;
#[path = "keycaps.rs"]
mod keycaps;
#[path = "keymap_edits.rs"]
mod keymap_edits;
#[path = "keymap_workflow.rs"]
mod keymap_workflow;
#[path = "outline_clearance.rs"]
mod outline_clearance;
#[path = "outline_edits.rs"]
mod outline_edits;
#[path = "outline_linked_resolution.rs"]
mod outline_linked_resolution;
#[path = "outline_ownership.rs"]
mod outline_ownership;
#[path = "outline_persistence.rs"]
mod outline_persistence;
#[path = "outline_repairs.rs"]
mod outline_repairs;
#[path = "outline_versions.rs"]
mod outline_versions;
#[path = "outlines.rs"]
mod outlines;

// Matrix kernel, anchor, placement, and companion suites.
#[path = "matrix_anchors.rs"]
mod matrix_anchors;
#[path = "matrix_companions.rs"]
mod matrix_companions;
#[path = "matrix_kernel.rs"]
mod matrix_kernel;
#[path = "matrix_placement.rs"]
mod matrix_placement;

// Mechanical workflows, settings, case, gasket, generators, and matrix aggregate suites.
#[path = "case.rs"]
mod case;
#[path = "closure_generator_parameters.rs"]
mod closure_generator_parameters;
#[path = "gasket_features.rs"]
mod gasket_features;
#[path = "generator_export.rs"]
mod generator_export;
#[path = "generator_parameters.rs"]
mod generator_parameters;
#[path = "matrix_aggregate_anchors.rs"]
mod matrix_aggregate_anchors;
#[path = "mechanical_identity_monotonic.rs"]
mod mechanical_identity_monotonic;
#[path = "mechanical_integration.rs"]
mod mechanical_integration;
#[path = "mechanical_settings_edits.rs"]
mod mechanical_settings_edits;
#[path = "mechanical_workflow.rs"]
mod mechanical_workflow;
#[path = "part_offset_constraint.rs"]
mod part_offset_constraint;

// Typed transfers of the retired boundary-parity transcript's unique assertions.
#[path = "parity_transfer.rs"]
mod parity_transfer;

// Mounted modules, wiring, acceptance suites, split halves, splay, key moves, and project library.
#[path = "electrical_wiring.rs"]
mod electrical_wiring;
#[path = "encoder_inputs.rs"]
mod encoder_inputs;
#[path = "end_to_end_acceptance.rs"]
mod end_to_end_acceptance;
#[path = "finding_locations.rs"]
mod finding_locations;
#[path = "key_move_assemblies.rs"]
mod key_move_assemblies;
#[path = "kicad_integration.rs"]
mod kicad_integration;
#[path = "mixed_project_acceptance.rs"]
mod mixed_project_acceptance;
#[path = "module_board_supports.rs"]
mod module_board_supports;
#[path = "module_case_supports.rs"]
mod module_case_supports;
#[path = "module_circuit_electrical.rs"]
mod module_circuit_electrical;
#[path = "module_host_connector.rs"]
mod module_host_connector;
#[path = "module_import.rs"]
mod module_import;
#[path = "module_preview_footprints.rs"]
mod module_preview_footprints;
#[path = "module_service_clearance.rs"]
mod module_service_clearance;
#[path = "mounted_modules.rs"]
mod mounted_modules;
#[path = "splay_companions.rs"]
mod splay_companions;
#[path = "splay_reconciliation.rs"]
mod splay_reconciliation;
#[path = "thqwgd001_library.rs"]
mod thqwgd001_library;
