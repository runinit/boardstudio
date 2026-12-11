//! Canonical Z-datum solver (`pcb_top = 0.0`) shared across keepouts, placement, and compilers.
//!
//! All PCB, switch, plate, and enclosure Z coordinates are anchored to `pcb_top = 0.0`.
//! Positive Z is above the PCB top surface; negative Z is below it.
use crate::model::*;

#[derive(Clone, Debug, PartialEq)]
pub struct EnclosureDatums {
    pub pcb_top: f64,
    pub pcb_bottom: f64,
    pub plate_bottom: f64,
    pub plate_top: f64,
    pub plate_foam_z: f64,
    pub plate_foam_thickness: f64,
    pub bottom_foam_z: f64,
    pub bottom_foam_thickness: f64,
    pub battery_z: f64,
    pub battery_height: f64,
    /// True when the cell sits below the nominal case floor and the sloped
    /// underside backfills the pocket (see [`SlopedUnderside`](super::tilt::SlopedUnderside)).
    pub battery_recessed: bool,
    /// True when the recessed cell also tilts parallel to the sloped underside
    /// rather than staying level inside a horizontal pocket.
    pub battery_sloped: bool,
    /// Gasket travel plus tolerance reserved above the battery on wedge-aware
    /// solves; zero on flat and non-gasket solves.
    pub battery_gasket_clearance: f64,
    pub floor_z: f64,
    pub bottom_z: f64,
    pub bottom_thickness: f64,
    pub parting_seam_z: f64,
    pub gasket_travel: f64,
}

/// Compressed thickness of a gasket pad including optional adhesive.
pub fn gasket_compressed_thickness(foam: &MechanicalGasketLayout) -> f64 {
    foam.thickness * (1.0 - foam.compression) + foam.adhesive_thickness.unwrap_or(0.0)
}

/// Canonical parting seam Z for an internal gasket enclosure (top of the upper
/// compressed gasket pad resting on top of the switch plate).
pub fn gasket_seam_z(plate_top: f64, foam: &MechanicalGasketLayout) -> f64 {
    plate_top + gasket_compressed_thickness(foam)
}

/// The plate stock starts above the skirt when the legacy plate is also the lid.
pub fn plate_stock_range(body: &CaseBody) -> (f64, f64) {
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
pub fn effective_gasket_travel(config: &MechanicalConfiguration) -> (f64, f64, f64) {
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
pub fn body_z_span(body: &CaseIR) -> Option<(f64, f64)> {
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
pub fn shell_stock_bands(body: &CaseBody) -> Option<(f64, f64, f64, f64)> {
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
pub fn enclosure_wall_top(config: &MechanicalConfiguration) -> f64 {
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
pub fn gasket_floor_and_bottom(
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
    pub fn solve(
        config: &MechanicalConfiguration,
        component_floor_z: f64,
        battery_height: f64,
    ) -> Self {
        Self::solve_with_occupied(config, component_floor_z, component_floor_z, battery_height)
    }

    /// Solves canonical vertical datums distinguishing the nominal case floor
    /// (which may include fixed case-mounted module supports) from the moving
    /// PCB/component occupied floor that requires gasket travel clearance.
    pub fn solve_with_occupied(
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
    pub fn solve_with_occupied_and_battery_top(
        config: &MechanicalConfiguration,
        nominal_floor_z: f64,
        occupied_floor_z: f64,
        battery_top_z: f64,
        battery_height: f64,
    ) -> Self {
        Self::solve_with_occupied_and_battery(
            config,
            nominal_floor_z,
            occupied_floor_z,
            battery_top_z,
            battery_height,
            0.0,
        )
    }

    /// Solves canonical vertical datums, recessing the cell into the typing
    /// wedge when `wedge_gain_mm` can absorb the extra depth while keeping the
    /// sloped floor slab at `bottom_thickness`.
    ///
    /// A flat or non-battery solve takes the exact legacy path: no wedge math,
    /// `battery_recessed = false`, and `battery_gasket_clearance = 0`.
    pub fn solve_with_occupied_and_battery(
        config: &MechanicalConfiguration,
        nominal_floor_z: f64,
        occupied_floor_z: f64,
        battery_top_z: f64,
        battery_height: f64,
        wedge_gain_mm: f64,
    ) -> Self {
        Self::solve_with_occupied_and_battery_mode(
            config,
            nominal_floor_z,
            occupied_floor_z,
            battery_top_z,
            battery_height,
            wedge_gain_mm,
            false,
        )
    }

    /// Solves canonical vertical datums and records whether the recessed cell
    /// follows the sloped underside (`battery_sloped`) or keeps a level pocket.
    #[allow(clippy::too_many_arguments)]
    pub fn solve_with_occupied_and_battery_mode(
        config: &MechanicalConfiguration,
        nominal_floor_z: f64,
        occupied_floor_z: f64,
        battery_top_z: f64,
        battery_height: f64,
        wedge_gain_mm: f64,
        battery_sloped: bool,
    ) -> Self {
        let pcb_top = 0.0;
        let pcb_bottom = -config.pcb_thickness;
        let plate_bottom = config.plate_to_pcb;
        let plate_top = plate_bottom + config.plate_thickness;
        let plate_foam_z = pcb_top;
        let plate_foam_thickness = config.plate_foam_thickness;
        let bottom_foam_thickness = config.bottom_foam_thickness;
        let bottom_foam_z = pcb_bottom - bottom_foam_thickness;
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
        let bottom_thickness = if is_gasket {
            config
                .bottom_thickness
                .max(settings.hardware.head_height + settings.hardware.bearing_thickness)
        } else {
            config.bottom_thickness
        };
        let default_seam_z = if is_gasket {
            if foam.thickness.is_finite()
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
            }
        } else {
            plate_bottom
        };
        let gasket_clear = if is_gasket {
            gasket_travel + settings.tolerance
        } else {
            0.0
        };
        let (battery_z, floor_z, bottom_z, battery_recessed, battery_gasket_clearance) = if config
            .battery
            .is_none()
            || battery_height <= 0.0
            || !wedge_gain_mm.is_finite()
            || wedge_gain_mm <= 1e-6
        {
            // Legacy flat solve, bit-identical to the pre-wedge datums.
            let battery_z = if config.battery.is_some() {
                battery_top_z.min(pcb_bottom) - battery_height
            } else {
                bottom_foam_z - battery_height
            };
            let nominal_floor = nominal_floor_z.min(bottom_foam_z).min(battery_z);
            let occupied_bottom = occupied_floor_z
                .min(pcb_bottom)
                .min(bottom_foam_z)
                .min(battery_z);
            let (floor_z, bottom_z) = if is_gasket {
                gasket_floor_and_bottom(
                    config,
                    settings,
                    nominal_floor,
                    occupied_bottom,
                    gasket_travel,
                )
            } else {
                (nominal_floor, nominal_floor - config.bottom_thickness)
            };
            (battery_z, floor_z, bottom_z, false, 0.0)
        } else {
            // Keep the battery's own gasket travel reserve out of the base
            // floor probe so the wedge gain can absorb the recess.
            let base_nominal_floor = nominal_floor_z.min(bottom_foam_z);
            let base_occupied_bottom = occupied_floor_z.min(pcb_bottom).min(bottom_foam_z);
            let (base_floor_z, base_bottom_z) = if is_gasket {
                gasket_floor_and_bottom(
                    config,
                    settings,
                    base_nominal_floor,
                    base_occupied_bottom,
                    gasket_travel,
                )
            } else {
                (
                    base_nominal_floor,
                    base_nominal_floor - config.bottom_thickness,
                )
            };
            let recessed_battery_z = battery_top_z.min(pcb_bottom) - gasket_clear - battery_height;
            if recessed_battery_z >= base_floor_z {
                (
                    recessed_battery_z,
                    base_floor_z,
                    base_bottom_z,
                    false,
                    gasket_clear,
                )
            } else {
                let extra_drop = ((base_floor_z - wedge_gain_mm) - recessed_battery_z).max(0.0);
                let floor_z = base_floor_z - extra_drop;
                (
                    recessed_battery_z,
                    floor_z,
                    floor_z - bottom_thickness,
                    true,
                    gasket_clear,
                )
            }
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
            battery_recessed,
            battery_sloped: battery_recessed && battery_sloped,
            battery_gasket_clearance,
            floor_z,
            bottom_z,
            bottom_thickness,
            parting_seam_z,
            gasket_travel,
        }
    }

    pub fn pcb_range(&self) -> (f64, f64) {
        (self.pcb_bottom, self.pcb_top)
    }

    pub fn plate_range(&self) -> (f64, f64) {
        (self.plate_bottom, self.plate_top)
    }

    pub fn under_pcb_range(&self) -> (f64, f64) {
        (self.floor_z, self.pcb_bottom)
    }

    /// The bezel top height is measured from PCB top.
    pub fn top_case_range(&self, bezel_top_height: f64) -> (f64, f64) {
        (self.parting_seam_z, bezel_top_height)
    }

    pub fn enclosure_top(&self, architecture: Option<&EnclosureArchitecture>) -> f64 {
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

    pub fn enclosure_top_for_config(&self, config: &MechanicalConfiguration) -> f64 {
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
    pub fn is_valid(&self) -> bool {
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
            && (self.floor_z <= self.battery_z
                || (self.battery_recessed && self.battery_z < self.floor_z))
            && self.battery_gasket_clearance.is_finite()
            && self.battery_gasket_clearance >= 0.0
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
    use crate::test_support::{battery as battery_fixture, rigid_configuration};

    fn close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-9,
            "expected {expected}, got {actual}"
        );
    }

    fn battery_config() -> MechanicalConfiguration {
        let mut config = rigid_configuration("board");
        config.battery = Some(battery_fixture());
        config.battery_height = 6.0;
        config
    }

    #[test]
    fn flat_solve_keeps_the_legacy_datums() {
        let config = battery_config();
        let datums = EnclosureDatums::solve_with_occupied_and_battery(
            &config,
            -8.0,
            -8.0,
            -config.pcb_thickness,
            6.0,
            0.0,
        );
        assert_eq!(datums.battery_z, -7.6);
        assert_eq!(datums.floor_z, -8.0);
        assert_eq!(datums.bottom_z, -11.0);
        assert!(!datums.battery_recessed);
        assert_eq!(datums.battery_gasket_clearance, 0.0);
        assert!(datums.is_valid());
        assert_eq!(
            datums,
            EnclosureDatums::solve_with_occupied_and_battery_top(
                &config,
                -8.0,
                -8.0,
                -config.pcb_thickness,
                6.0,
            )
        );
    }

    #[test]
    fn wedge_gain_covering_the_excess_requires_no_floor_drop() {
        let config = battery_config();
        let datums = EnclosureDatums::solve_with_occupied_and_battery(
            &config,
            -8.0,
            -8.0,
            -config.pcb_thickness,
            7.0,
            1.0,
        );
        close(datums.battery_z, -8.6);
        assert_eq!(datums.floor_z, -8.0);
        assert_eq!(datums.bottom_z, -11.0);
        assert!(datums.battery_recessed);
        assert_eq!(datums.battery_gasket_clearance, 0.0);
        assert!(datums.is_valid());
    }

    #[test]
    fn wedge_gain_shorter_than_the_excess_drops_only_the_remainder() {
        let config = battery_config();
        let datums = EnclosureDatums::solve_with_occupied_and_battery(
            &config,
            -8.0,
            -8.0,
            -config.pcb_thickness,
            7.0,
            0.5,
        );
        close(datums.battery_z, -8.6);
        close(datums.floor_z, -8.1);
        close(datums.bottom_z, -11.1);
        assert!(datums.battery_recessed);
        assert!(datums.is_valid());
    }

    #[test]
    fn gasket_clearance_is_reserved_above_the_battery_once() {
        let mut config = battery_config();
        config.mount = MechanicalMount::Gasket;
        config.gasket_travel = Some(1.0);
        let settings = crate::mechanical::profiles::default_internal_gasket();
        let clear = 1.0 + settings.tolerance;
        let datums = EnclosureDatums::solve_with_occupied_and_battery(
            &config,
            -8.0,
            -8.0,
            -config.pcb_thickness,
            6.0,
            2.0,
        );
        close(datums.battery_z, -1.6 - clear - 6.0);
        close(datums.floor_z, -8.0 - clear);
        close(datums.bottom_z, datums.floor_z - datums.bottom_thickness);
        close(datums.battery_gasket_clearance, clear);
        assert!(!datums.battery_recessed);
        assert!(datums.is_valid());
    }

    #[test]
    fn validity_accepts_a_recessed_cell_only_when_flagged() {
        let config = battery_config();
        let mut datums = EnclosureDatums::solve_with_occupied_and_battery(
            &config,
            -8.0,
            -8.0,
            -config.pcb_thickness,
            7.0,
            1.0,
        );
        assert!(datums.battery_z < datums.floor_z);
        assert!(datums.is_valid());
        datums.battery_recessed = false;
        assert!(!datums.is_valid());
        datums.battery_recessed = true;
        datums.battery_gasket_clearance = -1.0;
        assert!(!datums.is_valid());
        datums.battery_gasket_clearance = f64::NAN;
        assert!(!datums.is_valid());
    }

    #[test]
    fn sloped_battery_mode_requires_a_recess_to_take_effect() {
        let config = battery_config();
        let sloped = EnclosureDatums::solve_with_occupied_and_battery_mode(
            &config,
            -8.0,
            -8.0,
            -config.pcb_thickness,
            7.0,
            1.0,
            true,
        );
        assert!(sloped.battery_recessed);
        assert!(sloped.battery_sloped);
        assert!(sloped.is_valid());

        let flush = EnclosureDatums::solve_with_occupied_and_battery_mode(
            &config,
            -8.0,
            -8.0,
            -config.pcb_thickness,
            7.0,
            0.0,
            true,
        );
        assert!(!flush.battery_recessed);
        assert!(!flush.battery_sloped);
        assert!(flush.is_valid());
    }

    #[test]
    fn legacy_battery_solve_keeps_the_cell_level() {
        let config = battery_config();
        let datums = EnclosureDatums::solve_with_occupied_and_battery(
            &config,
            -8.0,
            -8.0,
            -config.pcb_thickness,
            7.0,
            1.0,
        );
        assert!(datums.battery_recessed);
        assert!(!datums.battery_sloped);
    }
}
