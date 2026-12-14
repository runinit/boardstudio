#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! Enclosure architecture compilers and mechanical assembly resolution pipeline.

pub use boardstudio_model::model;

pub(crate) use boardstudio_core_kernel::{case, generators, geometry, geometry2d, matrix};
pub(crate) use boardstudio_core_mechanical_base::mechanical_checks;
pub(crate) use boardstudio_core_modules::modules;
#[cfg(test)]
#[path = "../../mechanical-base/src/test_support.rs"]
#[allow(dead_code)]
pub(crate) mod test_support;

pub mod compilers;
pub mod construction;
pub mod gasket;
pub mod inputs;
pub mod preview;
pub mod resolve;
pub mod stages;

/// Internal bridge exposing `boardstudio-core-mechanical-base::mechanical` items
/// alongside the compiler/resolve/inputs modules so migrated compiler files keep
/// their `crate::mechanical::*` paths intact.
pub mod mechanical {
    pub use crate::compilers;
    pub use crate::construction;
    pub use crate::gasket::{self, magnetic_rail_disc_centers};
    pub use crate::inputs::{self, effective_inputs};
    pub use crate::preview::{
        self, MechanicalPreviewPatch, PreviewCompileOptions, PreviewCompileOutput,
        resolve_preview_bodies,
    };
    pub use crate::resolve::{
        self, MechanicalStageTimings, resolve, resolve_accepted, resolve_accepted_timed,
    };
    pub use crate::stages;
    pub use boardstudio_core_mechanical_base::mechanical::{
        ClosureProposalCache, DEFAULT_BOTTOM_FOAM_THICKNESS, MechanicalChange, MechanicalEdit,
        MechanicalInputs, MechanicalTarget, auto_port_candidates, battery_fit, battery_keepout,
        builtin_profile, change, clearance, datums, default_layer_process, default_material,
        default_plate_foam_thickness, default_plate_thickness, dfm, empty_assembly,
        expanded_outline, features, foam, generator_switch_family, halves, inferred_switch_family,
        inside_outline, is_monolithic_tray, is_switch_position, joints, keepouts,
        material_is_valid, mounting_datum, normalize_process_profile, normalized_processes,
        outline_prep, pair, part_geometry, part_mounting_candidates, placement, plate_case_ir,
        ports, profiles, resized_battery_exit, rules, shell_builder, stack, switch_mounting_datum,
        tilt, types,
    };
}

pub use inputs::effective_inputs;
pub use resolve::{MechanicalStageTimings, resolve, resolve_accepted, resolve_accepted_timed};
