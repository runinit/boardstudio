//! Pure Case mechanical rules shared by the wasm inspector and native tests: the range each
//! dimension accepts and the stable field id a patch is reported under.
use boardstudio_core_mechanical::mechanical::change::{
    MechanicalChange as MechanicalSettingsPatch, MechanicalDimension,
};
use boardstudio_model::model::{InternalClosureHardware, MAX_COORDINATE_MM};

/// `(min, max, step)` the inspector offers for one numeric field. Core still validates the commit.
pub type FieldRange = (f64, Option<f64>, f64);

const MAX: Option<f64> = Some(MAX_COORDINATE_MM);
pub const POSITIVE: FieldRange = (0.001, MAX, 0.1);
pub const NON_NEGATIVE: FieldRange = (0.0, MAX, 0.1);
pub const COORDINATE: FieldRange = (-MAX_COORDINATE_MM, MAX, 0.1);
/// Envelope sizes: battery cell and cable, opening height, hardware length.
pub const SIZE: FieldRange = (0.1, MAX, 0.1);
pub const BATTERY_ANGLE: FieldRange = (-180.0, Some(180.0), 1.0);
pub const HARDWARE_QUANTITY: FieldRange = (1.0, Some(u32::MAX as f64), 1.0);
pub const GASKET_SUPPORT_LENGTH: FieldRange = (
    boardstudio_core_mechanical::mechanical::rules::MIN_GASKET_SUPPORT_LENGTH_MM,
    MAX,
    boardstudio_core_mechanical::mechanical::rules::GASKET_SUPPORT_LENGTH_STEP_MM,
);
pub const GASKET_SUPPORT_WIDTH: FieldRange = (0.5, MAX, 0.5);

/// The range each top-level configuration dimension accepts.
pub fn dimension_range(field: MechanicalDimension) -> FieldRange {
    use MechanicalDimension::*;
    match field {
        OpeningAllowance => (-1.0, Some(1.0), 0.1),
        PlateThickness | PcbThickness | BottomThickness | WallThickness => POSITIVE,
        PlateFoamThickness | BottomFoamThickness | Clearance => NON_NEGATIVE,
    }
}

pub use boardstudio_core_mechanical::mechanical::rules::{
    CLOSURE_INSERT_PRESETS, matching_closure_preset_id as closure_preset_id,
};

/// Positive, de-duplicated lengths from comma-separated text.
pub fn parse_screw_lengths(text: &str) -> Result<Vec<f64>, String> {
    let mut lengths = Vec::new();
    for item in text.split(',') {
        match item.trim().parse::<f64>() {
            Ok(length) if length.is_finite() && length > 0.0 => {
                if !lengths.contains(&length) {
                    lengths.push(length);
                }
            }
            _ => return Err("Enter positive lengths separated by commas.".into()),
        }
    }
    Ok(lengths)
}

/// Selects one numeric closure-hardware field.
pub type ClosureHardwareSlot = fn(&mut InternalClosureHardware) -> &mut f64;

/// The closure dimensions as `(label, range, field)` rows.
pub const CLOSURE_DIMENSION_FIELDS: [(&str, FieldRange, ClosureHardwareSlot); 18] = [
    ("Thread diameter", POSITIVE, |h| &mut h.thread_diameter),
    ("Thread pitch", POSITIVE, |h| &mut h.pitch),
    ("Head diameter", POSITIVE, |h| &mut h.head_diameter),
    ("Head height", POSITIVE, |h| &mut h.head_height),
    ("Screw clearance hole", POSITIVE, |h| &mut h.hole_diameter),
    ("Insert outside diameter", POSITIVE, |h| {
        &mut h.insert_diameter
    }),
    ("Insert length", POSITIVE, |h| &mut h.insert_length),
    ("Insert seat diameter", POSITIVE, |h| &mut h.seat_diameter),
    ("Insert seat depth", POSITIVE, |h| &mut h.seat_depth),
    ("Thread engagement", POSITIVE, |h| &mut h.engagement),
    ("Thread start offset", NON_NEGATIVE, |h| &mut h.thread_start),
    ("Screw tip allowance", NON_NEGATIVE, |h| {
        &mut h.tip_allowance
    }),
    ("Bottoming clearance", POSITIVE, |h| {
        &mut h.bottoming_clearance
    }),
    ("Roof above insert", POSITIVE, |h| &mut h.roof),
    ("Material around insert", POSITIVE, |h| &mut h.surround),
    ("Seat lead-in depth", POSITIVE, |h| &mut h.seat_lead_depth),
    ("Seat lead-in diameter", POSITIVE, |h| {
        &mut h.seat_lead_diameter
    }),
    ("Material above screw head", POSITIVE, |h| {
        &mut h.bearing_thickness
    }),
];

pub trait MechanicalSettingsPatchExt {
    /// Groups feedback for the same kind of edit; it is the patch's variant name, qualified by
    /// the sub-command's variant name for domain-scoped patches.
    fn field_id(&self) -> String;
}

fn variant_name(value: &impl std::fmt::Debug) -> String {
    let debug = format!("{value:?}");
    debug
        .split(['(', ' ', '{'])
        .next()
        .unwrap_or_default()
        .to_owned()
}

impl MechanicalSettingsPatchExt for MechanicalSettingsPatch {
    fn field_id(&self) -> String {
        use MechanicalSettingsPatch as Patch;
        let command = match self {
            Patch::Battery(change) => variant_name(change),
            Patch::Mount(change) => variant_name(change),
            Patch::Opening(change) => variant_name(change),
            Patch::GasketSupport(change) => variant_name(change),
            Patch::MagneticRail(change) => variant_name(change),
            Patch::CriticalFit(change) => variant_name(change),
            Patch::Hardware(change) => variant_name(change),
            Patch::Process(change) => variant_name(change),
            Patch::Profile(change) => variant_name(change),
            Patch::PartMounting(change) => variant_name(change),
            Patch::Pair(change) => variant_name(change),
            _ => return variant_name(self),
        };
        format!("{}.{command}", variant_name(self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screw_lengths_parse_positive_unique_values_only() {
        assert_eq!(parse_screw_lengths("4, 6,4"), Ok(vec![4.0, 6.0]));
        assert!(parse_screw_lengths("4, x").is_err());
        assert!(parse_screw_lengths("0").is_err());
        assert!(parse_screw_lengths("").is_err());
    }
}

#[cfg(test)]
mod behavior_tests;
