//! Under-controller battery placement (Wave 2 lane E).
//!
//! [`BatteryPlacement::UnderController`] tucks the cell into the free XY
//! corridor between a socketed MCU's rows instead of searching the open
//! underside. The corridor itself comes from Wave 1A
//! ([`under_mcu_corridor`](super::part_mount::under_mcu_corridor)); this module
//! owns everything Wave 2 adds on top:
//!
//! * identity (`part_id` names a placed part), controller kind, and same-board
//!   checks shared by edits and resolution,
//! * corridor fit: battery envelope inside the corridor XY, cell thickness plus
//!   lead clearance inside the standoff height, discrete pin squares and socket
//!   housings clearing the cell and its cable access envelope,
//! * legacy/unknown mounts without a corridor (legacy sockets carry no
//!   per-row hardware, so there is no corridor to check),
//! * above-PCB (top-face) corridors, which never deepen the bottom case,
//! * movement helpers that re-seat the cell when the controller moves,
//! * the solver seam: an owner-excluding obstacle view plus mapped
//!   [`BatteryBlockReason`] findings so the existing resolve/search pipeline
//!   blocks exactly the corridor failures (new reason variants stay a
//!   coordinator decision because downstream matches are exhaustive).
//!
//! Precise prose lives in [`UnderControllerDiagnostic`] (string-coded
//! `battery-under-controller-*` findings); solver findings reuse the existing
//! [`BatteryBlockReason`] variants so downstream exhaustive matches keep compiling.

use super::battery::{
    battery_edge_exits, effective_battery_envelope, effective_battery_keepout,
    mount_hits_battery_access, sloped_plane_for_battery,
};
use super::battery_fit::{
    BatteryBlockReason, BatteryFitContext, BatteryFitFinding, BatteryFitResult, BatteryObstacleHit,
    BatteryObstacleQuery, OwnerExcludingQuery, solve_battery_fit,
};
use super::keepouts::KeepoutKind;
use super::part_mount::{
    MountResolveError, ResolvedPartMount, UnderMcuCorridor, occupancy_volumes,
    resolve_part_mount_typed, under_mcu_corridor,
};
use super::types::definitions_index;
use crate::model::*;
use std::collections::HashMap;

/// Nominal air gap (mm) between the cell top and the MCU seating plane.
///
/// Covers solder fillets and pin-tip tolerances inside the standoff. A nominal
/// envelope, not a manufacturing tolerance; final verification needs a seated
/// hardware sample (see the plan's physical verification note).
pub const UNDER_CONTROLLER_LEAD_CLEARANCE_MM: f64 = 0.5;

/// Cable stub (mm) past the cell edge when seating an under-controller cell
/// without a stored exit offset. Matches the search default.
pub const UNDER_CONTROLLER_CABLE_STUB_MM: f64 = 2.0;

/// Candidate yaws tried (after the stored yaw) when seating an
/// under-controller cell.
pub const UNDER_CONTROLLER_SEAT_ANGLES_DEG: [f64; 4] = [0.0, 90.0, 180.0, -90.0];

/// Precise under-controller diagnostic: a string-coded finding plus targets.
///
/// `battery.rs` maps these into `resolver.issue` calls; the solver seam maps
/// the same failures onto [`BatteryBlockReason`] via
/// [`under_controller_solver_findings`].
#[derive(Clone, Debug, PartialEq)]
pub struct UnderControllerDiagnostic {
    /// Finding code without the `mechanical:` prefix (`resolver.issue` adds it).
    pub code: &'static str,
    pub severity: Severity,
    pub message: String,
    pub targets: Vec<String>,
}

impl UnderControllerDiagnostic {
    fn error(code: &'static str, message: String, targets: Vec<String>) -> Self {
        Self {
            code,
            severity: Severity::Error,
            message,
            targets,
        }
    }
}

/// Resolved identity of an under-controller battery target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UnderControllerTarget<'a> {
    pub part: &'a Part,
    pub definition: &'a PartDefinition,
    /// Board listing the part, when the part is board-owned (mirrored-half
    /// derived parts and generated companions resolve without one).
    pub board_id: Option<&'a str>,
}

/// Identity failure for an under-controller battery target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnderControllerIdentityError {
    EmptyPartId,
    MissingPart {
        part_id: String,
    },
    MissingDefinition {
        part_id: String,
    },
    NotController {
        part_id: String,
    },
    WrongBoard {
        part_id: String,
        part_board_id: String,
        battery_board_id: String,
    },
}

impl UnderControllerIdentityError {
    /// Stable finding code (without the `mechanical:` prefix) for resolution.
    pub fn code(&self) -> &'static str {
        match self {
            Self::EmptyPartId | Self::MissingPart { .. } => "battery-under-controller-missing-part",
            Self::MissingDefinition { .. } => "battery-under-controller-missing-part",
            Self::NotController { .. } => "battery-under-controller-not-controller",
            Self::WrongBoard { .. } => "battery-under-controller-wrong-board",
        }
    }

    /// Human-readable failure shared by edit errors and finding prose.
    pub fn message(&self) -> String {
        match self {
            Self::EmptyPartId => {
                "Under-controller battery placement must name a controller part id.".into()
            }
            Self::MissingPart { part_id } => {
                format!("Under-controller battery references missing part {part_id:?}.")
            }
            Self::MissingDefinition { part_id } => {
                format!(
                    "Under-controller battery references part {part_id:?} without a definition."
                )
            }
            Self::NotController { part_id } => {
                format!(
                    "Under-controller battery references part {part_id:?}, which is not a controller; socket corridors only exist under controller parts."
                )
            }
            Self::WrongBoard {
                part_id,
                part_board_id,
                battery_board_id,
            } => {
                format!(
                    "Under-controller battery on board {battery_board_id:?} references part {part_id:?} on board {part_board_id:?}; the cell and its controller must share a board."
                )
            }
        }
    }

    pub fn diagnostic(&self, part_id: &str) -> UnderControllerDiagnostic {
        UnderControllerDiagnostic::error(
            self.code(),
            self.message(),
            vec!["battery".into(), part_id.into()],
        )
    }
}

fn part_board_id<'a>(document: &'a ProjectDoc, part_id: &str) -> Option<&'a str> {
    document
        .boards
        .iter()
        .find(|board| board.part_ids.iter().any(|id| id == part_id))
        .map(|board| board.id.as_str())
}

/// Resolves the controller part an under-controller battery names.
///
/// Checks identity (non-empty, placed), definition presence, controller kind,
/// and same-board ownership. Parts listed on no board (mirrored-half derived
/// parts, generated companions) pass the board check; parts listed on a
/// different board fail.
pub fn resolve_under_controller_target<'a>(
    document: &'a ProjectDoc,
    battery_board_id: &str,
    part_id: &str,
) -> Result<UnderControllerTarget<'a>, UnderControllerIdentityError> {
    if part_id.trim().is_empty() {
        return Err(UnderControllerIdentityError::EmptyPartId);
    }
    let part = document
        .parts
        .iter()
        .find(|part| part.id == part_id)
        .ok_or_else(|| UnderControllerIdentityError::MissingPart {
            part_id: part_id.into(),
        })?;
    let definition = document
        .definitions
        .iter()
        .find(|definition| definition.id == part.definition_id)
        .ok_or_else(|| UnderControllerIdentityError::MissingDefinition {
            part_id: part_id.into(),
        })?;
    if definition.kind != PartKind::Controller {
        return Err(UnderControllerIdentityError::NotController {
            part_id: part_id.into(),
        });
    }
    let board_id = part_board_id(document, part_id);
    if let Some(board_id) = board_id
        && board_id != battery_board_id
    {
        return Err(UnderControllerIdentityError::WrongBoard {
            part_id: part_id.into(),
            part_board_id: board_id.into(),
            battery_board_id: battery_board_id.into(),
        });
    }
    Ok(UnderControllerTarget {
        part,
        definition,
        board_id,
    })
}

/// Why a resolved mount offers no under-MCU corridor.
#[derive(Clone, Debug, PartialEq)]
pub enum NoCorridorReason {
    /// Legacy socket kinds carry no per-row hardware by design.
    LegacySocket { socket: SocketKind },
    /// Paired assembly at zero standoff (custom seating datum of 0).
    NoStandoff,
    /// Fewer than two populated contact groups.
    SingleGroup { populated_groups: usize },
    /// Rows exist but share no ≥2 mm free span, or the standoff is consumed.
    NoRowOverlap { populated_groups: usize },
}

/// Mount plus corridor classification for an under-controller battery.
///
/// Both the hardware and the corridor use the evaluated board pose.
#[derive(Clone, Debug)]
pub struct UnderControllerMount {
    pub mount: Option<ResolvedPartMount>,
    pub corridor: Option<UnderMcuCorridor>,
    pub mount_error: Option<MountResolveError>,
    pub no_corridor: Option<NoCorridorReason>,
}

impl UnderControllerMount {
    pub fn ready(&self) -> Option<(&ResolvedPartMount, &UnderMcuCorridor)> {
        self.mount.as_ref().zip(self.corridor.as_ref())
    }

    pub fn is_ready(&self) -> bool {
        self.ready().is_some()
    }
}

/// Batch-resolves every controller owned by `board_id` (or unowned companions)
/// using one borrowed definition index.
/// Controllers owned by other boards are excluded so live fit never accepts a
/// cross-board corridor.
pub fn resolve_board_under_controller_mounts(
    document: &ProjectDoc,
    board_id: &str,
    pcb_thickness_mm: f64,
) -> std::collections::BTreeMap<String, UnderControllerMount> {
    let definitions = definitions_index(document);
    let mut mounts = std::collections::BTreeMap::new();
    for part in &document.parts {
        let Some(&definition) = definitions.get(part.definition_id.as_str()) else {
            continue;
        };
        if part.id.trim().is_empty()
            || definition.kind != PartKind::Controller
            || part_board_id(document, &part.id).is_some_and(|owner| owner != board_id)
        {
            continue;
        }
        mounts.entry(part.id.clone()).or_insert_with(|| {
            resolve_under_controller_mount_with(
                document,
                board_id,
                crate::matrix::layout::evaluated_part(document, part).as_ref(),
                definition,
                &definitions,
                pcb_thickness_mm,
            )
        });
    }
    mounts
}

/// Typed target-to-mount resolver combining identity/board validation and
/// mount/corridor resolution.
pub fn resolve_under_controller_target_mount(
    document: &ProjectDoc,
    board_id: &str,
    part_id: &str,
    pcb_thickness_mm: f64,
) -> Result<UnderControllerMount, UnderControllerIdentityError> {
    let target = resolve_under_controller_target(document, board_id, part_id)?;
    Ok(resolve_under_controller_mount(
        document,
        board_id,
        target.part,
        target.definition,
        pcb_thickness_mm,
    ))
}

/// Resolves the mount and classifies the corridor for one controller part.
///
/// Never fails outright: mount errors and missing corridors are data (with
/// precise diagnostics downstream), not panics.
pub fn resolve_under_controller_mount(
    document: &ProjectDoc,
    board_id: &str,
    part: &Part,
    definition: &PartDefinition,
    pcb_thickness_mm: f64,
) -> UnderControllerMount {
    let definitions = definitions_index(document);
    let evaluated = crate::matrix::layout::evaluated_part(document, part);
    resolve_under_controller_mount_with(
        document,
        board_id,
        evaluated.as_ref(),
        definition,
        &definitions,
        pcb_thickness_mm,
    )
}

fn resolve_under_controller_mount_with(
    document: &ProjectDoc,
    board_id: &str,
    part: &Part,
    definition: &PartDefinition,
    definitions: &HashMap<&str, &PartDefinition>,
    pcb_thickness_mm: f64,
) -> UnderControllerMount {
    let mount = match resolve_part_mount_typed(
        document,
        board_id,
        part,
        definition,
        definitions,
        pcb_thickness_mm,
    ) {
        Ok(mount) => mount,
        Err(error) => {
            return UnderControllerMount {
                mount: None,
                corridor: None,
                mount_error: Some(error),
                no_corridor: None,
            };
        }
    };
    if let Some(corridor) = under_mcu_corridor(&mount, part) {
        return UnderControllerMount {
            mount: Some(mount),
            corridor: Some(corridor),
            mount_error: None,
            no_corridor: None,
        };
    }
    let populated_groups = mount
        .groups()
        .iter()
        .filter(|group| !group.positions_footprint.is_empty())
        .count();
    let no_corridor = if !mount.has_hardware() {
        match mount.socket() {
            socket @ (SocketKind::Direct | SocketKind::Custom { .. }) => {
                NoCorridorReason::LegacySocket { socket }
            }
            SocketKind::Assembly { .. } => NoCorridorReason::NoStandoff,
        }
    } else if populated_groups < 2 {
        NoCorridorReason::SingleGroup { populated_groups }
    } else {
        NoCorridorReason::NoRowOverlap { populated_groups }
    };
    UnderControllerMount {
        mount: Some(mount),
        corridor: None,
        mount_error: None,
        no_corridor: Some(no_corridor),
    }
}

/// Expected Z band of an under-controller cell: anchored at the supporting
/// PCB face and extending toward the MCU seating plane by the cell thickness.
pub fn under_controller_expected_band(
    mount: &ResolvedPartMount,
    battery: &MechanicalBattery,
) -> (f64, f64) {
    let support = mount.support_face_z();
    if mount.mounting_face() == super::keepouts::Band::PcbTop {
        (support, support + battery.size.z)
    } else {
        (support - battery.size.z, support)
    }
}

/// Usable corridor height (mm) after process clearance and lead clearance.
pub fn under_controller_usable_height_mm(corridor: &UnderMcuCorridor, clearance_mm: f64) -> f64 {
    corridor.height_mm - clearance_mm.max(0.0) - UNDER_CONTROLLER_LEAD_CLEARANCE_MM
}

/// Signed XY web (mm) from the battery envelope to the corridor walls:
/// positive inside, negative outside. Feasible seats maximize it.
pub fn under_controller_corridor_web_mm(envelope: &[Vec2], corridor: &UnderMcuCorridor) -> f64 {
    envelope
        .iter()
        .map(|point| {
            let distance = crate::geometry2d::point_ring_distance(*point, &corridor.polygon_board);
            if boardstudio_contracts::polygon_contains(&corridor.polygon_board, *point) {
                distance
            } else {
                -distance
            }
        })
        .reduce(f64::min)
        .unwrap_or(f64::NEG_INFINITY)
}

/// Drift (mm) of the cell center from the corridor: `0.0` inside, the
/// ring distance outside. Nonzero drift after a controller move means the
/// stored pose is stale; [`recenter_battery_in_corridor`] re-seats it.
pub fn under_controller_drift_mm(battery: &MechanicalBattery, corridor: &UnderMcuCorridor) -> f64 {
    if boardstudio_contracts::polygon_contains(&corridor.polygon_board, battery.at) {
        0.0
    } else {
        crate::geometry2d::point_ring_distance(battery.at, &corridor.polygon_board)
    }
}

/// Shifts the cell (and rigidly its cable exit) so its center lands on the
/// corridor center, keeping yaw, size, flags, and placement.
pub fn recenter_battery_in_corridor(
    battery: &MechanicalBattery,
    corridor: &UnderMcuCorridor,
) -> MechanicalBattery {
    let (lo, hi) = crate::geometry2d::points_bounds(&corridor.polygon_board);
    let center = Vec2 {
        x: (lo.x + hi.x) / 2.0,
        y: (lo.y + hi.y) / 2.0,
    };
    let mut seated = battery.clone();
    seated.cable_exit.x += center.x - battery.at.x;
    seated.cable_exit.y += center.y - battery.at.y;
    seated.at = center;
    seated
}

/// Full corridor fit result: precise diagnostics plus solver-mapped findings.
#[derive(Clone, Debug, PartialEq)]
pub struct UnderControllerCheck {
    pub expected_band: (f64, f64),
    pub envelope: Vec<Vec2>,
    pub access: Vec<Vec2>,
    pub corridor_web_mm: f64,
    pub usable_height_mm: f64,
    pub diagnostics: Vec<UnderControllerDiagnostic>,
    pub solver_findings: Vec<BatteryFitFinding>,
}

impl UnderControllerCheck {
    pub fn is_feasible(&self) -> bool {
        self.diagnostics
            .iter()
            .all(|diagnostic| diagnostic.severity != Severity::Error)
    }
}

/// Checks one cell against a ready corridor: XY containment (with process
/// clearance), thickness plus lead clearance, discrete pin squares, cable
/// access across socket housings, and the above-PCB face rule.
///
/// `mount`/`corridor` must come from [`resolve_under_controller_mount`]
/// (`is_ready()`); identity failures use
/// [`UnderControllerIdentityError::diagnostic`] and corridor-existence
/// failures use [`mount_diagnostic`] instead.
pub fn check_under_controller_fit(
    battery: &MechanicalBattery,
    mount: &ResolvedPartMount,
    corridor: &UnderMcuCorridor,
    config: &MechanicalConfiguration,
) -> UnderControllerCheck {
    let clearance = config.clearance.max(0.0);
    let sloped = sloped_plane_for_battery(config, battery);
    let envelope = effective_battery_envelope(battery, sloped.as_ref(), clearance);
    let access = effective_battery_keepout(battery, sloped.as_ref(), clearance);
    let corridor_web_mm = under_controller_corridor_web_mm(&envelope, corridor);
    let usable_height_mm = under_controller_usable_height_mm(corridor, clearance);
    let expected_band = under_controller_expected_band(mount, battery);
    let part_id = mount.part_id();
    let mut diagnostics = Vec::new();
    let mut solver_findings = Vec::new();
    let mut push_block = |code: &'static str, suffix: &str, message: String| {
        diagnostics.push(UnderControllerDiagnostic::error(
            code,
            message,
            vec!["battery".into(), part_id.into()],
        ));
        solver_findings.push(
            BatteryBlockReason::ObstacleIntersection(BatteryObstacleHit {
                owner_id: format!("{part_id}:{suffix}"),
                kind: KeepoutKind::ModuleVolume,
                z_range: corridor.z_range,
            })
            .into(),
        );
    };

    // Above-PCB (top-face) corridors never deepen the bottom case: the cell
    // needs room above the PCB, which the underside solver cannot create.
    if mount.mounting_face() == super::keepouts::Band::PcbTop {
        push_block(
            "battery-under-controller-above-pcb",
            "above-pcb",
            format!(
                "Controller {part_id:?} mounts on the PCB top, so its socket corridor sits above the PCB; mount the controller on the underside or place the battery manually instead of deepening the bottom case."
            ),
        );
    }

    if corridor_web_mm < -1e-6 {
        let drift_mm = under_controller_drift_mm(battery, corridor);
        push_block(
            "battery-under-controller-corridor",
            "corridor",
            format!(
                "Battery envelope breaks the socket corridor under controller {part_id:?} by {:.2} mm (center drift {:.2} mm); move the cell into the corridor or Auto-place to re-seat it.",
                -corridor_web_mm, drift_mm,
            ),
        );
    }

    if battery.size.z > usable_height_mm + 1e-6 {
        push_block(
            "battery-under-controller-height",
            "seating",
            format!(
                "Battery is {:.2} mm thick but the socket corridor under controller {part_id:?} offers {:.2} mm after {:.2} mm clearance and {:.2} mm lead clearance; use a thinner cell or a taller socket.",
                battery.size.z,
                usable_height_mm.max(0.0),
                clearance,
                UNDER_CONTROLLER_LEAD_CLEARANCE_MM,
            ),
        );
    }

    // Discrete mating-pin squares intrude the corridor XY at row ends and
    // split gaps; the cell must clear each by the process clearance.
    let pin_half = super::part_mount::PIN_BODY_MM / 2.0 + clearance;
    let pin_hit = mount
        .groups()
        .iter()
        .flat_map(|group| group.positions_board.iter())
        .any(|at| {
            let square = [
                Vec2 {
                    x: at.x - pin_half,
                    y: at.y - pin_half,
                },
                Vec2 {
                    x: at.x + pin_half,
                    y: at.y - pin_half,
                },
                Vec2 {
                    x: at.x + pin_half,
                    y: at.y + pin_half,
                },
                Vec2 {
                    x: at.x - pin_half,
                    y: at.y + pin_half,
                },
            ];
            crate::geometry2d::overlaps(&envelope, &square)
        });
    if pin_hit {
        push_block(
            "battery-under-controller-lead-clearance",
            "pins",
            format!(
                "Battery envelope reaches a socket pin under controller {part_id:?}; keep {:.2} mm clearance around each pin or narrow the cell.",
                pin_half,
            ),
        );
    }

    // The cable access envelope must leave the corridor through its open ends
    // without crossing a socket housing strip.
    let housing_hit = mount.groups().iter().any(|group| {
        group
            .housing_board
            .iter()
            .any(|housing| crate::geometry2d::overlaps(&access, housing))
    });
    if housing_hit {
        push_block(
            "battery-under-controller-cable",
            "housing",
            format!(
                "Battery cable access crosses a socket housing under controller {part_id:?}; route the cable exit through the corridor open ends."
            ),
        );
    }

    UnderControllerCheck {
        expected_band,
        envelope,
        access,
        corridor_web_mm,
        usable_height_mm,
        diagnostics,
        solver_findings,
    }
}

/// Stable user-facing label for a socket kind (never `Debug` prose).
pub fn socket_kind_label(socket: SocketKind) -> &'static str {
    match socket {
        SocketKind::Direct => "direct-solder",
        SocketKind::Custom { .. } => "custom-height",
        SocketKind::Assembly { .. } => "paired assembly",
    }
}

/// Precise diagnostic for a mount that resolved without a usable corridor
/// (legacy socket or unknown layout geometry).
pub fn mount_diagnostic(
    part_id: &str,
    mount_error: Option<&MountResolveError>,
    no_corridor: Option<&NoCorridorReason>,
) -> Option<UnderControllerDiagnostic> {
    let (code, message) = if let Some(error) = mount_error {
        let hint = if error.is_socket_layout() {
            "fix the socket layout or pick a paired socket assembly"
        } else {
            "fix the socket or stacking data"
        };
        (
            "battery-under-controller-mount",
            format!(
                "Controller {part_id:?} mount failed to resolve ({}); {hint} or place the battery manually.",
                error.message(),
            ),
        )
    } else {
        match no_corridor? {
            NoCorridorReason::LegacySocket { socket } => (
                "battery-under-controller-legacy-socket",
                format!(
                    "Controller {part_id:?} uses a legacy {} socket with no per-row hardware, so there is no socket corridor to check; switch to a paired socket assembly or set placement to Manual.",
                    socket_kind_label(*socket),
                ),
            ),
            NoCorridorReason::NoStandoff => (
                "battery-under-controller-no-corridor",
                format!(
                    "Controller {part_id:?} socket seats at 0 mm with no room under the MCU; use a positive seating datum or place the battery manually."
                ),
            ),
            NoCorridorReason::SingleGroup { populated_groups } => (
                "battery-under-controller-no-corridor",
                format!(
                    "Controller {part_id:?} socket layout has {populated_groups} populated contact group(s); UnderController needs two rows with a free corridor between them."
                ),
            ),
            NoCorridorReason::NoRowOverlap { populated_groups } => (
                "battery-under-controller-no-corridor",
                format!(
                    "Controller {part_id:?} socket rows share no free span at least 2 mm wide ({populated_groups} populated groups); widen the row spacing or place the battery manually."
                ),
            ),
        }
    };
    Some(UnderControllerDiagnostic::error(
        code,
        message,
        vec!["battery".into(), part_id.into()],
    ))
}

/// Solver-mapped finding for identity and corridor-existence failures.
///
/// Corridor fit failures map inside [`check_under_controller_fit`]; this
/// covers everything before a ready corridor exists. An unknown obstacle (not
/// an intersection): the solver cannot characterize the controller space.
pub fn under_controller_unready_findings(part_id: &str) -> Vec<BatteryFitFinding> {
    vec![
        BatteryBlockReason::UnknownObstacle {
            owner_id: part_id.into(),
            kind: KeepoutKind::ModuleVolume,
            reason: UnknownObstacleReason::MissingGeometry,
        }
        .into(),
    ]
}

/// Solves one under-controller cell against a resolved mount.
///
/// Ready corridors solve against the obstacle query minus the controller's
/// own mount occupancy (housings, pins, tails, controller envelope) plus
/// mapped corridor findings; unready mounts solve plainly (the stored pose as
/// free placement) plus one unknown-obstacle finding so search treats the
/// cell as blocked while resolution reports the precise cause.
pub fn solve_under_controller_fit(
    ctx: &BatteryFitContext<'_>,
    cell: &MechanicalBattery,
    query: &(impl BatteryObstacleQuery + ?Sized),
    part_id: &str,
    resolved: Option<&UnderControllerMount>,
) -> BatteryFitResult {
    if let Some((mount, corridor)) = resolved.and_then(UnderControllerMount::ready) {
        let filtered = OwnerExcludingQuery {
            query,
            owner_id: mount.part_id(),
        };
        let mut fit = solve_battery_fit(ctx, Some(cell), &filtered);
        let check = check_under_controller_fit(cell, mount, corridor, ctx.config);
        fit.findings.extend(check.solver_findings);
        if let Some((_, points, band)) =
            super::battery_fit::recessed_pocket_for_fit(ctx.config, ctx.outer_contours, cell, &fit)
            && let Some(volume_id) = pocket_hits_mount_hardware(&points, band, mount)
        {
            fit.findings.push(
                BatteryBlockReason::PocketHardware {
                    part_id: part_id.to_owned(),
                    volume_id,
                }
                .into(),
            );
        }
        fit
    } else {
        let mut fit = solve_battery_fit(ctx, Some(cell), query);
        // The plain solve already blames `part_id` when its own keepout is
        // unknown; the unready finding stays the single owner for that owner.
        fit.findings.retain(|finding| {
            !matches!(
                &finding.reason,
                BatteryBlockReason::UnknownObstacle { owner_id, .. } if owner_id == part_id
            )
        });
        fit.findings
            .extend(under_controller_unready_findings(part_id));
        fit
    }
}

/// Identity errors are reported by resolve_battery_space before this pass.
/// Solves a placed battery using pre-resolved under-controller mount data when
/// available, keeping initial and final geometry solves separate without
/// re-resolving unchanged controller data.
pub fn solve_placed_battery_fit(
    ctx: &BatteryFitContext<'_>,
    battery: Option<&MechanicalBattery>,
    query: &(impl BatteryObstacleQuery + ?Sized),
    resolved_mount: Option<&UnderControllerMount>,
) -> BatteryFitResult {
    if let Some(cell) = battery
        && let BatteryPlacement::UnderController { part_id } = &cell.placement
        && let Some(resolved) = resolved_mount
    {
        return solve_under_controller_fit(ctx, cell, query, part_id, Some(resolved));
    }
    solve_battery_fit(ctx, battery, query)
}

/// Off-center grid positions within a socket corridor, center first then
/// nearest neighbors: the 3×3 grid at `step` clipped to the corridor
/// polygon, sorted by distance to the corridor center. Deterministic.
fn off_center_corridor_positions(corridor: &UnderMcuCorridor, center: Vec2) -> Vec<Vec2> {
    let (lo, hi) = crate::geometry2d::points_bounds(&corridor.polygon_board);
    let step = ((hi.x - lo.x).min(hi.y - lo.y) / 4.0).clamp(1.0, 4.0);
    if !step.is_finite() || step <= 0.0 {
        return vec![center];
    }
    let mut positions = vec![center];
    for dy in [-1.0, 0.0, 1.0] {
        for dx in [-1.0, 0.0, 1.0] {
            if dx == 0.0 && dy == 0.0 {
                continue;
            }
            let at = Vec2 {
                x: center.x + dx * step,
                y: center.y + dy * step,
            };
            if boardstudio_contracts::polygon_contains(&corridor.polygon_board, at) {
                positions.push(at);
            }
        }
    }
    positions.sort_by(|a, b| {
        let da = (a.x - center.x).hypot(a.y - center.y);
        let db = (b.x - center.x).hypot(b.y - center.y);
        da.total_cmp(&db)
            .then(a.x.total_cmp(&b.x))
            .then(a.y.total_cmp(&b.y))
    });
    positions.dedup_by(|a, b| (a.x - b.x).abs() <= 1e-6 && (a.y - b.y).abs() <= 1e-6);
    positions
}

/// Seats one under-controller cell template at the corridor center, keeping
/// the stored yaw when it fits and trying axis alternatives otherwise.
///
/// Each position (center first, then the off-center grid fallback) tries each
/// yaw with the four edge cable exits in placement order; the first candidate
/// clearing corridor XY, height, pins, cable housings, board containment, and
/// mounts wins. Returns the blocking diagnostic when nothing fits, so
/// Auto-place can explain instead of mis-seating.
#[allow(clippy::too_many_arguments)]
pub fn auto_seat_under_controller(
    battery: &MechanicalBattery,
    mount: &ResolvedPartMount,
    corridor: &UnderMcuCorridor,
    config: &MechanicalConfiguration,
    board_contours: &[Contour],
    mounts: &[Mount],
    closure_mounts: &[Mount],
) -> Result<MechanicalBattery, UnderControllerDiagnostic> {
    let centered = recenter_battery_in_corridor(battery, corridor);
    let positions = off_center_corridor_positions(corridor, centered.at);
    let mut angles = vec![normalize_battery_angle_deg(battery.angle_deg)];
    for fallback in UNDER_CONTROLLER_SEAT_ANGLES_DEG {
        if !angles
            .iter()
            .any(|existing| (existing - fallback).abs() <= 1e-6)
        {
            angles.push(fallback);
        }
    }
    let mut blocked: Option<UnderControllerDiagnostic> = None;
    for at in &positions {
        for angle_deg in &angles {
            let angle_deg = *angle_deg;
            let exits = battery_edge_exits(
                *at,
                Vec2 {
                    x: battery.size.x,
                    y: battery.size.y,
                },
                angle_deg,
                UNDER_CONTROLLER_CABLE_STUB_MM,
            );
            for cable_exit in exits {
                let mut candidate = centered.clone();
                candidate.at = *at;
                candidate.angle_deg = angle_deg;
                candidate.cable_exit = cable_exit;
                let check = check_under_controller_fit(&candidate, mount, corridor, config);
                if let Some(first) = check.diagnostics.iter().find(|diagnostic| {
                    diagnostic.severity == Severity::Error
                        && diagnostic.code != "battery-under-controller-above-pcb"
                }) {
                    // Above-PCB is reported once below; any other corridor
                    // failure blocks this pose.
                    blocked.get_or_insert_with(|| first.clone());
                    continue;
                }
                if !crate::geometry2d::polygon_within_contours(&check.access, board_contours) {
                    blocked.get_or_insert_with(|| {
                        UnderControllerDiagnostic::error(
                            "battery-under-controller-corridor",
                            format!(
                                "Seated battery cable access under controller {:?} crosses the board outline; move the controller inward or narrow the cell.",
                                mount.part_id(),
                            ),
                            vec!["battery".into(), mount.part_id().into()],
                        )
                    });
                    continue;
                }
                if mounts
                    .iter()
                    .chain(closure_mounts.iter())
                    .any(|mount| mount_hits_battery_access(&check.access, mount))
                {
                    blocked.get_or_insert_with(|| {
                        UnderControllerDiagnostic::error(
                            "battery-under-controller-corridor",
                            format!(
                                "Seated battery under controller {:?} overlaps a mount; move the mount or the controller.",
                                mount.part_id(),
                            ),
                            vec!["battery".into(), mount.part_id().into()],
                        )
                    });
                    continue;
                }
                return Ok(candidate);
            }
        }
    }
    // Top-face corridors never seat: report the face rule, not a yaw failure.
    if mount.mounting_face() == super::keepouts::Band::PcbTop {
        let check = check_under_controller_fit(&centered, mount, corridor, config);
        if let Some(above) = check
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "battery-under-controller-above-pcb")
        {
            return Err(above.clone());
        }
    }
    Err(blocked.unwrap_or_else(|| UnderControllerDiagnostic::error(
        "battery-under-controller-corridor",
        format!(
            "No yaw and cable exit seats the battery in the socket corridor under controller {:?}.",
            mount.part_id(),
        ),
        vec!["battery".into(), mount.part_id().into()],
    )))
}

/// Socket-hardware volume id when a recessed pocket ring breaks into socket
/// hardware (housings, carriers, pins, tails) across a shared Z band.
///
/// Pockets live below the floor while hardware spans the standoff, so hits
/// only happen through cable-side ring expansion; returns `None` for legacy
/// mounts without occupancy.
pub fn pocket_hits_mount_hardware(
    pocket_points: &[Vec2],
    pocket_z_band: (f64, f64),
    mount: &ResolvedPartMount,
) -> Option<String> {
    occupancy_volumes(mount)
        .iter()
        .find(|volume| {
            let band = (volume.opening.z, volume.opening.z + volume.opening.height);
            band.0 < pocket_z_band.1 - 1e-6
                && band.1 > pocket_z_band.0 + 1e-6
                && crate::geometry2d::overlaps(pocket_points, &volume.opening.points)
        })
        .map(|volume| volume.id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mechanical::keepouts::KeepoutMap;
    use crate::test_support::{
        assert_close, battery_fit_context, board, definition, part_at, profile, rectangle,
        rigid_configuration, switch_document,
    };

    const MILL_MAX_315: SocketKind = SocketKind::Assembly {
        pcb: PcbSocketPreset::MillMax315,
        mcu_pin: McuPinPreset::MachinedRoundPin,
    };

    fn row_group(id: &str, x: f64, y0: f64, count: u32) -> SocketContactGroup {
        SocketContactGroup {
            id: id.into(),
            pad_ids: Vec::new(),
            positions: (0..count)
                .map(|row| Vec2 {
                    x,
                    y: y0 + f64::from(row) * 2.54,
                })
                .collect(),
            pitch_mm: 2.54,
            orientation_deg: 90.0,
            spacing_mm: None,
            populated_count: count,
            construction: SocketConstruction::Strip,
            requirement: SocketRequirement::Required,
        }
    }

    fn controller_definition(id: &str, groups: Vec<SocketContactGroup>) -> PartDefinition {
        let mut definition = definition(id, "controller", None);
        let mut profile = profile(id);
        profile.socket_layout = Some(SocketLayout { groups });
        definition.mechanical_profile = Some(profile);
        definition
    }

    fn two_row_controller() -> ProjectDoc {
        let (definition, part) = crate::test_support::two_row_controller(
            20.0,
            30.0,
            PcbSocketPreset::MillMax315,
            McuPinPreset::MachinedRoundPin,
        );
        switch_document(vec![part], vec![definition])
    }

    fn ready_mount(document: &ProjectDoc) -> (ResolvedPartMount, UnderMcuCorridor) {
        let resolved = resolve_under_controller_mount(
            document,
            "board",
            &document.parts[0],
            &document.definitions[0],
            1.6,
        );
        assert!(resolved.is_ready(), "{:?}", resolved.no_corridor);
        (
            resolved.mount.expect("ready mount"),
            resolved.corridor.expect("ready corridor"),
        )
    }

    fn corridor_cell() -> MechanicalBattery {
        // 12 mm wide tucks into the 12.7 mm corridor; 1.0 mm thick clears the
        // 2.41 mm standoff after clearance and lead gap.
        MechanicalBattery {
            cable_width: Some(2.0),
            size: Vec3 {
                x: 12.0,
                y: 20.0,
                z: 1.0,
            },
            at: Vec2 { x: 20.0, y: 31.27 },
            cable_exit: Vec2 { x: 20.0, y: 43.27 },
            angle_deg: 0.0,
            recess_in_wedge: false,
            follow_underside: false,
            recess_in_floor: false,
            preset: None,
            placement: BatteryPlacement::UnderController {
                part_id: "mcu".into(),
            },
        }
    }

    fn codes(diagnostics: &[UnderControllerDiagnostic]) -> Vec<&str> {
        diagnostics.iter().map(|d| d.code).collect()
    }

    #[test]
    fn identity_accepts_board_controllers_and_rejects_everything_else() {
        let document = two_row_controller();
        let target = resolve_under_controller_target(&document, "board", "mcu").unwrap();
        assert_eq!(target.part.id, "mcu");
        assert_eq!(target.board_id, Some("board"));

        for (part_id, code) in [
            ("  ", "battery-under-controller-missing-part"),
            ("ghost", "battery-under-controller-missing-part"),
        ] {
            let error = resolve_under_controller_target(&document, "board", part_id).unwrap_err();
            assert_eq!(error.code(), code);
            assert_eq!(
                error.diagnostic(part_id).targets,
                ["battery".to_owned(), part_id.to_owned()]
            );
        }
        // A switch part is placed but not a controller.
        let mut switched = document.clone();
        switched.definitions[0].kind = PartKind::Switch;
        let error = resolve_under_controller_target(&switched, "board", "mcu").unwrap_err();
        assert_eq!(
            error,
            UnderControllerIdentityError::NotController {
                part_id: "mcu".into(),
            }
        );
        assert_eq!(error.code(), "battery-under-controller-not-controller");
        // A controller owned by another board fails same-board ownership.
        let mut split = document.clone();
        split.boards = vec![
            board("board", vec![], 1.6),
            board("other", vec!["mcu".into()], 1.6),
        ];
        let error = resolve_under_controller_target(&split, "board", "mcu").unwrap_err();
        assert_eq!(error.code(), "battery-under-controller-wrong-board");
        assert!(error.message().contains("other"));
        // Generated companions listed on no board pass the board check.
        let mut unowned = document.clone();
        unowned.boards = vec![board("board", vec![], 1.6)];
        assert!(resolve_under_controller_target(&unowned, "board", "mcu").is_ok());
        // A part without a definition fails before kind checks.
        let mut nodef = document.clone();
        nodef.definitions.clear();
        assert!(matches!(
            resolve_under_controller_target(&nodef, "board", "mcu").unwrap_err(),
            UnderControllerIdentityError::MissingDefinition { .. }
        ));
    }

    #[test]
    fn bottom_mount_resolves_a_below_pcb_corridor_with_exact_bands() {
        let document = two_row_controller();
        let (mount, corridor) = ready_mount(&document);
        assert_close(mount.standoff_mm(), 2.41);
        assert_close(mount.seating_plane_z(), -1.6 - 2.41);
        assert_close(corridor.z_range.0, -1.6 - 2.41);
        assert_close(corridor.z_range.1, -1.6);
        assert_close(corridor.height_mm, 2.41);
        // Back-side X mirror keeps the symmetric corridor centered on 20.0.
        let (lo, hi) = crate::geometry2d::points_bounds(&corridor.polygon_board);
        assert_close(lo.x, 20.0 - 6.35);
        assert_close(hi.x, 20.0 + 6.35);
        assert_close(lo.y, 30.0 - 12.7);
        assert_close(hi.y, 30.0 + 15.24);
        // Horizontal rows use the fallback axis. Reversing the groups must
        // still give the same counterclockwise footprint after transposition.
        let mut horizontal = document.clone();
        horizontal.parts[0].pose.rotation = 37.0;
        let profile = horizontal.definitions[0]
            .mechanical_profile
            .as_mut()
            .unwrap();
        let groups = &mut profile.socket_layout.as_mut().unwrap().groups;
        groups.reverse();
        for group in groups {
            group.orientation_deg = 0.0;
            for p in &mut group.positions {
                std::mem::swap(&mut p.x, &mut p.y);
            }
        }
        let (_, rotated) = ready_mount(&horizontal);
        let points = &corridor.polygon_footprint;
        let transposed = [0, 3, 2, 1].map(|i| Vec2 {
            x: points[i].y,
            y: points[i].x,
        });
        assert_eq!(rotated.polygon_footprint, transposed);
        assert_eq!(
            rotated
                .polygon_board
                .iter()
                .map(|p| (p.x.to_bits(), p.y.to_bits()))
                .collect::<Vec<_>>(),
            [
                (0x4040_fb6a_c96b_f2f2, 0x4040_492d_f795_4b55),
                (0x4027_4cf6_c5bb_1c5d, 0x402f_8395_f86c_3eb4),
                (0x4010_0771_a32e_19fa, 0x4039_e651_1205_0166),
                (0x403a_5236_98c5_de34, 0x4045_5b71_027c_bc5b),
            ]
        );
        // The cell band anchors at the supporting PCB face toward seating.
        let band = under_controller_expected_band(&mount, &corridor_cell());
        assert_close(band.0, -2.6);
        assert_close(band.1, -1.6);
        assert_close(
            under_controller_usable_height_mm(&corridor, 0.3),
            2.41 - 0.3 - UNDER_CONTROLLER_LEAD_CLEARANCE_MM,
        );
    }

    #[test]
    fn legacy_sockets_classify_without_a_corridor() {
        for socket in [
            SocketKind::Direct,
            SocketKind::Custom { height_mm: 2.5 },
            SocketKind::Custom { height_mm: 5.0 },
            SocketKind::Custom { height_mm: 3.5 },
        ] {
            let mut document = two_row_controller();
            document.parts[0].set_socket_kind(Some(socket));
            let resolved = resolve_under_controller_mount(
                &document,
                "board",
                &document.parts[0],
                &document.definitions[0],
                1.6,
            );
            assert!(!resolved.is_ready());
            assert!(matches!(
                resolved.no_corridor,
                Some(NoCorridorReason::LegacySocket { .. })
            ));
            let diagnostic = mount_diagnostic(
                "mcu",
                resolved.mount_error.as_ref(),
                resolved.no_corridor.as_ref(),
            )
            .unwrap();
            assert_eq!(diagnostic.code, "battery-under-controller-legacy-socket");
            assert_eq!(diagnostic.targets, ["battery".to_owned(), "mcu".to_owned()]);
            assert_eq!(
                under_controller_unready_findings("mcu").len(),
                1,
                "{socket:?} blocks the solver",
            );
        }
    }

    #[test]
    fn unknown_layouts_report_group_geometry_instead_of_a_corridor() {
        // A single populated row cannot form a corridor.
        let single = controller_definition("mcu", vec![row_group("left", -7.62, -12.7, 12)]);
        let mut part = part_at("mcu", "mcu", 20.0, 30.0);
        part.side = Side::Back;
        part.set_socket_kind(Some(MILL_MAX_315));
        let document = switch_document(vec![part], vec![single]);
        let resolved = resolve_under_controller_mount(
            &document,
            "board",
            &document.parts[0],
            &document.definitions[0],
            1.6,
        );
        assert!(matches!(
            resolved.no_corridor,
            Some(NoCorridorReason::SingleGroup {
                populated_groups: 1
            })
        ));
        // Coincident rows share no free span.
        let stacked = controller_definition(
            "mcu",
            vec![
                row_group("left", 0.0, -12.7, 12),
                row_group("right", 0.0, -12.7, 12),
            ],
        );
        let mut part = part_at("mcu", "mcu", 20.0, 30.0);
        part.side = Side::Back;
        part.set_socket_kind(Some(MILL_MAX_315));
        let document = switch_document(vec![part], vec![stacked]);
        let resolved = resolve_under_controller_mount(
            &document,
            "board",
            &document.parts[0],
            &document.definitions[0],
            1.6,
        );
        assert!(matches!(
            resolved.no_corridor,
            Some(NoCorridorReason::NoRowOverlap {
                populated_groups: 2
            })
        ));
        let diagnostic = mount_diagnostic(
            "mcu",
            resolved.mount_error.as_ref(),
            resolved.no_corridor.as_ref(),
        )
        .unwrap();
        assert_eq!(diagnostic.code, "battery-under-controller-no-corridor");
    }

    #[test]
    fn seated_thin_cell_passes_and_reports_positive_web() {
        let document = two_row_controller();
        let (mount, corridor) = ready_mount(&document);
        let config = rigid_configuration("board");
        let cell = corridor_cell();
        let check = check_under_controller_fit(&cell, &mount, &corridor, &config);
        assert!(check.is_feasible(), "{:?}", check.diagnostics);
        assert!(check.solver_findings.is_empty());
        assert!(check.corridor_web_mm > 0.0, "web {}", check.corridor_web_mm);
        assert_close(check.expected_band.0, -2.6);
        assert_close(check.expected_band.1, -1.6);
    }

    #[test]
    fn wide_thick_and_cabled_cells_map_to_distinct_blockers() {
        let document = two_row_controller();
        let (mount, corridor) = ready_mount(&document);
        let config = rigid_configuration("board");
        // Too wide for the 12.7 mm corridor.
        let mut wide = corridor_cell();
        wide.size.x = 20.0;
        let check = check_under_controller_fit(&wide, &mount, &corridor, &config);
        assert!(!check.is_feasible());
        assert!(codes(&check.diagnostics).contains(&"battery-under-controller-corridor"));
        assert!(
            check.solver_findings.iter().any(|finding| matches!(
                &finding.reason,
                BatteryBlockReason::ObstacleIntersection(hit) if hit.owner_id == "mcu:corridor"
            )),
            "{:?}",
            check.solver_findings
        );
        // Too thick for the 2.41 mm standoff after clearances.
        let mut thick = corridor_cell();
        thick.size.z = 2.0;
        let check = check_under_controller_fit(&thick, &mount, &corridor, &config);
        assert!(codes(&check.diagnostics).contains(&"battery-under-controller-height"));
        assert!(check.solver_findings.iter().any(|finding| matches!(
            &finding.reason,
            BatteryBlockReason::ObstacleIntersection(hit) if hit.owner_id == "mcu:seating"
        )));
        // A cable exit driven into the housing row crosses socket hardware.
        let mut cabled = corridor_cell();
        cabled.cable_exit = Vec2 { x: 34.0, y: 31.27 };
        let check = check_under_controller_fit(&cabled, &mount, &corridor, &config);
        assert!(codes(&check.diagnostics).contains(&"battery-under-controller-cable"));
        assert!(check.solver_findings.iter().any(|finding| matches!(
            &finding.reason,
            BatteryBlockReason::ObstacleIntersection(hit) if hit.owner_id == "mcu:housing"
        )));
        // A cell shoved onto the row breaks both corridor and pin clearance.
        let mut pinned = corridor_cell();
        pinned.at.x = 24.0;
        let check = check_under_controller_fit(&pinned, &mount, &corridor, &config);
        assert!(codes(&check.diagnostics).contains(&"battery-under-controller-corridor"));
        assert!(codes(&check.diagnostics).contains(&"battery-under-controller-lead-clearance"));
    }

    #[test]
    fn top_face_corridors_report_an_above_pcb_conflict() {
        let mut document = two_row_controller();
        document.parts[0].side = Side::Front;
        let resolved = resolve_under_controller_mount(
            &document,
            "board",
            &document.parts[0],
            &document.definitions[0],
            1.6,
        );
        assert!(resolved.is_ready());
        let (mount, corridor) = (
            resolved.mount.expect("mount"),
            resolved.corridor.expect("corridor"),
        );
        assert_close(corridor.z_range.0, 0.0);
        assert_close(corridor.z_range.1, 2.41);
        let config = rigid_configuration("board");
        let check = check_under_controller_fit(&corridor_cell(), &mount, &corridor, &config);
        assert!(codes(&check.diagnostics).contains(&"battery-under-controller-above-pcb"));
        assert!(check.solver_findings.iter().any(|finding| matches!(
            &finding.reason,
            BatteryBlockReason::ObstacleIntersection(hit) if hit.owner_id == "mcu:above-pcb"
        )));
        let band = under_controller_expected_band(&mount, &corridor_cell());
        assert_close(band.0, 0.0);
        assert_close(band.1, 1.0);
    }

    #[test]
    fn recenter_moves_cell_and_exit_rigidly_and_drift_pins_staleness() {
        let document = two_row_controller();
        let (_, corridor) = ready_mount(&document);
        let mut cell = corridor_cell();
        cell.at = Vec2 { x: 0.0, y: 0.0 };
        cell.cable_exit = Vec2 { x: 2.0, y: 1.0 };
        assert!(under_controller_drift_mm(&cell, &corridor) > 10.0);
        let seated = recenter_battery_in_corridor(&cell, &corridor);
        assert_eq!(under_controller_drift_mm(&seated, &corridor), 0.0);
        assert_close(seated.cable_exit.x - seated.at.x, 2.0);
        assert_close(seated.cable_exit.y - seated.at.y, 1.0);
        let (lo, hi) = crate::geometry2d::points_bounds(&corridor.polygon_board);
        assert_eq!(
            seated.at,
            Vec2 {
                x: (lo.x + hi.x) / 2.0,
                y: (lo.y + hi.y) / 2.0,
            }
        );
        assert_eq!(seated.placement, cell.placement);
        assert_eq!(seated.size, cell.size);
    }

    #[test]
    fn auto_seat_centers_deterministically_and_routes_exits_through_open_ends() {
        let document = two_row_controller();
        let (mount, corridor) = ready_mount(&document);
        let config = rigid_configuration("board");
        let board = [rectangle(0.0, 0.0, 60.0, 60.0)];
        let mut template = corridor_cell();
        template.at = Vec2 { x: 0.0, y: 0.0 };
        template.cable_exit = Vec2 { x: 0.0, y: 0.0 };
        let first =
            auto_seat_under_controller(&template, &mount, &corridor, &config, &board, &[], &[])
                .unwrap();
        let second =
            auto_seat_under_controller(&template, &mount, &corridor, &config, &board, &[], &[])
                .unwrap();
        assert_eq!(first, second, "seating is deterministic");
        let (lo, hi) = crate::geometry2d::points_bounds(&corridor.polygon_board);
        assert_eq!(
            first.at,
            Vec2 {
                x: (lo.x + hi.x) / 2.0,
                y: (lo.y + hi.y) / 2.0,
            }
        );
        // The 12 mm cell leaves no room for ±X exits past the housings, so
        // the seat routes through an open corridor end.
        assert_eq!(first.cable_exit.x, first.at.x);
        assert_ne!(first.cable_exit.y, first.at.y);
        let check = check_under_controller_fit(&first, &mount, &corridor, &config);
        assert!(check.is_feasible(), "{:?}", check.diagnostics);
        // A 6 mm cell cannot seat in a 2.41 mm corridor: explain, don't mis-seat.
        template.size.z = 6.0;
        let blocked =
            auto_seat_under_controller(&template, &mount, &corridor, &config, &board, &[], &[])
                .unwrap_err();
        assert_eq!(blocked.code, "battery-under-controller-height");
    }

    #[test]
    fn auto_seat_falls_back_to_off_center_grid_when_center_blocked() {
        let document = two_row_controller();
        let (mount, corridor) = ready_mount(&document);
        let config = rigid_configuration("board");
        let board = [rectangle(0.0, 0.0, 60.0, 60.0)];
        let template = corridor_cell();
        // Baseline: the center seats when unblocked.
        let centered =
            auto_seat_under_controller(&template, &mount, &corridor, &config, &board, &[], &[])
                .unwrap();
        let (lo, hi) = crate::geometry2d::points_bounds(&corridor.polygon_board);
        let corridor_center = Vec2 {
            x: (lo.x + hi.x) / 2.0,
            y: (lo.y + hi.y) / 2.0,
        };
        assert_eq!(centered.at, corridor_center);
        // A mount inside the centered body blocks every center yaw/exit, but
        // the off-center grid (north) still seats inside the corridor.
        let blocker = Mount {
            id: "blocker".into(),
            at: Vec2 {
                x: corridor_center.x,
                y: corridor_center.y - 9.0,
            },
            kind: MountKind::Boss,
            hole_diameter: 2.2,
            boss_diameter: None,
            height: None,
        };
        let seated = auto_seat_under_controller(
            &template,
            &mount,
            &corridor,
            &config,
            &board,
            &[blocker],
            &[],
        )
        .expect("off-center grid seats around the mount");
        assert!(
            (seated.at.x - corridor_center.x).abs() > 1e-6
                || (seated.at.y - corridor_center.y).abs() > 1e-6,
            "seat must move off-center, got {:?} vs center {:?}",
            seated.at,
            corridor_center
        );
        assert_eq!(under_controller_drift_mm(&seated, &corridor), 0.0);
        let check = check_under_controller_fit(&seated, &mount, &corridor, &config);
        assert!(check.is_feasible(), "{:?}", check.diagnostics);
    }

    #[test]
    fn solve_excludes_only_the_controller_and_blocks_on_real_obstacles() {
        let document = two_row_controller();
        let mut config = rigid_configuration("board");
        let board = [rectangle(0.0, 0.0, 60.0, 60.0)];
        let cell = corridor_cell();
        config.battery = Some(cell.clone());
        let mut map = KeepoutMap::from_configuration(&config);
        // Controller-owned volumes across the corridor band self-block a
        // plain solve but must vanish for the under-controller solve.
        for owner in ["mcu", "mcu:housing:left:0", "mcu:pins:left:p0"] {
            map.add_with_z(
                owner,
                KeepoutKind::ComponentBody,
                rectangle(14.0, 20.0, 26.0, 42.0).points,
                (-4.01, -1.6),
            );
        }
        // A lookalike prefix (`mcu2`) is a different part and must survive.
        map.add_with_z(
            "mcu2",
            KeepoutKind::ComponentBody,
            rectangle(14.0, 20.0, 26.0, 42.0).points,
            (-4.01, -1.6),
        );
        let ctx = battery_fit_context(&config, &board);
        let plain = solve_battery_fit(&ctx, Some(&cell), &map);
        assert!(
            plain.findings.iter().any(|finding| matches!(
                &finding.reason,
                BatteryBlockReason::ObstacleIntersection(hit) if hit.owner_id == "mcu"
            )),
            "plain solve self-blocks: {:?}",
            plain.findings
        );
        let resolved =
            resolve_under_controller_target_mount(&document, "board", "mcu", config.pcb_thickness)
                .unwrap();
        let fit = solve_placed_battery_fit(&ctx, Some(&cell), &map, Some(&resolved));
        assert!(
            !fit.findings.iter().any(|finding| matches!(
                &finding.reason,
                BatteryBlockReason::ObstacleIntersection(hit)
                    if hit.owner_id == "mcu" || hit.owner_id.starts_with("mcu:")
            )),
            "controller volumes must not self-block: {:?}",
            fit.findings
        );
        assert!(
            fit.findings.iter().any(|finding| matches!(
                &finding.reason,
                BatteryBlockReason::ObstacleIntersection(hit) if hit.owner_id == "mcu2"
            )),
            "lookalike parts still block: {:?}",
            fit.findings
        );
        // Unready mounts solve plainly plus one unknown obstacle.
        let unready = UnderControllerMount {
            mount: None,
            corridor: None,
            mount_error: None,
            no_corridor: Some(NoCorridorReason::SingleGroup {
                populated_groups: 1,
            }),
        };
        let blocked = solve_under_controller_fit(&ctx, &cell, &map, "mcu", Some(&unready));
        assert!(
            blocked.findings.iter().any(|finding| matches!(
                &finding.reason,
                BatteryBlockReason::UnknownObstacle { owner_id, .. } if owner_id == "mcu"
            )),
            "{:?}",
            blocked.findings
        );
    }

    #[test]
    fn unready_under_controller_mount_reports_one_unknown_obstacle_per_owner() {
        let mut config = rigid_configuration("board");
        let board = [rectangle(0.0, 0.0, 60.0, 60.0)];
        let cell = corridor_cell();
        config.battery = Some(cell.clone());
        let mut map = KeepoutMap::from_configuration(&config);
        // Unknown-purpose controller keepout overlapping the cell: the plain
        // solve already blames "mcu" as unknown, so the unready path must not
        // add a second unknown-obstacle diagnostic for the same owner.
        map.add_with_purpose(
            "mcu",
            KeepoutKind::ComponentBody,
            ObstaclePurpose::Unknown(UnknownObstacleReason::UnverifiedAccess),
            rectangle(14.0, 20.0, 26.0, 42.0).points,
            (-4.01, -1.6),
        );
        let ctx = battery_fit_context(&config, &board);
        let unready = UnderControllerMount {
            mount: None,
            corridor: None,
            mount_error: None,
            no_corridor: Some(NoCorridorReason::SingleGroup {
                populated_groups: 1,
            }),
        };
        let blocked = solve_under_controller_fit(&ctx, &cell, &map, "mcu", Some(&unready));
        let unknowns: Vec<_> = blocked
            .findings
            .iter()
            .filter(|finding| {
                matches!(
                    &finding.reason,
                    BatteryBlockReason::UnknownObstacle { owner_id, .. } if owner_id == "mcu"
                )
            })
            .collect();
        assert_eq!(
            unknowns.len(),
            1,
            "duplicate unknown-obstacle diagnostics: {:?}",
            blocked.findings
        );
    }

    #[test]
    fn pocket_hardware_check_fires_only_on_shared_z_and_xy() {
        let document = two_row_controller();
        let (mount, corridor) = ready_mount(&document);
        let housing = mount.groups()[0].housing_board[0].clone();
        // Shared Z band plus overlapping XY names the housing volume.
        let hit = pocket_hits_mount_hardware(&housing, corridor.z_range, &mount).unwrap();
        assert!(hit.contains("housing"), "{hit}");
        // Disjoint Z bands never hit, even on identical XY.
        assert_eq!(
            pocket_hits_mount_hardware(&housing, (-20.0, -19.0), &mount),
            None
        );
        // Disjoint XY never hits, even on a shared band.
        let far = rectangle(100.0, 100.0, 110.0, 110.0).points;
        assert_eq!(
            pocket_hits_mount_hardware(&far, corridor.z_range, &mount),
            None
        );
        // Legacy mounts carry no occupancy, so pockets never hit hardware.
        let mut legacy = document.clone();
        legacy.parts[0].set_socket_kind(Some(SocketKind::Custom { height_mm: 5.0 }));
        let resolved = resolve_under_controller_mount(
            &legacy,
            "board",
            &legacy.parts[0],
            &legacy.definitions[0],
            1.6,
        );
        let mount = resolved.mount.expect("legacy mount resolves");
        assert_eq!(
            pocket_hits_mount_hardware(&housing, corridor.z_range, &mount),
            None
        );
    }

    #[test]
    fn sloped_cells_check_the_tilted_envelope_against_the_corridor() {
        let document = two_row_controller();
        let (mount, corridor) = ready_mount(&document);
        let mut config = rigid_configuration("board");
        config.exterior_profile.typing_angle_deg = 6.0;
        let mut cell = corridor_cell();
        cell.recess_in_wedge = true;
        cell.follow_underside = true;
        let check = check_under_controller_fit(&cell, &mount, &corridor, &config);
        // The tilted 8-corner shadow still fits the generous corridor.
        assert!(check.is_feasible(), "{:?}", check.diagnostics);
        assert!(check.envelope.len() >= 4);
        // ...but the same shadow at 30° yaw verified against the flat
        // envelope differs, pinning that tilt (not the flat rect) is checked.
        cell.angle_deg = 30.0;
        let tilted = check_under_controller_fit(&cell, &mount, &corridor, &config);
        config.exterior_profile.typing_angle_deg = 0.0;
        let flat = check_under_controller_fit(&cell, &mount, &corridor, &config);
        assert_ne!(tilted.envelope, flat.envelope);
    }

    #[test]
    fn nonzero_origin_37_deg_under_controller_pins_exact_bits() {
        let document = two_row_controller();
        let (mount, corridor) = ready_mount(&document);
        let mut config = rigid_configuration("board");
        config.exterior_profile.typing_angle_deg = 6.0;
        let board = [rectangle(0.0, 0.0, 60.0, 60.0)];
        let map = KeepoutMap::from_configuration(&config);
        let cell = MechanicalBattery {
            cable_width: Some(2.0),
            size: Vec3 {
                x: 4.0,
                y: 6.0,
                z: 1.0,
            },
            at: Vec2 { x: 20.25, y: 31.5 },
            cable_exit: Vec2 { x: 20.25, y: 42.0 },
            angle_deg: 37.0,
            recess_in_wedge: true,
            follow_underside: true,
            recess_in_floor: false,
            preset: None,
            placement: BatteryPlacement::UnderController {
                part_id: "mcu".into(),
            },
        };
        let check = check_under_controller_fit(&cell, &mount, &corridor, &config);
        assert!(check.is_feasible(), "{:?}", check.diagnostics);
        let ctx = battery_fit_context(&config, &board);
        let resolved =
            resolve_under_controller_target_mount(&document, "board", "mcu", config.pcb_thickness)
                .unwrap();
        let fit = solve_placed_battery_fit(&ctx, Some(&cell), &map, Some(&resolved));
        assert_eq!(check.corridor_web_mm.to_bits(), 0x40032da32fd4da58);
        assert_eq!(fit.floor_z.to_bits(), 0xc000000000000000);
        assert_eq!(fit.enclosure_height_mm.to_bits(), 0x40304e66ab743af0);
        assert_eq!(check.envelope[0].x.to_bits(), 0x40308c1acc6101b1);
        assert_eq!(check.envelope[0].y.to_bits(), 0x40404aded7698683);
        assert_eq!(check.access[0].x.to_bits(), 0x40308c1acc6101b1);
        assert_eq!(check.access[0].y.to_bits(), 0x40404aded7698683);
        assert!(fit.findings.is_empty(), "{:?}", fit.findings);
    }

    #[test]
    fn board_mount_index_includes_same_board_and_unowned_but_excludes_other_boards() {
        let mut document = two_row_controller();
        let mut other = part_at("mcu-b", "mcu", 50.0, 30.0);
        other.side = Side::Back;
        other.set_socket_kind(Some(MILL_MAX_315));
        let mut companion = part_at("mcu-companion", "mcu", 80.0, 30.0);
        companion.side = Side::Back;
        companion.set_socket_kind(Some(MILL_MAX_315));
        document.parts.push(other);
        document.parts.push(companion);
        document.parts.push(part_at("  ", "mcu", 20.0, 30.0));
        document
            .boards
            .push(board("board-b", vec!["mcu-b".into()], 1.6));

        let mounts = resolve_board_under_controller_mounts(&document, "board", 1.6);
        assert!(
            mounts
                .get("mcu")
                .is_some_and(UnderControllerMount::is_ready)
        );
        assert!(
            mounts
                .get("mcu-companion")
                .is_some_and(UnderControllerMount::is_ready)
        );
        assert!(!mounts.contains_key("mcu-b"));
        assert!(!mounts.contains_key("  "));
    }
}
