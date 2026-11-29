//! Canonical Z-datum solver (`pcb_top = 0.0`) shared across keepouts, placement, and compilers.
//!
//! All PCB, switch, plate, and enclosure Z coordinates are anchored to `pcb_top = 0.0`.
//! Positive Z is above the PCB top surface; negative Z is below it.
use crate::model::*;

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq)]
pub(super) struct EnclosureDatums {
    pub(super) pcb_top: f64,
    pub(super) pcb_bottom: f64,
    pub(super) plate_bottom: f64,
    pub(super) plate_top: f64,
    pub(super) plate_foam_z: f64,
    pub(super) plate_foam_thickness: f64,
    pub(super) bottom_foam_z: f64,
    pub(super) bottom_foam_thickness: f64,
    pub(super) battery_z: f64,
    pub(super) battery_height: f64,
    pub(super) floor_z: f64,
    pub(super) bottom_z: f64,
    pub(super) parting_seam_z: f64,
    pub(super) gasket_travel: f64,
}

#[allow(dead_code)]
impl EnclosureDatums {
    /// Solves canonical vertical datums from configuration, component underside floor,
    /// and resolved battery height.
    pub(super) fn solve(
        config: &MechanicalConfiguration,
        component_floor_z: f64,
        battery_height: f64,
    ) -> Self {
        let pcb_top = 0.0;
        let pcb_bottom = -config.pcb_thickness;
        let plate_bottom = config.plate_to_pcb;
        let plate_top = plate_bottom + config.plate_thickness;
        let plate_foam_z = 0.0;
        let plate_foam_thickness = config.plate_foam_thickness;
        let bottom_foam_thickness = config.bottom_foam_thickness;
        let bottom_foam_z = pcb_bottom - bottom_foam_thickness;
        let battery_z = if config.battery.is_some() {
            pcb_bottom - battery_height
        } else {
            bottom_foam_z - battery_height
        };
        let floor_z = component_floor_z.min(bottom_foam_z).min(battery_z);
        let bottom_z = floor_z - config.bottom_thickness;
        let gasket_travel = if config.mount == MechanicalMount::Gasket {
            config.gasket_travel.unwrap_or(0.0)
        } else {
            0.0
        };
        let parting_seam_z = match &config.architecture {
            Some(
                EnclosureArchitecture::TopMount { two_piece }
                | EnclosureArchitecture::BottomMount { two_piece }
                | EnclosureArchitecture::IntegratedPlate { two_piece }
                | EnclosureArchitecture::TwoPiece { spec: two_piece },
            ) => two_piece.parting_seam_z.unwrap_or(plate_bottom),
            Some(EnclosureArchitecture::Gasket {
                two_piece: Some(two_piece),
                ..
            }) => two_piece
                .parting_seam_z
                .unwrap_or(plate_bottom - gasket_travel),
            _ => plate_bottom - gasket_travel,
        };
        Self {
            pcb_top,
            pcb_bottom,
            plate_bottom,
            plate_top,
            plate_foam_z,
            plate_foam_thickness,
            bottom_foam_z,
            bottom_foam_thickness,
            battery_z,
            battery_height,
            floor_z,
            bottom_z,
            parting_seam_z,
            gasket_travel,
        }
    }
}
