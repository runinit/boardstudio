//! Canonical Z-datum solver (`pcb_top = 0.0`) shared across keepouts, placement, and compilers.
//!
//! All PCB, switch, plate, and enclosure Z coordinates are anchored to `pcb_top = 0.0`.
//! Positive Z is above the PCB top surface; negative Z is below it.
use super::rules::{GasketFoam, GasketSettings, GasketSpec};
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

/// Canonical parting seam Z for an internal gasket enclosure (top of the upper
/// compressed gasket pad resting on top of the switch plate).
pub fn gasket_seam_z(plate_top: f64, foam: &GasketFoam) -> f64 {
    plate_top + foam.compressed_thickness()
}

/// The plate stock starts above the skirt when the plate is also a lid.
pub fn plate_stock_range(body: &CaseBody) -> (f64, f64) {
    let base = body.z.unwrap_or(0.0);
    let bottom = if body.is_lid_shell() {
        base + body.wall_height_from_ops()
    } else {
        base
    };
    (bottom, bottom + body.thickness)
}

/// Canonical gasket travel envelope `(down, up, tolerance)` shared by port
/// sweeps and attachment clearance checks, read from the architecture's
/// compression spec; all zero for rigid (non-gasket) architectures.
pub fn effective_gasket_travel(config: &MechanicalConfiguration) -> (f64, f64, f64) {
    config
        .architecture
        .gasket_compression()
        .map_or((0.0, 0.0, 0.0), |compression| {
            (
                compression.downward_travel_mm.max(0.0),
                compression.upward_travel_mm.max(0.0),
                compression.tolerance_mm.max(0.0),
            )
        })
}

/// Port vertical travel for one mount: moving board/plate hardware applies the
/// gasket envelope exactly once; fixed case-mounted hardware (daughterboard
/// bays, side-panel jacks) resolves zero travel so the corridor never grows
/// twice.
pub fn port_vertical_travel(
    config: &MechanicalConfiguration,
    is_fixed_mount: bool,
) -> (f64, f64, f64) {
    if is_fixed_mount {
        (0.0, 0.0, 0.0)
    } else {
        effective_gasket_travel(config)
    }
}

/// Vertical span a body occupies: `[z_min, z_max]` across its additive
/// `BodyOp`s, falling back to `[z, z + thickness]` when ops are empty.
pub fn body_z_span(body: &CaseIR) -> Option<(f64, f64)> {
    if let Some(span) = body_ops_z_span(&body.body.ops) {
        return Some(span);
    }
    let z = body.body.z?;
    let top = z + body.body.thickness;
    (top > z).then_some((z, top))
}

/// Vertical span a body occupies, defaulting missing `z` to `0.0` (matching
/// receiver-stock and cross-section callers that treat unset `z` as origin).
pub fn body_z_span_or_zero(body: &CaseIR) -> (f64, f64) {
    if let Some(span) = body_z_span(body) {
        return span;
    }
    let base = body.body.z.unwrap_or(0.0);
    (base, base + body.body.thickness)
}

/// Derive the stock Z span `(z_min, z_max)` of a body from its additive
/// `BodyOp`s (`Extrude`, `UnionPrism`, `UnionCylinder`, `StepRabbet`).
/// Subtractive ops never extend stock, so a body carrying only cuts falls
/// back to its nominal `z`/`thickness` span in [`body_z_span`].
/// Returns `None` when there are no additive ops.
pub fn body_ops_z_span(ops: &[BodyOp]) -> Option<(f64, f64)> {
    let mut z_min = f64::INFINITY;
    let mut z_max = f64::NEG_INFINITY;
    let mut any = false;
    for op in ops {
        let (lo, hi) = match op {
            BodyOp::Extrude { z_min, z_max, .. }
            | BodyOp::UnionPrism { z_min, z_max, .. }
            | BodyOp::UnionCylinder { z_min, z_max, .. }
            | BodyOp::StepRabbet { z_min, z_max, .. } => (*z_min, *z_max),
            _ => continue,
        };
        if !lo.is_finite() || !hi.is_finite() {
            continue;
        }
        z_min = z_min.min(lo);
        z_max = z_max.max(hi);
        any = true;
    }
    if any && z_max > z_min {
        Some((z_min, z_max))
    } else {
        None
    }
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
        EnclosureArchitecture::TwoPiece { spec }
        | EnclosureArchitecture::TopMount { two_piece: spec }
        | EnclosureArchitecture::BottomMount { two_piece: spec }
        | EnclosureArchitecture::IntegratedPlate { two_piece: spec } => {
            spec.bezel_top_height.max(plate_top)
        }
        EnclosureArchitecture::Gasket {
            two_piece: Some(spec),
            ..
        } => spec.bezel_top_height.max(plate_top),
        EnclosureArchitecture::Gasket { .. } => (plate_top + 3.5).max(8.0),
        EnclosureArchitecture::Sandwich { layers } => {
            sandwich_anchored_top_z(layers, config.plate_to_pcb).unwrap_or(plate_top)
        }
        EnclosureArchitecture::Tray {
            profile,
            rim_height_mm,
        } => match profile {
            TrayProfile::Recessed => {
                rim_height_mm.unwrap_or(super::types::TRAY_RECESSED_RIM_TOP_MM)
            }
            TrayProfile::LowProfile => {
                rim_height_mm.unwrap_or((plate_top - 0.5).max(config.plate_to_pcb))
            }
        },
        EnclosureArchitecture::Rigid { .. } => config.plate_to_pcb,
    }
}

/// Shared minimum gasket bottom-plate thickness respecting fastener head and bearing height.
pub fn gasket_bottom_thickness(config: &MechanicalConfiguration, settings: &GasketSettings) -> f64 {
    config
        .bottom_thickness
        .max(settings.hardware.head_height + settings.hardware.bearing_thickness)
}

/// Shared gasket cavity floor and bottom-shell base Z solver used by both
/// `EnclosureDatums` and `gasket::internal::envelope`.
pub fn gasket_floor_and_bottom(
    config: &MechanicalConfiguration,
    settings: &GasketSettings,
    nominal_floor: f64,
    occupied_bottom: f64,
    travel: f64,
) -> (f64, f64) {
    let floor_z = nominal_floor.min(occupied_bottom - travel - settings.tolerance);
    let bottom_thickness = gasket_bottom_thickness(config, settings);
    let bottom_z = floor_z - bottom_thickness;
    (floor_z, bottom_z)
}

// Default bezel top (from `pcb_top`) for floating-gasket builds without an
// explicit `TwoPieceSpec`: plated frames the switches, plateless sits lower.
const PLATED_BEZEL_TOP_MM: f64 = 8.5;
const PLATELESS_BEZEL_TOP_MM: f64 = 8.0;
/// Shared blind receiver insert seat depth on Top Mount architectures (`compilers::mounts`).
pub const TOP_MOUNT_INSERT_SEAT_DEPTH_MM: f64 = 3.5;
pub fn effective_carrier(spec: GasketSpec<'_>) -> GasketCarrier {
    if spec.plate_mode == PlateMode::Plateless && spec.style == GasketStyle::ORing {
        GasketCarrier::Pcb
    } else {
        spec.carrier
    }
}
fn select_closure_screw(
    settings: &GasketSettings,
    seam: f64,
    bottom_z: f64,
    floor_z: f64,
    clearance: f64,
) -> Result<(f64, f64), String> {
    let hardware = &settings.hardware;
    let grip = seam - (bottom_z + hardware.head_height);
    let length_correction = match hardware.length_datum {
        ScrewLengthDatum::UnderHead => 0.,
        ScrewLengthDatum::Overall => hardware.head_height,
        ScrewLengthDatum::Unresolved => {
            return Err(
                "Selected screw length datum is unresolved; supply a product drawing or explicit Custom datum.".into(),
            );
        }
    };
    if hardware.head_profile == ScrewHeadProfile::Countersunk
        && hardware.length_datum != ScrewLengthDatum::Overall
    {
        return Err("Countersunk screw length must use the overall-length datum.".into());
    }
    let available: Vec<_> = hardware
        .screw_lengths
        .iter()
        .copied()
        .filter(|l| hardware.fixed_length.is_none_or(|fixed| fixed == *l))
        .collect();
    let fits = |length: f64| {
        let reach = length - length_correction;
        reach - hardware.tip_allowance >= grip + hardware.thread_start + hardware.engagement
            && reach <= grip + hardware.seat_depth - hardware.bottoming_clearance
    };
    if let Some(length) = available
        .iter()
        .copied()
        .filter(|l| fits(*l))
        .min_by(f64::total_cmp)
    {
        return Ok((length, 0.));
    }
    available
        .iter()
        .copied()
        .filter_map(|length| {
            let depth = grip
                + hardware.thread_start
                + hardware.engagement
                + hardware.tip_allowance
                - (length - length_correction);
            (depth > 0. && depth < seam - floor_z - clearance && length > length_correction)
                .then_some((length, depth))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .ok_or_else(|| {
            "No listed screw reaches the insert with a supported boss and receiving clearance; choose a compatible length or insert.".into()
        })
}

/// Shared compiled closure joint `(z_from, z_to)` span for an internal gasket
/// enclosure (`env.bottom_z..env.parting` matching `gasket::internal::styles`).
pub fn gasket_closure_z_span(
    config: &MechanicalConfiguration,
    floor_z: f64,
    plate_top: f64,
) -> Option<(f64, f64)> {
    let spec = GasketSpec::of(&config.architecture)?;
    let settings = GasketSettings::resolve(spec);
    let bottom_z = floor_z - gasket_bottom_thickness(config, &settings);
    let compressed = GasketFoam::resolve(spec, &[]).compressed_thickness();
    let carrier_top = match effective_carrier(spec) {
        GasketCarrier::Plate => plate_top,
        GasketCarrier::Pcb => 0.0,
    };
    let seam = carrier_top + compressed;
    let parting = spec
        .two_piece
        .and_then(|s| s.parting_seam_z)
        .unwrap_or(seam);
    Some((bottom_z, parting))
}

/// Finished bezel/receiver top Z for two-piece and plate-mounted shells at `plate_top`,
/// accounting for Top Mount's blind receiver seat depth + roof clearance.
pub fn two_piece_resolved_top_z(
    architecture: &EnclosureArchitecture,
    plate_top: f64,
) -> Option<f64> {
    let spec = two_piece_spec(architecture)?;
    let requested = plate_top.max(spec.bezel_top_height);
    if matches!(architecture, EnclosureArchitecture::TopMount { .. }) {
        Some(
            requested
                .max(plate_top + TOP_MOUNT_INSERT_SEAT_DEPTH_MM + super::joints::MIN_BLIND_ROOF_MM),
        )
    } else {
        Some(requested)
    }
}

/// Shared compiled closure joint `(z_from, z_to)` span for two-piece and
/// plate-mounted enclosures (`compilers::two_piece::profile::closures_and_joints`).
pub fn two_piece_closure_z_span(
    architecture: &EnclosureArchitecture,
    bottom_z: f64,
    plate_bottom: f64,
    plate_top: f64,
) -> Option<(f64, f64)> {
    let spec = two_piece_spec(architecture)?;
    let integrated = matches!(architecture, EnclosureArchitecture::IntegratedPlate { .. });
    let precise = matches!(
        architecture,
        EnclosureArchitecture::TopMount { .. }
            | EnclosureArchitecture::BottomMount { .. }
            | EnclosureArchitecture::IntegratedPlate { .. }
    );
    let seam = spec.parting_seam_z.unwrap_or(if integrated {
        plate_bottom - 0.5
    } else {
        plate_bottom
    });
    let top_z = two_piece_resolved_top_z(architecture, plate_top)?;
    let closure_depth =
        TOP_MOUNT_INSERT_SEAT_DEPTH_MM.min(top_z - seam - super::joints::MIN_BLIND_ROOF_MM);
    let z_to = if precise { seam + closure_depth } else { top_z };
    Some((bottom_z, z_to))
}

pub struct GasketVertical {
    pub floor_z: f64,
    pub bottom_z: f64,
    pub parting: f64,
    pub length: f64,
    pub boss_depth: f64,
    pub top_height: f64,
}

/// Closure reach depends on the candidate floor. Keep the tower and roof
/// constraints in the same calculation as the actual gasket compiler.
pub fn gasket_vertical(
    config: &MechanicalConfiguration,
    settings: &GasketSettings,
    spec: GasketSpec<'_>,
    nominal_floor: f64,
    occupied_bottom: f64,
    seam: f64,
    contact: f64,
) -> Result<GasketVertical, String> {
    let carrier = effective_carrier(spec);
    let travel = spec.compression.downward_travel_mm;
    let two_piece = spec.two_piece;
    let hardware = &settings.hardware;
    let clearance = config.clearance.max(settings.tolerance);
    let (mut floor_z, mut bottom_z) = crate::mechanical::datums::gasket_floor_and_bottom(
        config,
        settings,
        nominal_floor,
        occupied_bottom,
        travel,
    );
    if carrier == GasketCarrier::Pcb {
        // The lower pad seat hangs below the PCB: drop the floor so support
        // towers keep at least 1 mm of height even on component-free boards
        // (whose occupied floor would otherwise sit above the seat).
        let tower_floor = contact - 1.;
        if floor_z > tower_floor {
            bottom_z -= floor_z - tower_floor;
            floor_z = tower_floor;
        }
    }
    if contact <= floor_z {
        return Err("Lower pad leaves no positive support tower above the floor.".into());
    }
    // The shell parting defaults to the upper gasket seat; an authored seam
    // may split the sandwich anywhere between the seats, but never outside
    // them: the seats stay on opposing shells so closure torque compresses the
    // shell seam without changing pad preload.
    let parting = two_piece
        .and_then(|spec| spec.parting_seam_z)
        .unwrap_or(seam);
    if !(contact <= parting && parting <= seam) {
        return Err(format!(
            "The gasket parting seam ({parting:.2} mm) must lie within the pad sandwich ({contact:.2}..{seam:.2} mm) so shell closure cannot change pad preload."
        ));
    }
    let (length, boss_depth) =
        select_closure_screw(settings, parting, bottom_z, floor_z, clearance)?;
    let mut top_height = (hardware.seat_depth - boss_depth + hardware.roof).max(hardware.roof);
    // `bezel_top_height` is measured from `pcb_top = 0.0` (matching `EnclosureDatums`).
    let bezel_top = two_piece.map(|spec| spec.bezel_top_height).unwrap_or(
        if spec.plate_mode == PlateMode::Plateless {
            PLATELESS_BEZEL_TOP_MM
        } else {
            PLATED_BEZEL_TOP_MM
        },
    );
    if bezel_top.is_finite() && bezel_top > parting {
        top_height = top_height.max(bezel_top - parting);
    }
    Ok(GasketVertical {
        floor_z,
        bottom_z,
        parting,
        length,
        boss_depth,
        top_height,
    })
}
/// Single structured input replacing the 5 telescoping `EnclosureDatums::solve_*` overloads.
#[derive(Clone, Copy, Debug)]
pub struct DatumSolveInput<'a> {
    pub config: &'a MechanicalConfiguration,
    pub nominal_floor_z: f64,
    pub occupied_floor_z: f64,
    pub battery_top_z: f64,
    pub battery_height: f64,
    pub wedge_gain_mm: f64,
    pub battery_sloped: bool,
}

impl<'a> DatumSolveInput<'a> {
    pub fn new(config: &'a MechanicalConfiguration, floor_z: f64) -> Self {
        Self {
            config,
            nominal_floor_z: floor_z,
            occupied_floor_z: floor_z,
            battery_top_z: -config.pcb_thickness,
            battery_height: 0.0,
            wedge_gain_mm: 0.0,
            battery_sloped: false,
        }
    }
}

impl EnclosureDatums {
    /// Solves canonical vertical datums from configuration, component underside floor,
    /// and resolved battery height.
    pub fn solve(input: DatumSolveInput<'_>) -> Self {
        Self::solve_for_candidate(input, input.config.battery.is_some())
    }

    pub(super) fn solve_for_candidate(input: DatumSolveInput<'_>, has_cell: bool) -> Self {
        let config = input.config;
        let nominal_floor_z = input.nominal_floor_z;
        let occupied_floor_z = input.occupied_floor_z;
        let battery_top_z = input.battery_top_z;
        let battery_height = input.battery_height;
        let wedge_gain_mm = input.wedge_gain_mm;
        let battery_sloped = input.battery_sloped;
        let pcb_top = 0.0;
        let pcb_bottom = -config.pcb_thickness;
        let plate_bottom = config.plate_to_pcb;
        let plate_top = plate_bottom + config.plate_thickness;
        let plate_foam_z = pcb_top;
        let plate_foam_thickness = config.plate_foam_thickness;
        let bottom_foam_thickness = config.bottom_foam_thickness;
        let bottom_foam_z = pcb_bottom - bottom_foam_thickness;
        let gasket = GasketSpec::of(&config.architecture).map(|spec| {
            (
                GasketSettings::resolve(spec),
                GasketFoam::resolve(spec, &[]),
            )
        });
        let gasket_travel = config
            .architecture
            .gasket_compression()
            .map_or(0.0, |compression| compression.downward_travel_mm);
        let bottom_thickness = match &gasket {
            Some((settings, _)) => gasket_bottom_thickness(config, settings),
            None => config.bottom_thickness,
        };
        let default_seam_z = if let Some((_, foam)) = &gasket {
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
        let gasket_clear = gasket
            .as_ref()
            .map_or(0.0, |(settings, _)| gasket_travel + settings.tolerance);
        let (battery_z, floor_z, bottom_z, battery_recessed, battery_gasket_clearance) =
            if !has_cell
                || battery_height <= 0.0
                || !wedge_gain_mm.is_finite()
                || wedge_gain_mm <= 1e-6
            {
                let battery_z = if has_cell {
                    battery_top_z.min(pcb_bottom) - battery_height
                } else {
                    bottom_foam_z - battery_height
                };
                let nominal_floor = nominal_floor_z.min(bottom_foam_z).min(battery_z);
                let occupied_bottom = occupied_floor_z
                    .min(pcb_bottom)
                    .min(bottom_foam_z)
                    .min(battery_z);
                let (floor_z, bottom_z) = if let Some((settings, _)) = &gasket {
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
                let base_nominal_floor = nominal_floor_z.min(bottom_foam_z);
                let base_occupied_bottom = occupied_floor_z.min(pcb_bottom).min(bottom_foam_z);
                let (base_floor_z, base_bottom_z) = if let Some((settings, _)) = &gasket {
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
                let recessed_battery_z =
                    battery_top_z.min(pcb_bottom) - gasket_clear - battery_height;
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
        let parting_seam_z = two_piece_spec(&config.architecture)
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

    pub fn enclosure_top(&self, architecture: &EnclosureArchitecture) -> f64 {
        if let Some(spec) = two_piece_spec(architecture) {
            let (_, top) = self.top_case_range(spec.bezel_top_height);
            return self.plate_top.max(top);
        }
        if let EnclosureArchitecture::Sandwich { layers } = architecture {
            // Wave 2 (Lane C) unification: the Sandwich top is the anchored
            // stack top (SwitchPlate at `plate_bottom`), identical to
            // `battery_fit::sandwich_elevations` and `enclosure_wall_top` —
            // never the legacy bottom-up sum of every layer.
            if let Some(top) = sandwich_resolved_top_z(layers, self.bottom_z, self.plate_bottom) {
                return self.plate_top.max(top);
            }
            return self.plate_top;
        }
        self.plate_top.max(self.parting_seam_z)
    }

    pub fn enclosure_top_for_config(&self, config: &MechanicalConfiguration) -> f64 {
        if let EnclosureArchitecture::Tray {
            profile,
            rim_height_mm,
        } = &config.architecture
        {
            let rim = match profile {
                TrayProfile::Recessed => {
                    rim_height_mm.unwrap_or(crate::mechanical::types::TRAY_RECESSED_RIM_TOP_MM)
                }
                TrayProfile::LowProfile => {
                    rim_height_mm.unwrap_or((self.plate_top - 0.5).max(self.plate_bottom))
                }
            };
            if rim.is_finite() && rim >= self.plate_top - 0.5 - 1e-6 {
                return rim;
            }
        }
        self.enclosure_top(&config.architecture)
    }

    /// Finished bezel/receiver top Z for two-piece and plate-mounted shells,
    /// accounting for Top Mount's blind receiver seat depth + roof clearance.
    pub fn resolved_two_piece_top_z(&self, architecture: &EnclosureArchitecture) -> Option<f64> {
        two_piece_resolved_top_z(architecture, self.plate_top)
    }

    /// Canonical finished shell top Z for `config`, matching compiled shells.
    pub fn resolved_shell_top_z(&self, config: &MechanicalConfiguration) -> f64 {
        self.resolved_two_piece_top_z(&config.architecture)
            .unwrap_or_else(|| self.enclosure_top_for_config(config).max(self.plate_top))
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

/// Default enclosed roof kept above a USB-C corridor when raising the
/// Sandwich top to fit (`Raise top case to fit`): 1.5 mm of printable stock
/// between the corridor ceiling and the bezel top face. Callers with a
/// process-specific roof pass their own `min_roof_mm` to
/// [`sandwich_resolve_usb`] instead.
pub const SANDWICH_USB_MIN_ROOF_MM: f64 = 1.5;

/// Longest stock through-bolt (mm) a Sandwich stack auto-validates against
/// (M2×30, the longest commonly stocked cheese-head machine screw). Stacks
/// taller than this need custom fasteners; pass an explicit limit to
/// [`sandwich_validate_bolt_length`] to override.
pub const SANDWICH_MAX_THROUGH_BOLT_MM: f64 = 30.0;

/// Switch access above the plate (mm) by family: MX/ChocV2 need 5.0 mm of
/// stem travel + housing, ChocV1 needs 3.5 mm, Gateron LP needs 4.0 mm.
/// Matches [`crate::mechanical::profiles::switch_mounting_datum`].
pub fn sandwich_switch_access_above_plate_mm(family: crate::model::MechanicalSwitchFamily) -> f64 {
    crate::mechanical::profiles::switch_mounting_datum(family)
}

/// Keycap travel clearance above the plate (mm): 12.0 mm for MX-height
/// keycaps, 6.0 mm for Choc-height. Matches the keepout envelope in
/// [`crate::mechanical::keepouts`] (choc vs full-height).
pub fn sandwich_keycap_clearance_above_plate_mm(choc: bool) -> f64 {
    if choc { 6.0 } else { 12.0 }
}

/// Index of the `SwitchPlate` anchor a Sandwich stack elevates from, or `None`
/// for stacks without one (which start at the bottom instead).
pub fn sandwich_anchor_index(layers: &[StackLayerSpec]) -> Option<usize> {
    layers
        .iter()
        .position(|layer| layer.kind == StackLayerKind::SwitchPlate)
}

/// Canonical Sandwich layer-base elevations (`layers.len() + 1` entries).
///
/// This is the single unified elevation path shared by `datums`,
/// `battery_fit`, `sandwich.rs`, and preview (Wave 2 Lane C): the SwitchPlate
/// anchors at `plate_bottom` and every other layer stacks outward from it;
/// stacks without a SwitchPlate start at `bottom_z`. `battery_fit` keeps its
/// thin wrapper until the coordinator merge delegates it here.
pub fn sandwich_stack_elevations(
    layers: &[StackLayerSpec],
    bottom_z: f64,
    plate_bottom: f64,
) -> Vec<f64> {
    let anchor = sandwich_anchor_index(layers);
    let mut elevations = vec![bottom_z; layers.len() + 1];
    let start = anchor.unwrap_or(0);
    if anchor.is_some() {
        elevations[start] = plate_bottom;
        for i in (0..start).rev() {
            elevations[i] = elevations[i + 1] - layers[i].thickness;
        }
    }
    for i in start..layers.len() {
        elevations[i + 1] = elevations[i] + layers[i].thickness;
    }
    elevations
}

/// Finished Sandwich stack top Z, or `None` for an empty layer list.
pub fn sandwich_resolved_top_z(
    layers: &[StackLayerSpec],
    bottom_z: f64,
    plate_bottom: f64,
) -> Option<f64> {
    if layers.is_empty() {
        return None;
    }
    sandwich_stack_elevations(layers, bottom_z, plate_bottom)
        .last()
        .copied()
}

/// Config-only Sandwich stack top for stacks anchored at a SwitchPlate (`None`
/// without one): `plate_bottom` plus every layer from the anchor up. This is
/// the [`enclosure_wall_top`] Sandwich arm, factored out so port validation
/// and datum-derived tops share one home.
pub fn sandwich_anchored_top_z(layers: &[StackLayerSpec], plate_bottom: f64) -> Option<f64> {
    let anchor = sandwich_anchor_index(layers)?;
    let above: f64 = layers[anchor..].iter().map(|layer| layer.thickness).sum();
    Some(plate_bottom + above)
}

/// Designated adjustable upper frame: the topmost open frame above the
/// SwitchPlate anchor (the standard upper bezel, or the designated upper frame
/// in custom multilayer stacks). Closed lids above the plate are not bezel
/// adjustments, so kinds other than open frame/diffuser never match; stacks
/// without an anchor search the whole list. `None` when no upper frame exists.
pub fn sandwich_upper_layer_index(layers: &[StackLayerSpec]) -> Option<usize> {
    let start = sandwich_anchor_index(layers).map_or(0, |anchor| anchor + 1);
    layers
        .iter()
        .enumerate()
        .skip(start)
        .rfind(|(_, layer)| {
            matches!(
                layer.kind,
                StackLayerKind::OpenMidFrame | StackLayerKind::Diffuser
            )
        })
        .map(|(index, _)| index)
}

/// Resolved geometry of the adjustable Sandwich upper frame: the Construction
/// `Top case height` (above the switch plate), `Top case elevation` (base and
/// top Z), and backing layer.
#[derive(Clone, Debug, PartialEq)]
pub struct SandwichUpperGeometry {
    pub layer_index: usize,
    pub base_z: f64,
    pub thickness_mm: f64,
    pub top_z: f64,
    pub height_above_plate_mm: f64,
}

/// Resolves [`SandwichUpperGeometry`], or `None` when the stack carries no
/// adjustable upper frame above the switch plate.
pub fn sandwich_upper_geometry(
    layers: &[StackLayerSpec],
    datums: &EnclosureDatums,
) -> Option<SandwichUpperGeometry> {
    let layer_index = sandwich_upper_layer_index(layers)?;
    let elevations = sandwich_stack_elevations(layers, datums.bottom_z, datums.plate_bottom);
    let base_z = *elevations.get(layer_index)?;
    let top_z = *elevations.get(layer_index + 1)?;
    Some(SandwichUpperGeometry {
        layer_index,
        base_z,
        thickness_mm: layers[layer_index].thickness,
        top_z,
        height_above_plate_mm: top_z - datums.plate_top,
    })
}

/// Edits the standard Sandwich upper bezel thickness directly (or the
/// designated upper frame in custom multilayer stacks). Because the stack
/// anchors at the switch plate, PCB/plate/bottom-plate/battery elevations never
/// shift; only the upper frame top (and any lid above it) moves.
pub fn sandwich_set_upper_thickness(
    layers: &[StackLayerSpec],
    thickness_mm: f64,
) -> Result<Vec<StackLayerSpec>, String> {
    crate::model::require_finite_positive(thickness_mm, "Sandwich upper bezel thickness")?;
    let index = sandwich_upper_layer_index(layers).ok_or_else(|| {
        "This Sandwich stack has no adjustable upper frame above the switch plate.".to_string()
    })?;
    let mut revised = layers.to_vec();
    revised[index].thickness = thickness_mm;
    Ok(revised)
}

/// Shared compiled Sandwich through-bolt span (`low..high` across all stack
/// layers), matching the compiler joint span.
pub fn sandwich_bolt_span_mm(
    layers: &[StackLayerSpec],
    datums: &EnclosureDatums,
) -> Option<(f64, f64)> {
    if layers.is_empty() {
        return None;
    }
    let elevations = sandwich_stack_elevations(layers, datums.bottom_z, datums.plate_bottom);
    Some((elevations[0], elevations[layers.len()]))
}

/// Validates a through-bolt span against the longest available bolt: the span
/// must be finite, positive, and within `max_bolt_length_mm`.
pub fn sandwich_validate_bolt_length(
    span: (f64, f64),
    max_bolt_length_mm: f64,
) -> Result<(), String> {
    crate::model::require_finite_positive(max_bolt_length_mm, "Maximum bolt length")?;
    let length = span.1 - span.0;
    if !length.is_finite() || length <= 0.0 {
        return Err("The Sandwich through-bolt span must be finite and positive.".into());
    }
    if length > max_bolt_length_mm {
        return Err(format!(
            "The Sandwich stack ({length:.2} mm) exceeds the longest through-bolt ({max_bolt_length_mm:.2} mm)."
        ));
    }
    Ok(())
}

/// How a USB corridor relates to the current Sandwich top: it already fits
/// under an enclosed roof, or the caller must choose between raising the top
/// case and opening the port as a top-edge notch.
#[derive(Clone, Debug, PartialEq)]
pub enum SandwichUsbResolution {
    FitsEnclosed {
        top_z: f64,
        headroom_mm: f64,
    },
    RaiseTopCase {
        current_top_z: f64,
        required_top_z: f64,
        raise_delta_mm: f64,
        raised_upper_thickness_mm: f64,
        /// Whether `Open USB notch to top edge` is structurally available as
        /// the lower-profile alternative (the corridor overlaps the bezel stock
        /// so a top-edge notch can release it).
        notch_feasible: bool,
    },
}

/// Resolves USB-C headroom above the switch plate against the current Sandwich
/// top: enclosed corridors keep a DFM-valid `min_roof_mm` roof above
/// `usb_top_z`, otherwise the caller chooses `Raise top case to fit` (exact
/// raised upper thickness included) vs `Open USB notch to top edge` (keeps the
/// lower profile where `notch_feasible`). Returns `None` when the stack has no
/// adjustable upper frame.
pub fn sandwich_resolve_usb(
    layers: &[StackLayerSpec],
    datums: &EnclosureDatums,
    usb_bottom_z: f64,
    usb_top_z: f64,
    min_roof_mm: f64,
) -> Option<SandwichUsbResolution> {
    if !usb_bottom_z.is_finite()
        || !usb_top_z.is_finite()
        || usb_top_z <= usb_bottom_z
        || !min_roof_mm.is_finite()
        || min_roof_mm < 0.0
    {
        return None;
    }
    let upper = sandwich_upper_geometry(layers, datums)?;
    if !upper.top_z.is_finite() || !upper.thickness_mm.is_finite() {
        return None;
    }
    let required_top_z = usb_top_z + min_roof_mm;
    if upper.top_z >= required_top_z {
        return Some(SandwichUsbResolution::FitsEnclosed {
            top_z: upper.top_z,
            headroom_mm: upper.top_z - required_top_z,
        });
    }
    let raise_delta_mm = required_top_z - upper.top_z;
    Some(SandwichUsbResolution::RaiseTopCase {
        current_top_z: upper.top_z,
        required_top_z,
        raise_delta_mm,
        raised_upper_thickness_mm: upper.thickness_mm + raise_delta_mm,
        notch_feasible: usb_bottom_z < upper.top_z,
    })
}

/// Raises the Sandwich upper frame so the stack top reaches at least
/// `required_top_z` (`Fit to components` / `Raise top case to fit`). Returns
/// the layers unchanged when the current top already reaches it, and `None`
/// when the stack has no adjustable upper frame or the requirement is not finite.
pub fn sandwich_raise_top_to_fit(
    layers: &[StackLayerSpec],
    datums: &EnclosureDatums,
    required_top_z: f64,
) -> Option<Vec<StackLayerSpec>> {
    if !required_top_z.is_finite() {
        return None;
    }
    let upper = sandwich_upper_geometry(layers, datums)?;
    if upper.top_z >= required_top_z {
        return Some(layers.to_vec());
    }
    sandwich_set_upper_thickness(layers, upper.thickness_mm + (required_top_z - upper.top_z)).ok()
}

/// Fits the Sandwich top to an occupied component/switch envelope above the
/// plate: raises the upper frame so the stack top clears `occupied_top_z` by
/// `clearance_mm`. See [`sandwich_raise_top_to_fit`] for the return contract.
pub fn sandwich_fit_to_components(
    layers: &[StackLayerSpec],
    datums: &EnclosureDatums,
    occupied_top_z: f64,
    clearance_mm: f64,
) -> Option<Vec<StackLayerSpec>> {
    if !occupied_top_z.is_finite() || !clearance_mm.is_finite() || clearance_mm < 0.0 {
        return None;
    }
    sandwich_raise_top_to_fit(layers, datums, occupied_top_z + clearance_mm)
}

/// Minimum recommended Sandwich stack top Z: clears switch access above the
/// plate, an enclosed USB corridor top, and occupied component tops (each with
/// clearance). Terms that are `None` or non-finite are ignored; `None` only
/// when `plate_top_z` itself is not finite.
pub fn sandwich_min_recommended_top_z(
    plate_top_z: f64,
    switch_access_above_plate_mm: f64,
    usb_enclosed_top_z: Option<f64>,
    component_top_z: Option<f64>,
    clearance_mm: f64,
) -> Option<f64> {
    if !plate_top_z.is_finite() {
        return None;
    }
    let mut top = plate_top_z
        + if switch_access_above_plate_mm.is_finite() {
            switch_access_above_plate_mm.max(0.0)
        } else {
            0.0
        };
    for term in [usb_enclosed_top_z, component_top_z] {
        if let Some(value) = term.filter(|value| value.is_finite()) {
            top = top.max(value);
        }
    }
    if clearance_mm.is_finite() && clearance_mm > 0.0 {
        top += clearance_mm;
    }
    Some(top)
}

/// Computed Sandwich fit/headroom data for the Case consumer (Wave 3G C1):
/// upper-bezel geometry, USB resolution, bolt span/validation, and the
/// minimum recommended top. All elevations are absolute Z (mm).
#[derive(Clone, Debug, PartialEq)]
pub struct SandwichFitReport {
    /// Adjustable upper frame geometry, when the stack has one.
    pub upper: Option<SandwichUpperGeometry>,
    /// Finished stack top Z, when the layer list is non-empty.
    pub stack_top_z: Option<f64>,
    /// Through-bolt span (`low..high`), matching the compiler joint span.
    pub bolt_span: Option<(f64, f64)>,
    /// Bolt validation against `max_bolt_length_mm` (`Ok` fits).
    pub bolt_validation: Result<(), String>,
    /// USB-C headroom resolution against the current top, when a USB
    /// corridor (`usb_bottom_z..usb_top_z`) was supplied.
    pub usb: Option<SandwichUsbResolution>,
    /// Minimum recommended stack top Z (switch access + USB + components).
    pub min_recommended_top_z: Option<f64>,
}

impl SandwichFitReport {
    /// Absolute target for an actionable Fit to components edit.
    pub fn fit_target(&self) -> Option<f64> {
        let top = self.upper.as_ref()?.top_z;
        // Applying the saved thickness delta and adding the frame base back
        // can land one ULP below the recommendation. Avoid a second edit for
        // that rounding residue, but never suppress a required USB roof raise.
        let needs_roof = matches!(self.usb, Some(SandwichUsbResolution::RaiseTopCase { .. }));
        self.min_recommended_top_z
            .filter(|target| top < *target && (needs_roof || top.next_up() < *target))
    }
}

/// Computes [`SandwichFitReport`] for `layers` at `datums`.
///
/// `usb` is the resolved USB corridor Z band (`None` skips USB resolution);
/// `switch_access_above_plate_mm` is the max family datum (see
/// [`sandwich_switch_access_above_plate_mm`]); `component_top_z` is the max
/// occupied component top above the plate (`None` skips). `clearance_mm` pads
/// the minimum recommended top; `max_bolt_length_mm` overrides
/// [`SANDWICH_MAX_THROUGH_BOLT_MM`] when finite positive.
#[allow(clippy::too_many_arguments)]
pub fn sandwich_fit_report(
    layers: &[StackLayerSpec],
    datums: &EnclosureDatums,
    usb: Option<(f64, f64)>,
    switch_access_above_plate_mm: f64,
    component_top_z: Option<f64>,
    clearance_mm: f64,
    max_bolt_length_mm: Option<f64>,
) -> SandwichFitReport {
    let upper = sandwich_upper_geometry(layers, datums);
    let stack_top_z = sandwich_resolved_top_z(layers, datums.bottom_z, datums.plate_bottom);
    let bolt_span = sandwich_bolt_span_mm(layers, datums);
    let max_bolt = max_bolt_length_mm
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(SANDWICH_MAX_THROUGH_BOLT_MM);
    let bolt_validation = match bolt_span {
        Some(span) => sandwich_validate_bolt_length(span, max_bolt),
        None => Err("This Sandwich stack has no layers to bolt.".into()),
    };
    let usb_resolution = usb.and_then(|(bottom, top)| {
        sandwich_resolve_usb(layers, datums, bottom, top, SANDWICH_USB_MIN_ROOF_MM)
    });
    // Using the existing frame top for a fitting port adds clearance again on every Fit.
    let usb_enclosed_top_z = usb
        .filter(|_| usb_resolution.is_some())
        .map(|(_, top)| top + SANDWICH_USB_MIN_ROOF_MM);
    let min_recommended_top_z = sandwich_min_recommended_top_z(
        datums.plate_top,
        switch_access_above_plate_mm,
        usb_enclosed_top_z,
        component_top_z,
        clearance_mm,
    );
    SandwichFitReport {
        upper,
        stack_top_z,
        bolt_span,
        bolt_validation,
        usb: usb_resolution,
        min_recommended_top_z,
    }
}

fn two_piece_spec(architecture: &EnclosureArchitecture) -> Option<&TwoPieceSpec> {
    match architecture {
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
        config
    }

    #[test]
    fn flat_solve_keeps_the_legacy_datums() {
        let config = battery_config();
        let datums = EnclosureDatums::solve(DatumSolveInput {
            config: &config,
            nominal_floor_z: -8.0,
            occupied_floor_z: -8.0,
            battery_top_z: -config.pcb_thickness,
            battery_height: 6.0,
            wedge_gain_mm: 0.0,
            battery_sloped: false,
        });
        assert_eq!(datums.battery_z, -7.6);
        assert_eq!(datums.floor_z, -8.0);
        assert_eq!(datums.bottom_z, -11.0);
        assert!(!datums.battery_recessed);
        assert_eq!(datums.battery_gasket_clearance, 0.0);
        assert!(datums.is_valid());
        assert_eq!(
            datums,
            EnclosureDatums::solve(DatumSolveInput {
                config: &config,
                nominal_floor_z: -8.0,
                occupied_floor_z: -8.0,
                battery_top_z: -config.pcb_thickness,
                battery_height: 6.0,
                wedge_gain_mm: 0.0,
                battery_sloped: false,
            })
        );
    }

    #[test]
    fn wedge_gain_covering_the_excess_requires_no_floor_drop() {
        let config = battery_config();
        let datums = EnclosureDatums::solve(DatumSolveInput {
            config: &config,
            nominal_floor_z: -8.0,
            occupied_floor_z: -8.0,
            battery_top_z: -config.pcb_thickness,
            battery_height: 7.0,
            wedge_gain_mm: 1.0,
            battery_sloped: false,
        });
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
        let datums = EnclosureDatums::solve(DatumSolveInput {
            config: &config,
            nominal_floor_z: -8.0,
            occupied_floor_z: -8.0,
            battery_top_z: -config.pcb_thickness,
            battery_height: 7.0,
            wedge_gain_mm: 0.5,
            battery_sloped: false,
        });
        close(datums.battery_z, -8.6);
        close(datums.floor_z, -8.1);
        close(datums.bottom_z, -11.1);
        assert!(datums.battery_recessed);
        assert!(datums.is_valid());
    }

    #[test]
    fn gasket_clearance_is_reserved_above_the_battery_once() {
        let mut config = battery_config();
        let mut architecture = EnclosureArchitecture::plate_tab_gasket_default();
        if let EnclosureArchitecture::Gasket { compression, .. } = &mut architecture {
            compression.downward_travel_mm = 1.0;
        }
        config.architecture = architecture;
        let clear = 1.0 + GasketCompressionSpec::poron_default().tolerance_mm;
        let datums = EnclosureDatums::solve(DatumSolveInput {
            config: &config,
            nominal_floor_z: -8.0,
            occupied_floor_z: -8.0,
            battery_top_z: -config.pcb_thickness,
            battery_height: 6.0,
            wedge_gain_mm: 2.0,
            battery_sloped: false,
        });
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
        let mut datums = EnclosureDatums::solve(DatumSolveInput {
            config: &config,
            nominal_floor_z: -8.0,
            occupied_floor_z: -8.0,
            battery_top_z: -config.pcb_thickness,
            battery_height: 7.0,
            wedge_gain_mm: 1.0,
            battery_sloped: false,
        });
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
        let sloped = EnclosureDatums::solve(DatumSolveInput {
            config: &config,
            nominal_floor_z: -8.0,
            occupied_floor_z: -8.0,
            battery_top_z: -config.pcb_thickness,
            battery_height: 7.0,
            wedge_gain_mm: 1.0,
            battery_sloped: true,
        });
        assert!(sloped.battery_recessed);
        assert!(sloped.battery_sloped);
        assert!(sloped.is_valid());

        let flush = EnclosureDatums::solve(DatumSolveInput {
            config: &config,
            nominal_floor_z: -8.0,
            occupied_floor_z: -8.0,
            battery_top_z: -config.pcb_thickness,
            battery_height: 7.0,
            wedge_gain_mm: 0.0,
            battery_sloped: true,
        });
        assert!(!flush.battery_recessed);
        assert!(!flush.battery_sloped);
        assert!(flush.is_valid());
    }

    #[test]
    fn legacy_battery_solve_keeps_the_cell_level() {
        let config = battery_config();
        let datums = EnclosureDatums::solve(DatumSolveInput {
            config: &config,
            nominal_floor_z: -8.0,
            occupied_floor_z: -8.0,
            battery_top_z: -config.pcb_thickness,
            battery_height: 7.0,
            wedge_gain_mm: 1.0,
            battery_sloped: false,
        });
        assert!(datums.battery_recessed);
        assert!(!datums.battery_sloped);
    }

    // Wave 2 (Lane C): one unified Sandwich top across the anchored stack
    // elevations, the datum-derived enclosure top, and port validation —
    // the framed fixture tops out at plate 5.0 + bezel 3.0 = 8.0 on every path.
    #[test]
    fn sandwich_top_is_unified_across_datums_wall_and_elevations() {
        use crate::test_support::framed_sandwich_layers;
        let layers = framed_sandwich_layers();
        let mut config = rigid_configuration("board");
        config.architecture = EnclosureArchitecture::Sandwich {
            layers: layers.clone(),
        };
        let datums = EnclosureDatums::solve(DatumSolveInput::new(&config, -8.0));
        assert!(datums.is_valid());
        let elevated = sandwich_resolved_top_z(&layers, datums.bottom_z, datums.plate_bottom);
        assert_eq!(elevated, Some(8.0));
        assert_eq!(
            sandwich_anchored_top_z(&layers, datums.plate_bottom),
            Some(8.0)
        );
        assert_eq!(enclosure_wall_top(&config), 8.0);
        assert_eq!(datums.enclosure_top(&config.architecture), 8.0);
        assert_eq!(datums.resolved_shell_top_z(&config), 8.0);
        // The legacy bottom-up sum (bottom_z + 15.6 stack) no longer leaks in.
        assert!((datums.bottom_z + 15.6 - 8.0).abs() > 1e-9);
    }

    // Wave 2 (Lane C): the adjustable upper frame is the bezel above the
    // switch plate, and editing its thickness moves only the stack top —
    // every elevation at and below the plate anchor is bit-identical.
    #[test]
    fn sandwich_upper_geometry_edits_move_only_the_stack_top() {
        use crate::test_support::framed_sandwich_layers;
        let layers = framed_sandwich_layers();
        let mut config = rigid_configuration("board");
        config.architecture = EnclosureArchitecture::Sandwich {
            layers: layers.clone(),
        };
        let datums = EnclosureDatums::solve(DatumSolveInput::new(&config, -8.0));
        assert_eq!(sandwich_anchor_index(&layers), Some(2));
        assert_eq!(sandwich_upper_layer_index(&layers), Some(3));
        assert_eq!(
            sandwich_upper_geometry(&layers, &datums),
            Some(SandwichUpperGeometry {
                layer_index: 3,
                base_z: 5.0,
                thickness_mm: 3.0,
                top_z: 8.0,
                height_above_plate_mm: 3.0,
            })
        );
        let before = sandwich_stack_elevations(&layers, datums.bottom_z, datums.plate_bottom);
        let revised = sandwich_set_upper_thickness(&layers, 5.0).unwrap();
        assert_eq!(revised[3].thickness, 5.0);
        assert_eq!(&revised[..3], &layers[..3]);
        let after = sandwich_stack_elevations(&revised, datums.bottom_z, datums.plate_bottom);
        assert_eq!(&after[..=2], &before[..=2]);
        assert_eq!(after[3], 5.0);
        assert_eq!(after[4], 10.0);
        assert_eq!(
            sandwich_resolved_top_z(&revised, datums.bottom_z, datums.plate_bottom),
            Some(10.0)
        );
        // Custom multilayer stacks adjust the topmost frame above the plate.
        let mut custom = layers.clone();
        custom.push(crate::model::StackLayerSpec {
            id: "trim".into(),
            name: "Trim".into(),
            kind: crate::model::StackLayerKind::OpenMidFrame,
            thickness: 1.0,
            inset: None,
        });
        assert_eq!(sandwich_upper_layer_index(&custom), Some(4));
        // A closed lid above the plate is not a bezel adjustment.
        let mut lidded = layers.clone();
        lidded[3].kind = crate::model::StackLayerKind::ClosedPlate;
        assert_eq!(sandwich_upper_layer_index(&lidded), None);
        assert!(sandwich_upper_geometry(&lidded, &datums).is_none());
        assert!(sandwich_set_upper_thickness(&lidded, 4.0).is_err());
        assert!(sandwich_set_upper_thickness(&layers, 0.0).is_err());
        assert!(sandwich_set_upper_thickness(&layers, f64::NAN).is_err());
        assert!(sandwich_set_upper_thickness(&[], 3.0).is_err());
    }

    // Wave 2 (Lane C): USB-C headroom resolves to fits-enclosed, raise-to-fit
    // with an exact raised thickness, or a feasible top-edge notch.
    #[test]
    fn sandwich_usb_resolution_covers_fits_raise_and_notch() {
        use crate::test_support::framed_sandwich_layers;
        let layers = framed_sandwich_layers();
        let mut config = rigid_configuration("board");
        config.architecture = EnclosureArchitecture::Sandwich {
            layers: layers.clone(),
        };
        let datums = EnclosureDatums::solve(DatumSolveInput::new(&config, -8.0));
        assert_eq!(
            sandwich_resolve_usb(&layers, &datums, 0.0, 6.0, SANDWICH_USB_MIN_ROOF_MM),
            Some(SandwichUsbResolution::FitsEnclosed {
                top_z: 8.0,
                headroom_mm: 0.5,
            })
        );
        assert_eq!(
            sandwich_resolve_usb(&layers, &datums, 0.0, 7.5, SANDWICH_USB_MIN_ROOF_MM),
            Some(SandwichUsbResolution::RaiseTopCase {
                current_top_z: 8.0,
                required_top_z: 9.0,
                raise_delta_mm: 1.0,
                raised_upper_thickness_mm: 4.0,
                notch_feasible: true,
            })
        );
        // A corridor floating entirely above the bezel cannot notch open.
        assert_eq!(
            sandwich_resolve_usb(&layers, &datums, 9.0, 10.0, SANDWICH_USB_MIN_ROOF_MM),
            Some(SandwichUsbResolution::RaiseTopCase {
                current_top_z: 8.0,
                required_top_z: 11.5,
                raise_delta_mm: 3.5,
                raised_upper_thickness_mm: 6.5,
                notch_feasible: false,
            })
        );
        for (bottom, top, roof) in [
            (f64::NAN, 6.0, 1.5),
            (0.0, f64::NAN, 1.5),
            (6.0, 6.0, 1.5),
            (7.0, 6.0, 1.5),
            (0.0, 6.0, f64::NAN),
            (0.0, 6.0, -0.5),
        ] {
            assert_eq!(
                sandwich_resolve_usb(&layers, &datums, bottom, top, roof),
                None,
                "bottom={bottom} top={top} roof={roof}"
            );
        }
    }

    // Wave 2 (Lane C): fit-to-components raises the upper frame to clear the
    // envelope, leaves fitting stacks untouched, and validates bolt spans.
    #[test]
    fn sandwich_fit_raise_and_bolt_span() {
        use crate::test_support::framed_sandwich_layers;
        let layers = framed_sandwich_layers();
        let mut config = rigid_configuration("board");
        config.architecture = EnclosureArchitecture::Sandwich {
            layers: layers.clone(),
        };
        let datums = EnclosureDatums::solve(DatumSolveInput::new(&config, -8.0));
        let raised = sandwich_fit_to_components(&layers, &datums, 9.0, 0.5).unwrap();
        assert_eq!(raised[3].thickness, 4.5);
        assert_eq!(
            sandwich_resolved_top_z(&raised, datums.bottom_z, datums.plate_bottom),
            Some(9.5)
        );
        assert_eq!(
            sandwich_raise_top_to_fit(&layers, &datums, 8.0),
            Some(layers.clone())
        );
        assert_eq!(
            sandwich_raise_top_to_fit(&layers, &datums, 7.0),
            Some(layers.clone())
        );
        assert_eq!(sandwich_raise_top_to_fit(&layers, &datums, f64::NAN), None);
        assert_eq!(
            sandwich_fit_to_components(&layers, &datums, f64::NAN, 0.5),
            None
        );
        assert_eq!(
            sandwich_fit_to_components(&layers, &datums, 9.0, -0.5),
            None
        );
        assert_eq!(
            sandwich_min_recommended_top_z(5.0, 2.0, Some(9.0), Some(7.0), 0.5),
            Some(9.5)
        );
        assert_eq!(
            sandwich_min_recommended_top_z(5.0, f64::NAN, None, None, 0.0),
            Some(5.0)
        );
        assert_eq!(
            sandwich_min_recommended_top_z(f64::NAN, 2.0, None, None, 0.0),
            None
        );
        let span = sandwich_bolt_span_mm(&layers, &datums).unwrap();
        let elevations = sandwich_stack_elevations(&layers, datums.bottom_z, datums.plate_bottom);
        assert_eq!(span, (elevations[0], elevations[4]));
        assert!(sandwich_validate_bolt_length(span, span.1 - span.0).is_ok());
        assert!(sandwich_validate_bolt_length(span, span.1 - span.0 - 0.5).is_err());
        assert!(sandwich_validate_bolt_length((0.0, 0.0), 10.0).is_err());
        assert!(sandwich_validate_bolt_length(span, 0.0).is_err());
        assert_eq!(sandwich_bolt_span_mm(&[], &datums), None);
    }

    // Wave 3G C1: the Case fit report bundles upper geometry, USB headroom,
    // bolt validation, and the minimum recommended top in one call.
    #[test]
    fn sandwich_fit_report_bundles_geometry_headroom_and_bolt_validation() {
        use crate::test_support::framed_sandwich_layers;
        let layers = framed_sandwich_layers();
        let mut config = rigid_configuration("board");
        config.architecture = EnclosureArchitecture::Sandwich {
            layers: layers.clone(),
        };
        let datums = EnclosureDatums::solve(DatumSolveInput::new(&config, -8.0));
        // Fitting USB corridor (top 6.0 + 1.5 roof = 7.5 under the 8.0 top).
        let fitting = sandwich_fit_report(&layers, &datums, Some((4.0, 6.0)), 5.0, None, 0.5, None);
        assert_eq!(
            fitting.upper.as_ref().map(|u| (u.top_z, u.thickness_mm)),
            Some((8.0, 3.0))
        );
        assert_eq!(fitting.stack_top_z, Some(8.0));
        assert!(fitting.bolt_span.is_some());
        assert!(fitting.bolt_validation.is_ok());
        assert!(matches!(
            fitting.usb,
            Some(SandwichUsbResolution::FitsEnclosed { .. })
        ));
        // Switch access (plate_top 5.0 + 5.0 MX) dominates the fitting USB top.
        assert_eq!(fitting.min_recommended_top_z, Some(10.5));
        // Tall USB corridor forces raise-to-fit with exact numbers.
        let raised = sandwich_fit_report(&layers, &datums, Some((4.0, 9.0)), 5.0, None, 0.5, None);
        assert!(matches!(
            raised.usb,
            Some(SandwichUsbResolution::RaiseTopCase {
                required_top_z: 10.5,
                raised_upper_thickness_mm: 5.5,
                ..
            })
        ));
        assert_eq!(raised.min_recommended_top_z, Some(11.0));
        // A 40 mm stack exceeds the stock M2x30 bolt.
        let mut tall = layers.clone();
        tall[1].thickness = 30.0;
        let bolted = sandwich_fit_report(&tall, &datums, None, 5.0, None, 0.5, None);
        assert!(bolted.bolt_validation.is_err());
        // Explicit longer bolts override the stock limit.
        let custom = sandwich_fit_report(&tall, &datums, None, 5.0, None, 0.5, Some(50.0));
        assert!(custom.bolt_validation.is_ok());
        // Empty stacks report no geometry with a bolt error.
        let empty = sandwich_fit_report(&[], &datums, None, 5.0, None, 0.5, None);
        assert!(empty.upper.is_none());
        assert!(empty.stack_top_z.is_none());
        assert!(empty.bolt_span.is_none());
        assert!(empty.bolt_validation.is_err());
        // Switch/keycap helpers match the keepout envelopes.
        assert_eq!(
            sandwich_switch_access_above_plate_mm(crate::model::MechanicalSwitchFamily::Mx),
            5.0
        );
        assert_eq!(
            sandwich_switch_access_above_plate_mm(crate::model::MechanicalSwitchFamily::ChocV1),
            3.5
        );
        assert_eq!(sandwich_keycap_clearance_above_plate_mm(true), 6.0);
        assert_eq!(sandwich_keycap_clearance_above_plate_mm(false), 12.0);
    }

    // P1.2: an already-adequate USB roof must not inflate the recommended
    // minimum. With an 8.0 mm top, a 6.0 mm USB top, a 1.5 mm roof and 0.5 mm
    // clearance (other constraints lower), the canonical minimum is 8.0 mm
    // (7.5 required + 0.5 clearance), matching Case. Repeated Fit is idempotent.
    #[test]
    fn sandwich_fit_report_uses_actual_usb_roof_and_repeated_fit_is_idempotent() {
        use crate::test_support::framed_sandwich_layers;
        let layers = framed_sandwich_layers();
        let mut config = rigid_configuration("board");
        config.architecture = EnclosureArchitecture::Sandwich {
            layers: layers.clone(),
        };
        let datums = EnclosureDatums::solve(DatumSolveInput::new(&config, -8.0));
        // Fitting USB (6.0 + 1.5 = 7.5 under the 8.0 top), low switch access
        // so USB dominates (unlike the switch-dominated fixture above).
        let report = sandwich_fit_report(&layers, &datums, Some((4.0, 6.0)), 0.0, None, 0.5, None);
        assert!(matches!(
            report.usb,
            Some(SandwichUsbResolution::FitsEnclosed { .. })
        ));
        assert_eq!(report.min_recommended_top_z, Some(8.0));
        let target = report.min_recommended_top_z.expect("recommended top");
        let fitted = sandwich_raise_top_to_fit(&layers, &datums, target).expect("raise");
        assert_eq!(
            fitted, layers,
            "already-adequate stack must not rise on Fit"
        );
        let again = sandwich_fit_report(&fitted, &datums, Some((4.0, 6.0)), 0.0, None, 0.5, None);
        assert_eq!(
            again.min_recommended_top_z,
            Some(8.0),
            "repeated Fit must be idempotent"
        );

        let fractional = sandwich_set_upper_thickness(&layers, 3.3).unwrap();
        let report_for = |layers: &[StackLayerSpec]| {
            sandwich_fit_report(layers, &datums, Some((4.0, 6.51)), 0.0, None, 0.5, None)
        };
        let target = report_for(&fractional).fit_target().unwrap();
        assert_eq!(target, 8.51);
        let fitted = sandwich_raise_top_to_fit(&fractional, &datums, target).unwrap();
        let after = report_for(&fitted);
        let upper = after.upper.as_ref().unwrap();
        assert_eq!(upper.thickness_mm, 3.3 + (8.51 - 8.3));
        assert_eq!(upper.top_z, 8.509999999999998);
        assert_eq!(after.fit_target(), None);
        let roof = sandwich_fit_report(&fitted, &datums, Some((4.0, 7.01)), 0.0, None, 0.0, None);
        assert_eq!(roof.fit_target(), Some(8.51));
    }

    // P1.2: pin nontrivial fractional Sandwich arithmetic exactly (assert_eq!,
    // not close) before consolidating Case to Core. Both elevation paths use
    // fixed operation order; any reassociation must fail here.
    #[test]
    fn sandwich_fractional_stack_pins_exact_elevation_arithmetic() {
        use crate::model::{StackLayerKind, StackLayerSpec};
        let layer = |id: &str, kind: StackLayerKind, thickness: f64| StackLayerSpec {
            id: id.into(),
            name: id.into(),
            kind,
            thickness,
            inset: None,
        };
        let layers = vec![
            layer("base", StackLayerKind::ClosedPlate, 2.2),
            layer("mid", StackLayerKind::OpenMidFrame, 1.1),
            layer("plate", StackLayerKind::SwitchPlate, 1.1),
            layer("bezel", StackLayerKind::OpenMidFrame, 2.2),
        ];
        let plate_bottom = 3.3;
        let bottom_z = -8.8;
        let elevations = sandwich_stack_elevations(&layers, bottom_z, plate_bottom);
        assert_eq!(elevations.len(), 5);
        // Accumulation order from the plate anchor (index 2).
        assert_eq!(elevations[2], plate_bottom);
        assert_eq!(elevations[3], plate_bottom + 1.1);
        assert_eq!(elevations[4], (plate_bottom + 1.1) + 2.2);
        assert_eq!(elevations[1], plate_bottom - 1.1);
        assert_eq!(elevations[0], (plate_bottom - 1.1) - 2.2);
        // The config-only wall top sums thicknesses before adding the origin.
        // Reassociation would change the saved datum by one ULP here.
        let anchored = sandwich_anchored_top_z(&layers, plate_bottom).unwrap();
        assert_eq!(anchored, plate_bottom + (1.1 + 2.2));
        assert_ne!(anchored, elevations[4]);
    }

    // Lane B B1/B2: moving mounts take the gasket envelope once; fixed mounts
    // (daughterboard bays) resolve zero so corridors never grow twice.
    #[test]
    fn port_vertical_travel_splits_moving_and_fixed_mounts() {
        let mut config = battery_config();
        let mut architecture = EnclosureArchitecture::plate_tab_gasket_default();
        if let EnclosureArchitecture::Gasket { compression, .. } = &mut architecture {
            compression.downward_travel_mm = 0.40;
            compression.upward_travel_mm = 0.25;
            compression.tolerance_mm = 0.10;
        }
        config.architecture = architecture;
        assert_eq!(port_vertical_travel(&config, false), (0.40, 0.25, 0.10));
        assert_eq!(port_vertical_travel(&config, true), (0.0, 0.0, 0.0));
        let rigid = battery_config();
        assert_eq!(port_vertical_travel(&rigid, false), (0.0, 0.0, 0.0));
        assert_eq!(port_vertical_travel(&rigid, true), (0.0, 0.0, 0.0));
    }
}
