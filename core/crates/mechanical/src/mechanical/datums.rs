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
        let plate_foam_z = pcb_top;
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
        let is_gasket = match &config.architecture {
            Some(architecture) => matches!(architecture, EnclosureArchitecture::Gasket { .. }),
            None => config.mount == MechanicalMount::Gasket,
        };
        let gasket_travel = if is_gasket {
            config.gasket_travel.unwrap_or(0.0)
        } else {
            0.0
        };
        let parting_seam_z = two_piece_spec(config.architecture.as_ref())
            .and_then(|spec| spec.parting_seam_z)
            .unwrap_or(plate_bottom - gasket_travel);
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

    pub(super) fn pcb_range(&self) -> (f64, f64) {
        (self.pcb_bottom, self.pcb_top)
    }

    pub(super) fn plate_range(&self) -> (f64, f64) {
        (self.plate_bottom, self.plate_top)
    }

    pub(super) fn under_pcb_range(&self) -> (f64, f64) {
        (self.floor_z, self.pcb_bottom)
    }

    pub(super) fn cavity_range(&self) -> (f64, f64) {
        (self.floor_z, self.plate_bottom - self.gasket_travel)
    }

    /// The bezel top height is measured from PCB top.
    pub(super) fn top_case_range(&self, bezel_top_height: f64) -> (f64, f64) {
        (self.parting_seam_z, bezel_top_height)
    }

    pub(super) fn total_height_for_architecture(
        &self,
        architecture: Option<&EnclosureArchitecture>,
    ) -> f64 {
        self.enclosure_top(architecture) - self.bottom_z
    }

    pub(super) fn enclosure_top(&self, architecture: Option<&EnclosureArchitecture>) -> f64 {
        if let Some(spec) = two_piece_spec(architecture) {
            let (_, top) = self.top_case_range(spec.bezel_top_height);
            return self.plate_top.max(top);
        }
        if let Some(EnclosureArchitecture::Sandwich { layers }) = architecture {
            let height: f64 = layers.iter().map(|layer| layer.thickness).sum();
            return self.plate_top.max(self.bottom_z + height);
        }
        self.plate_top
    }

    /// Checks the solved stack before a compiler consumes it.
    pub(super) fn is_valid(&self) -> bool {
        [
            self.pcb_top,
            self.pcb_bottom,
            self.plate_bottom,
            self.plate_top,
            self.plate_foam_z,
            self.plate_foam_thickness,
            self.bottom_foam_z,
            self.bottom_foam_thickness,
            self.battery_z,
            self.battery_height,
            self.floor_z,
            self.bottom_z,
            self.parting_seam_z,
            self.gasket_travel,
        ]
        .into_iter()
        .all(f64::is_finite)
            && self.pcb_top == 0.0
            && self.pcb_bottom < self.pcb_top
            && self.pcb_top < self.plate_bottom
            && self.plate_bottom < self.plate_top
            && (0.0..=self.plate_bottom).contains(&self.plate_foam_thickness)
            && self.bottom_foam_thickness >= 0.0
            && self.battery_height >= 0.0
            && self.floor_z <= self.bottom_foam_z
            && self.floor_z <= self.battery_z
            && self.bottom_z < self.floor_z
            && self.floor_z <= self.parting_seam_z
            && (0.0..self.plate_bottom).contains(&self.gasket_travel)
    }
}

fn two_piece_spec(architecture: Option<&EnclosureArchitecture>) -> Option<&TwoPieceSpec> {
    match architecture? {
        EnclosureArchitecture::TopMount { two_piece }
        | EnclosureArchitecture::BottomMount { two_piece }
        | EnclosureArchitecture::IntegratedPlate { two_piece }
        | EnclosureArchitecture::TwoPiece { spec: two_piece } => Some(two_piece),
        EnclosureArchitecture::Gasket { two_piece, .. } => two_piece.as_ref(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::configuration;

    #[test]
    fn architectures_share_the_pcb_datum_and_resolve_their_seam_and_height() {
        let mut config = configuration("board");
        config.gasket_travel = Some(0.25);
        let two_piece = TwoPieceSpec {
            bezel_top_height: 8.0,
            bezel_margin: 2.0,
            parting_seam_z: Some(1.0),
            lip: None,
            blocker: None,
        };
        for (architecture, seam, travel, height) in [
            (EnclosureArchitecture::Tray, 3.5, 0.0, 15.0),
            (
                EnclosureArchitecture::Rigid {
                    integrated_plate_frame: false,
                    bottom_style: None,
                    middle_frame: false,
                },
                3.5,
                0.0,
                15.0,
            ),
            (
                EnclosureArchitecture::Gasket {
                    style: GasketStyle::PoronStrip,
                    two_piece: None,
                },
                3.25,
                0.25,
                15.0,
            ),
            (
                EnclosureArchitecture::TwoPiece { spec: two_piece },
                1.0,
                0.0,
                18.0,
            ),
        ] {
            config.architecture = Some(architecture);
            let datums = EnclosureDatums::solve(&config, -8.0, 4.0);
            assert!(datums.is_valid());
            assert_eq!(datums.pcb_range(), (-1.6, 0.0));
            assert_eq!(datums.plate_range(), (3.5, 5.0));
            assert_eq!(datums.bottom_foam_z, -2.1);
            assert_eq!(datums.battery_z, -6.1);
            assert_eq!(datums.under_pcb_range(), (-8.0, -1.6));
            assert_eq!(datums.cavity_range(), (-8.0, 3.5 - travel));
            assert_eq!(datums.parting_seam_z, seam);
            assert_eq!(datums.gasket_travel, travel);
            assert_eq!(datums.top_case_range(8.0), (seam, 8.0));
            assert_eq!(
                datums.total_height_for_architecture(config.architecture.as_ref()),
                height
            );
        }
    }

    #[test]
    fn explicit_battery_starts_at_pcb_bottom_and_sets_the_floor() {
        let mut config = configuration("board");
        config.battery = Some(MechanicalBattery {
            at: Vec2 { x: 0.0, y: 0.0 },
            cable_exit: Vec2 { x: 17.0, y: 0.0 },
            size: Vec3 {
                x: 30.0,
                y: 20.0,
                z: 6.0,
            },
            cable_width: None,
        });
        let datums = EnclosureDatums::solve(&config, -4.0, 6.0);
        assert!(datums.is_valid());
        assert_eq!(datums.battery_z, -7.6);
        assert_eq!(datums.under_pcb_range(), (-7.6, -1.6));
    }
}
