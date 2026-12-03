//! Canonical Z-datum solver (`pcb_top = 0.0`) shared across keepouts, placement, and compilers.
//!
//! All PCB, switch, plate, and enclosure Z coordinates are anchored to `pcb_top = 0.0`.
//! Positive Z is above the PCB top surface; negative Z is below it.
use crate::model::*;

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
    pub(super) bottom_thickness: f64,
    pub(super) parting_seam_z: f64,
    pub(super) gasket_travel: f64,
}

/// Compressed thickness of a gasket pad including optional adhesive.
pub(super) fn gasket_compressed_thickness(foam: &MechanicalGasketLayout) -> f64 {
    foam.thickness * (1.0 - foam.compression) + foam.adhesive_thickness.unwrap_or(0.0)
}

/// Canonical parting seam Z for an internal gasket enclosure (top of the upper
/// compressed gasket pad resting on top of the switch plate).
pub(super) fn gasket_seam_z(plate_top: f64, foam: &MechanicalGasketLayout) -> f64 {
    plate_top + gasket_compressed_thickness(foam)
}

/// The plate stock starts above the skirt when the legacy plate is also the lid.
pub(super) fn plate_stock_range(body: &CaseBody) -> (f64, f64) {
    let base = body.z.unwrap_or(0.0);
    let bottom = if body.kind == CaseKind::Lid {
        base + body.wall_height.unwrap_or(0.0)
    } else {
        base
    };
    (bottom, bottom + body.thickness)
}

/// Canonical gasket travel envelope `(down, up, tolerance)` shared by port
/// sweeps and attachment clearance checks, anchored to
/// [`INTERNAL_GASKET_TRAVEL`](super::gasket::shared::INTERNAL_GASKET_TRAVEL) and the
/// internal-gasket tolerance (falling back to the default internal gasket
/// tolerance when no custom internal gasket is configured).
pub(super) fn effective_gasket_travel(config: &MechanicalConfiguration) -> (f64, f64, f64) {
    let travel = config
        .gasket_travel
        .unwrap_or(super::gasket::shared::INTERNAL_GASKET_TRAVEL)
        .max(0.0);
    let tolerance = config
        .internal_gasket
        .as_ref()
        .map(|settings| settings.tolerance)
        .unwrap_or_else(|| super::profiles::default_internal_gasket().tolerance)
        .max(0.0);
    (travel, travel, tolerance)
}

/// Vertical span a body occupies: `[z, z + thickness + wall_height]` for walled
/// bodies (matching CAD `layered.rs` and `part_descriptor_for_body`), or
/// `[z, z + thickness]` for planar plates.
pub(super) fn body_z_span(body: &CaseIR) -> Option<(f64, f64)> {
    let z = body.body.z?;
    let wall_height = if body.body.kind == CaseKind::Plate {
        0.0
    } else {
        body.body.wall_height.unwrap_or(0.0)
    };
    let top = z + body.body.thickness + wall_height;
    (top > z).then_some((z, top))
}

/// Returns `(slab_z_min, slab_z_max, wall_z_min, wall_z_max)` for a legacy shell.
/// Matches `cad/core/src/layered.rs`: `Tray` puts the floor slab below its walls,
/// `Lid` puts its walls below the roof slab, and `Plate` has only the slab.
pub(super) fn shell_stock_bands(body: &CaseBody) -> Option<(f64, f64, f64, f64)> {
    let thickness = body.thickness;
    let base = body.z.unwrap_or(0.0);
    if !thickness.is_finite() || thickness <= 0.0 || !base.is_finite() {
        return None;
    }
    let raw_wall = match body.kind {
        CaseKind::Plate => 0.0,
        _ => body.wall_height.unwrap_or(0.0),
    };
    let wall_height = if raw_wall.is_finite() && raw_wall > 0.0 {
        raw_wall
    } else {
        0.0
    };
    Some(match body.kind {
        CaseKind::Lid => {
            let wall_top = base + wall_height;
            (wall_top, wall_top + thickness, base, wall_top)
        }
        CaseKind::Tray | CaseKind::Plate => {
            let floor_top = base + thickness;
            (base, floor_top, floor_top, floor_top + wall_height)
        }
    })
}

/// Upper Z bound of the final combined enclosure perimeter wall so valid
/// upper-shell or recessed-rim ports are never rejected against plate height.
///
/// This is a config-only validation bound (no solved datums needed), kept
/// alongside [`EnclosureDatums::enclosure_top_for_config`] so both top
/// computations share one home: that method returns the datum-derived stack
/// top, while this function returns the conservative wall top used by port
/// validation. The two agree on two-piece bezels and monolithic trays and
/// intentionally differ elsewhere (gasket/sandwich fallbacks).
pub(super) fn enclosure_wall_top(config: &MechanicalConfiguration) -> f64 {
    let plate_top = config.plate_to_pcb + config.plate_thickness;
    match &config.architecture {
        Some(
            EnclosureArchitecture::TwoPiece { spec }
            | EnclosureArchitecture::TopMount { two_piece: spec }
            | EnclosureArchitecture::BottomMount { two_piece: spec }
            | EnclosureArchitecture::IntegratedPlate { two_piece: spec },
        ) => spec.bezel_top_height.max(plate_top),
        Some(EnclosureArchitecture::Gasket {
            two_piece: Some(spec),
            ..
        }) => spec.bezel_top_height.max(plate_top),
        Some(EnclosureArchitecture::Gasket { .. }) => (plate_top + 3.5).max(8.0),
        Some(EnclosureArchitecture::Sandwich { layers }) => {
            if let Some(anchor) = layers
                .iter()
                .position(|layer| layer.kind == StackLayerKind::SwitchPlate)
            {
                let above: f64 = layers[anchor..].iter().map(|layer| layer.thickness).sum();
                config.plate_to_pcb + above
            } else {
                plate_top
            }
        }
        Some(EnclosureArchitecture::Tray) | None if super::types::is_monolithic_tray(config) => {
            match config.tray_profile.unwrap_or_default() {
                TrayProfile::Recessed => config
                    .tray_rim_height
                    .unwrap_or(super::types::TRAY_RECESSED_RIM_TOP_MM),
                TrayProfile::LowProfile => config
                    .tray_rim_height
                    .unwrap_or((plate_top - 0.5).max(config.plate_to_pcb)),
            }
        }
        None if config.mount == MechanicalMount::Gasket => (plate_top + 3.5).max(8.0),
        _ => config.plate_to_pcb,
    }
}

/// Shared gasket cavity floor and bottom-shell base Z solver used by both
/// `EnclosureDatums` and `gasket::internal::envelope`.
pub(super) fn gasket_floor_and_bottom(
    config: &MechanicalConfiguration,
    settings: &InternalGasketConfiguration,
    nominal_floor: f64,
    occupied_bottom: f64,
    travel: f64,
) -> (f64, f64) {
    let floor_z = nominal_floor.min(occupied_bottom - travel - settings.tolerance);
    let bottom_thickness = config
        .bottom_thickness
        .max(settings.hardware.head_height + settings.hardware.bearing_thickness);
    let bottom_z = floor_z - bottom_thickness;
    (floor_z, bottom_z)
}

impl EnclosureDatums {
    /// Solves canonical vertical datums from configuration, component underside floor,
    /// and resolved battery height.
    pub(super) fn solve(
        config: &MechanicalConfiguration,
        component_floor_z: f64,
        battery_height: f64,
    ) -> Self {
        Self::solve_with_occupied(config, component_floor_z, component_floor_z, battery_height)
    }

    /// Solves canonical vertical datums distinguishing the nominal case floor
    /// (which may include fixed case-mounted module supports) from the moving
    /// PCB/component occupied floor that requires gasket travel clearance.
    pub(super) fn solve_with_occupied(
        config: &MechanicalConfiguration,
        nominal_floor_z: f64,
        occupied_floor_z: f64,
        battery_height: f64,
    ) -> Self {
        Self::solve_with_occupied_and_battery_top(
            config,
            nominal_floor_z,
            occupied_floor_z,
            -config.pcb_thickness,
            battery_height,
        )
    }

    /// Solves canonical vertical datums with an explicit battery top Z ceiling
    /// (`pcb_bottom` when the cell sits in a clear underside pocket, or below
    /// overlapping switch sockets/pins when stacked deeper in the cavity).
    pub(super) fn solve_with_occupied_and_battery_top(
        config: &MechanicalConfiguration,
        nominal_floor_z: f64,
        occupied_floor_z: f64,
        battery_top_z: f64,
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
            battery_top_z.min(pcb_bottom) - battery_height
        } else {
            bottom_foam_z - battery_height
        };
        let is_gasket = match &config.architecture {
            Some(architecture) => matches!(architecture, EnclosureArchitecture::Gasket { .. }),
            None => config.mount == MechanicalMount::Gasket,
        };
        let gasket_travel = if is_gasket {
            config
                .gasket_travel
                .unwrap_or(super::gasket::shared::INTERNAL_GASKET_TRAVEL)
        } else {
            0.0
        };
        let nominal_floor = nominal_floor_z.min(bottom_foam_z).min(battery_z);
        let occupied_bottom = occupied_floor_z
            .min(pcb_bottom)
            .min(bottom_foam_z)
            .min(battery_z);
        let (floor_z, bottom_z, bottom_thickness, default_seam_z) = if is_gasket {
            let default_settings;
            let settings = match config.internal_gasket.as_ref() {
                Some(settings) => settings,
                None => {
                    default_settings = super::profiles::default_internal_gasket();
                    &default_settings
                }
            };
            let default_foam;
            let foam = match config.gasket_layout.as_ref() {
                Some(foam) => foam,
                None => {
                    default_foam = super::profiles::default_gasket_layout();
                    &default_foam
                }
            };
            let (floor_z, bottom_z) = gasket_floor_and_bottom(
                config,
                settings,
                nominal_floor,
                occupied_bottom,
                gasket_travel,
            );
            let bottom_thickness = config
                .bottom_thickness
                .max(settings.hardware.head_height + settings.hardware.bearing_thickness);
            let seam = if foam.thickness.is_finite()
                && foam.thickness > 0.0
                && foam.compression.is_finite()
                && (0.0..1.0).contains(&foam.compression)
                && foam
                    .adhesive_thickness
                    .is_none_or(|a| a.is_finite() && a >= 0.0)
            {
                gasket_seam_z(plate_top, foam)
            } else {
                plate_bottom - gasket_travel
            };
            (floor_z, bottom_z, bottom_thickness, seam)
        } else {
            (
                nominal_floor,
                nominal_floor - config.bottom_thickness,
                config.bottom_thickness,
                plate_bottom,
            )
        };
        let parting_seam_z = two_piece_spec(config.architecture.as_ref())
            .and_then(|spec| spec.parting_seam_z)
            .unwrap_or(default_seam_z);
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
            bottom_thickness,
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

    /// The bezel top height is measured from PCB top.
    pub(super) fn top_case_range(&self, bezel_top_height: f64) -> (f64, f64) {
        (self.parting_seam_z, bezel_top_height)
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
        self.plate_top.max(self.parting_seam_z)
    }

    pub(super) fn enclosure_top_for_config(&self, config: &MechanicalConfiguration) -> f64 {
        if crate::mechanical::types::is_monolithic_tray(config) {
            let rim = match config.tray_profile.unwrap_or_default() {
                TrayProfile::Recessed => config
                    .tray_rim_height
                    .unwrap_or(crate::mechanical::types::TRAY_RECESSED_RIM_TOP_MM),
                TrayProfile::LowProfile => config
                    .tray_rim_height
                    .unwrap_or((self.plate_top - 0.5).max(self.plate_bottom)),
            };
            if rim.is_finite() && rim >= self.plate_top - 0.5 - 1e-6 {
                return rim;
            }
        }
        self.enclosure_top(config.architecture.as_ref())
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
        for (architecture, seam, travel, floor_z, bottom_z, height) in [
            (EnclosureArchitecture::Tray, 3.5, 0.0, -8.0, -10.0, 15.0),
            (
                EnclosureArchitecture::Rigid {
                    integrated_plate_frame: false,
                    bottom_style: None,
                    middle_frame: false,
                },
                3.5,
                0.0,
                -8.0,
                -10.0,
                15.0,
            ),
            (
                EnclosureArchitecture::Gasket {
                    style: GasketStyle::PoronStrip,
                    carrier: GasketCarrier::Plate,
                    plate_mode: PlateMode::Plated,
                    compression: None,
                    closure: None,
                    two_piece: None,
                },
                6.7,
                0.25,
                -8.3,
                -10.8,
                17.5,
            ),
            (
                EnclosureArchitecture::TwoPiece { spec: two_piece },
                1.0,
                0.0,
                -8.0,
                -10.0,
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
            assert!((datums.floor_z - floor_z).abs() < 1e-9);
            assert!((datums.bottom_z - bottom_z).abs() < 1e-9);
            assert_eq!(datums.under_pcb_range(), (datums.floor_z, -1.6));
            assert_eq!(
                (datums.floor_z, datums.plate_bottom - datums.gasket_travel),
                (datums.floor_z, 3.5 - travel)
            );
            assert!((datums.parting_seam_z - seam).abs() < 1e-9);
            assert_eq!(datums.gasket_travel, travel);
            assert_eq!(datums.top_case_range(8.0), (datums.parting_seam_z, 8.0));
            assert!(
                (datums.enclosure_top(config.architecture.as_ref()) - datums.bottom_z - height)
                    .abs()
                    < 1e-9
            );
        }
    }

    #[test]
    fn datums_match_built_gasket_and_tray_bodies() {
        use crate::test_support::{rectangle, switch_document};
        let contours = vec![rectangle(0.0, 0.0, 80.0, 40.0)];
        for mount in [
            MechanicalMount::Tray,
            MechanicalMount::Rigid,
            MechanicalMount::Gasket,
        ] {
            let mut doc = switch_document(Vec::new(), Vec::new());
            let mut cfg = configuration("board");
            cfg.method = PlateMethod::Printed;
            cfg.mount = mount.clone();
            if mount == MechanicalMount::Gasket {
                cfg.gasket_travel = Some(0.2);
                cfg.gasket_layout = Some(super::super::profiles::default_gasket_layout());
                cfg.internal_gasket = Some(super::super::profiles::default_internal_gasket());
            }
            doc.mechanical = Some(cfg.clone());
            let assembly = super::super::resolve(&doc, &contours);
            assert!(
                !assembly.generation_blocked,
                "{mount:?}: {:?}",
                assembly.diagnostics
            );
            let bottom = assembly
                .case
                .bodies
                .iter()
                .find(|body| body.body.id == "bottom")
                .expect("bottom body");
            let datums =
                EnclosureDatums::solve(&cfg, -cfg.pcb_thickness - cfg.bottom_foam_thickness, 0.0);
            assert!(
                (bottom.body.z.unwrap() - datums.bottom_z).abs() < 1e-9,
                "{mount:?}: bottom.z={} datums.bottom_z={}",
                bottom.body.z.unwrap(),
                datums.bottom_z
            );
            let built_floor = bottom.body.z.unwrap() + bottom.body.thickness;
            assert!(
                (built_floor - datums.floor_z).abs() < 1e-9,
                "{mount:?}: floor={} datums.floor_z={}",
                built_floor,
                datums.floor_z
            );
            if mount == MechanicalMount::Gasket {
                let top = assembly
                    .case
                    .bodies
                    .iter()
                    .find(|body| body.body.id == "top-case")
                    .expect("top-case body");
                assert!(
                    (top.body.z.unwrap() - datums.parting_seam_z).abs() < 1e-9,
                    "top.z={} datums.parting_seam_z={}",
                    top.body.z.unwrap(),
                    datums.parting_seam_z
                );
            }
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
            preset: None,
        });
        let datums = EnclosureDatums::solve(&config, -4.0, 6.0);
        assert!(datums.is_valid());
        assert_eq!(datums.battery_z, -7.6);
        assert_eq!(datums.under_pcb_range(), (-7.6, -1.6));
    }
}
