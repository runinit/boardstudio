//! Mechanical foundation: profiles, rules, inputs, DFM, gaskets, keepouts, clearance,
//! joints, exact shell lowering, and geometry helpers.
pub use boardstudio_model::mechanical::change;
pub use boardstudio_model::mechanical::pair;
pub use change::{MechanicalChange, MechanicalEdit, MechanicalTarget};

pub mod battery;
pub mod battery_fit;
pub mod battery_height_map;
pub mod battery_search;
pub mod battery_under_controller;
pub mod clearance;
pub mod datums;
pub mod dfm;
pub mod features;
pub mod foam;
pub mod halves;
pub mod inputs;
pub mod joints;
pub mod keepouts;
pub mod outline_prep;
pub mod part_geometry;
pub mod part_mount;
pub mod placement;
pub mod ports;
pub mod profiles;
pub mod resolver;
pub mod rules;
pub mod shell_builder;
pub mod stack;
pub mod tilt;
pub mod types;

pub use crate::geometry2d::inside_outline;
pub use inputs::MechanicalInputs;
pub use part_geometry::{
    battery_edge_exits, battery_keepout, battery_local_frame, effective_battery_keepout,
    resized_battery_exit, rotated_battery_exit, sloped_plane_for_battery,
};
pub use placement::ClosureProposalCache;
pub use ports::{auto_port_candidates, part_mounting_candidates};
pub use profiles::{
    DEFAULT_BOTTOM_FOAM_THICKNESS, default_layer_process, default_material,
    default_plate_foam_thickness, default_plate_thickness, empty_assembly, generator_switch_family,
    inferred_switch_family, is_switch_position, material_is_valid, mounting_datum,
    normalize_authored_processes, normalize_process_profile, normalized_processes, plate_case_ir,
    switch_mounting_datum,
};
pub use tilt::{ResolvedUnderside, SlopedUnderside};
pub use types::{MechanicalResolver, builtin_profile, expanded_outline, is_monolithic_tray};
