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
/// twice. Lane A `ResolvedPartMount` carries the moving flag after merge; until
/// then board parts pass `false` and daughterboards pass `true`.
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
            let height: f64 = layers.iter().map(|layer| layer.thickness).sum();
            return self.plate_top.max(self.bottom_z + height);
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
