//! Unified MCU socket mount resolution (Wave 1A A3).
//!
//! [`ResolvedPartMount`] is the single physical assembly for a socketed MCU
//! across arbitrary pin layouts: mounting face, recursive parent stack,
//! per-group PCB housings/solder tails, per-group MCU pins/carriers, and the
//! controller/USB datum shared by preview, interference, clearance, BOM,
//! KiCad, and CAD consumers.
//!
//! Layout precedence (validate-before-use, `Err` on invalid authored data):
//! 1. Authored `definition.mechanical_profile.socket_layout` (library default).
//! 2. Declared generator groups (`boardstudio-footprints` registry with merged
//!    definition + part parameters; jumper vias and chevrons excluded).
//! 3. Through-hole auto-grouping (`PartDefinition::auto_socket_layout`) for
//!    imported/custom controllers.
//! 4. `None` for parts without mounting contacts.
//!
//! Socket precedence mirrors [`crate::mechanical::clearance::part_z_offset_mm`]:
//! part `properties["socket"]` wins, else the definition default, else `Direct`
//! (0.0 mm, no hardware). Explicit `Direct` overrides a socketed definition to
//! zero without hardware; legacy `MillMaxLow`/`PinHeader`/`Custom` keep exact Z
//! datums with conservative occupancy (housing fills the standoff) but no new
//! BOM entries in Wave 1A (Wave 3 owns BOM/export/UI).
//!
//! # Coordinator wiring (merge with Lane B)
//!
//! Lane B owns `ports.rs`/`datums.rs` and must not be edited in Wave 1A. At
//! merge, replace the `part_z_offset_mm` call in `ports::openings` with:
//!
//! ```ignore
//! let evaluated = crate::matrix::layout::evaluated_part(document, part);
//! let mount = super::part_mount::resolve_part_mount(
//!     document,
//!     &config.board_id,
//!     &evaluated,
//!     definition,
//!     &definitions,
//!     config.pcb_thickness,
//! )?; // or `let Ok(mount) = ... else { continue; }` to skip invalid mounts
//! let z_offset = mount.board_offset_mm();
//! // Lane B USB sweep reads the unified datum:
//! // `mount.usb_center_z()` -> Option<f64> absolute board-frame Z.
//! ```
//!
//! `part_geometry` already consumes this resolver for separate per-group
//! occupancy and authored-clearance stack offsets; `ports.rs` is the remaining
//! consumer.
//!
//! # Geometry nominals
//!
//! Mill-Max 315 seating (2.41 mm) is a proposed nominal pending physical
//! measurement verification; all other dims are conservative occupancy
//! envelopes, not manufacturing tolerances.
use super::keepouts::Band;
use crate::model::*;
use std::collections::HashMap;

/// Single-row socket strip width (mm) for occupancy.
pub const HOUSING_WIDTH_MM: f64 = 2.54;
/// Mill-Max 315 insulator height (mm); seating datum is 2.41 mm.
pub const HOUSING_MILLMAX315_MM: f64 = 1.80;
/// Through-hole solder tail protrusion beyond the opposite PCB face (mm).
pub const TAIL_PROTRUSION_MM: f64 = 1.0;
/// MCU daughterboard thickness (mm) for pin/carrier spans.
pub const MCU_BOARD_THICKNESS_MM: f64 = 1.6;
/// Retained square-header plastic carrier height (mm).
pub const CARRIER_HEIGHT_MM: f64 = 2.54;
/// Per-position receptacle footprint (mm square) for `Individual` builds.
pub const INDIVIDUAL_PAD_MM: f64 = 2.0;
/// Conservative occupancy square (mm) for one discrete mating pin or solder
/// tail. Machined round and square header pins are ~0.6 mm; 1.0 mm keeps
/// per-contact blockage without merging a row into a solid strip block.
pub const PIN_BODY_MM: f64 = 1.0;
/// Strip splits when a step exceeds `pitch * GAP_SPLIT_MULTIPLIER`.
pub const GAP_SPLIT_MULTIPLIER: f64 = 1.5;
/// Nominal controller envelope height (mm) above/below the seating plane.
/// Matches `nominal_part_height_mm` for controllers; the MCU board (1.6 mm)
/// plus components share this budget.
pub const CONTROLLER_HEIGHT_MM: f64 = 4.8;

/// One populated socket contact group in board frame.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedSocketGroup {
    pub id: String,
    /// Populated footprint-local positions in footprint order.
    pub positions_footprint: Vec<Vec2>,
    /// Same positions in board frame (evaluated pose + side mirror).
    pub positions_board: Vec<Vec2>,
    pub construction: SocketConstruction,
    pub requirement: SocketRequirement,
    pub pitch_mm: f64,
    pub orientation_deg: f64,
    /// Housing strip polygons in footprint frame (split on gaps; one rect per
    /// position for `Individual`).
    pub housing_footprint: Vec<Vec<Vec2>>,
    /// Same polygons in board frame.
    pub housing_board: Vec<Vec<Vec2>>,
}

/// Unified socketed-MCU assembly for one placed part.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedPartMount {
    part_id: String,
    mounting_face: Band,
    socket: SocketKind,
    standoff_mm: f64,
    board_offset_mm: f64,
    seating_plane_z: f64,
    pcb_thickness_mm: f64,
    controller_height_mm: Option<f64>,
    usb_center_z: Option<f64>,
    usb_interface_id: Option<String>,
    groups: Vec<ResolvedSocketGroup>,
}

impl ResolvedPartMount {
    pub fn part_id(&self) -> &str {
        &self.part_id
    }
    pub fn mounting_face(&self) -> Band {
        self.mounting_face
    }
    pub fn socket(&self) -> SocketKind {
        self.socket
    }
    /// Socket elevation above the PCB mounting surface (mm).
    pub fn standoff_mm(&self) -> f64 {
        self.standoff_mm
    }
    /// Standoff plus recursive parent stack (same as `part_z_offset_mm`).
    pub fn board_offset_mm(&self) -> f64 {
        self.board_offset_mm
    }
    /// Absolute board-frame Z of the MCU mating face (closest to the PCB).
    pub fn seating_plane_z(&self) -> f64 {
        self.seating_plane_z
    }
    /// Signed board-frame Z of the face the socket hardware sits on: the
    /// primary PCB (`0.0` top, `-pcb_thickness` bottom) for unstacked parts,
    /// the elevated parent top plus gap (`board_offset - standoff`) for
    /// stacked children.
    pub fn support_face_z(&self) -> f64 {
        let parent_mm = self.board_offset_mm - self.standoff_mm;
        match self.mounting_face {
            Band::PcbTop => parent_mm,
            Band::PcbBottom => -self.pcb_thickness_mm - parent_mm,
        }
    }
    pub fn pcb_thickness_mm(&self) -> f64 {
        self.pcb_thickness_mm
    }
    pub fn groups(&self) -> &[ResolvedSocketGroup] {
        &self.groups
    }
    /// Absolute controller envelope height, when the part has nominal height.
    pub fn controller_height_mm(&self) -> Option<f64> {
        self.controller_height_mm
    }
    /// Absolute board-frame Z of the USB receptacle center, when the
    /// definition carries a USB interface.
    pub fn usb_center_z(&self) -> Option<f64> {
        self.usb_center_z
    }
    pub fn usb_interface_id(&self) -> Option<&str> {
        self.usb_interface_id.as_deref()
    }
    /// Whether socket hardware exists (standoff above zero).
    pub fn has_hardware(&self) -> bool {
        self.standoff_mm > 1e-9
    }
}

/// PCB housing height (mm) for occupancy. Legacy standoffs fill conservatively;
/// paired assemblies use their insulator/preset heights.
pub fn housing_height_mm(socket: SocketKind) -> f64 {
    match socket {
        SocketKind::Direct => 0.0,
        SocketKind::MillMaxLow => 2.5,
        SocketKind::PinHeader => 5.0,
        SocketKind::Custom { height_mm } => height_mm.max(0.0),
        SocketKind::Assembly { pcb, .. } => match pcb {
            PcbSocketPreset::MillMax315 => HOUSING_MILLMAX315_MM,
            PcbSocketPreset::LowProfile45 => 4.5,
            PcbSocketPreset::FemaleHeader254 => 5.0,
            PcbSocketPreset::Custom {
                housing_height_mm, ..
            } => housing_height_mm.max(0.0),
        },
    }
}

/// Solder protrusion above/below the MCU board (mm) by mating pin preset.
pub fn pin_protrusion_mm(socket: SocketKind) -> f64 {
    match socket {
        SocketKind::Direct => 0.0,
        SocketKind::MillMaxLow => 1.0,
        SocketKind::PinHeader => 1.5,
        SocketKind::Custom { .. } => 1.0,
        SocketKind::Assembly { mcu_pin, .. } => match mcu_pin {
            McuPinPreset::MachinedRoundPin => 1.0,
            McuPinPreset::BarePin => 0.8,
            McuPinPreset::SquareHeaderPin => 1.5,
            McuPinPreset::SpringPin => 0.5,
            McuPinPreset::DirectSolder => 0.0,
        },
    }
}

/// Whether the assembly retains a square-header plastic carrier on the MCU.
pub fn has_carrier(socket: SocketKind) -> bool {
    match socket {
        SocketKind::PinHeader => true,
        SocketKind::Assembly { mcu_pin, .. } => mcu_pin == McuPinPreset::SquareHeaderPin,
        _ => false,
    }
}

/// Whether mating pin bodies exist (standoff above zero, not direct solder).
pub fn has_pins(socket: SocketKind) -> bool {
    if socket.standoff_height_mm() <= 1e-9 {
        return false;
    }
    match socket {
        SocketKind::Direct => false,
        SocketKind::Assembly { mcu_pin, .. } => mcu_pin != McuPinPreset::DirectSolder,
        _ => true,
    }
}

/// Effective socket layout for one placement (validate-before-use).
///
/// Returns `Err` when authored library data fails validation; generator and
/// auto-grouped layouts are validated before return and fall through to the
/// next source on failure.
pub fn resolve_socket_layout(
    part: &Part,
    definition: &PartDefinition,
) -> Result<Option<SocketLayout>, String> {
    if let Some(layout) = definition
        .mechanical_profile
        .as_ref()
        .and_then(|profile| profile.socket_layout.as_ref())
    {
        layout
            .validate()
            .map_err(|reason| format!("Part {}: {reason}", part.id))?;
        return Ok(Some(layout.clone()));
    }
    if let Some(generator) = definition.generator.as_ref() {
        let mut parameters = generator.parameters.clone();
        if let Some(overrides) = &part.generator_parameters {
            parameters.extend(
                overrides
                    .iter()
                    .map(|(name, value)| (name.clone(), value.clone())),
            );
        }
        if let Some(layout) =
            boardstudio_footprints::registry::socket_layout(&generator.source, &parameters)
        {
            layout
                .validate()
                .map_err(|reason| format!("Part {}: {reason}", part.id))?;
            return Ok(Some(layout));
        }
    }
    if definition.kind == PartKind::Controller
        && let Some(layout) = definition.auto_socket_layout()
    {
        layout
            .validate()
            .map_err(|reason| format!("Part {}: {reason}", part.id))?;
        return Ok(Some(layout));
    }
    Ok(None)
}

fn merged_port_interfaces(part: &Part, definition: &PartDefinition) -> Vec<PortInterface> {
    if !definition.port_interfaces.is_empty() {
        return definition.port_interfaces.clone();
    }
    super::ports::registry_port_interfaces(part, definition)
}

fn usb_interface(part: &Part, definition: &PartDefinition) -> Option<PortInterface> {
    // Single registry read; USB recognition matches the port compiler:
    // explicit `cable_access` always wins, bundled MCU `usb-c`/`usb`
    // interfaces get the practical default, everything else stays
    // receptacle-only (no substring guesses).
    let mut fallback = None;
    for interface in merged_port_interfaces(part, definition) {
        if !interface.z_bottom.is_finite()
            || !interface.height.is_finite()
            || interface.height <= 0.0
        {
            continue;
        }
        if super::ports::access::effective_cable_access(&interface, definition).is_none() {
            continue;
        }
        if interface.id == "usb-c" {
            return Some(interface);
        }
        if fallback.is_none() {
            fallback = Some(interface);
        }
    }
    fallback
}

fn direction_xy(orientation_deg: f64) -> (f64, f64) {
    if !orientation_deg.is_finite() {
        return (1.0, 0.0);
    }
    let (sin, cos) = orientation_deg.to_radians().sin_cos();
    (cos, sin)
}

/// Housing strip polygons for one populated group in footprint frame.
///
/// `Strip` sorts along the row direction and splits on gaps wider than
/// `pitch * GAP_SPLIT_MULTIPLIER`; each segment becomes an axis-aligned rect
/// expanded by half the strip width (conservative for non-axis rows).
/// `Individual` emits one square per position.
fn housing_polygons(
    positions: &[Vec2],
    pitch_mm: f64,
    orientation_deg: f64,
    construction: SocketConstruction,
) -> Vec<Vec<Vec2>> {
    if positions.is_empty() {
        return Vec::new();
    }
    if construction == SocketConstruction::Individual {
        let half = INDIVIDUAL_PAD_MM / 2.0;
        return positions
            .iter()
            .map(|at| {
                vec![
                    Vec2 {
                        x: at.x - half,
                        y: at.y - half,
                    },
                    Vec2 {
                        x: at.x + half,
                        y: at.y - half,
                    },
                    Vec2 {
                        x: at.x + half,
                        y: at.y + half,
                    },
                    Vec2 {
                        x: at.x - half,
                        y: at.y + half,
                    },
                ]
            })
            .collect();
    }
    let (dx, dy) = direction_xy(orientation_deg);
    let mut ordered = positions.to_vec();
    ordered.sort_by(|a, b| {
        (a.x * dx + a.y * dy)
            .total_cmp(&(b.x * dx + b.y * dy))
            .then_with(|| (-a.x * dy + a.y * dx).total_cmp(&(-b.x * dy + b.y * dx)))
    });
    let mut segments: Vec<Vec<Vec2>> = Vec::new();
    let mut current: Vec<Vec2> = Vec::new();
    let mut prev_along: Option<f64> = None;
    for at in ordered {
        let along = at.x * dx + at.y * dy;
        if let Some(prev) = prev_along
            && (along - prev).abs() > pitch_mm.max(1e-9) * GAP_SPLIT_MULTIPLIER
            && !current.is_empty()
        {
            segments.push(std::mem::take(&mut current));
        }
        prev_along = Some(along);
        current.push(at);
    }
    if !current.is_empty() {
        segments.push(current);
    }
    let half_w = HOUSING_WIDTH_MM / 2.0;
    let half_pitch = pitch_mm.max(0.0) / 2.0;
    segments
        .into_iter()
        .map(|segment| {
            let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
            let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
            for at in &segment {
                min_x = min_x.min(at.x);
                min_y = min_y.min(at.y);
                max_x = max_x.max(at.x);
                max_y = max_y.max(at.y);
            }
            // Expand along the row by half a pitch and across by half the
            // strip width, using axis extents (exact for 0/90-degree rows).
            let along_x = dx.abs() >= dy.abs();
            let (ex, ey) = if along_x {
                (half_pitch, half_w)
            } else {
                (half_w, half_pitch)
            };
            vec![
                Vec2 {
                    x: min_x - ex,
                    y: min_y - ey,
                },
                Vec2 {
                    x: max_x + ex,
                    y: min_y - ey,
                },
                Vec2 {
                    x: max_x + ex,
                    y: max_y + ey,
                },
                Vec2 {
                    x: min_x - ex,
                    y: max_y + ey,
                },
            ]
        })
        .collect()
}

fn resolve_group(part: &Part, group: &SocketContactGroup) -> Option<ResolvedSocketGroup> {
    let populated = (group.populated_count as usize).min(group.positions.len());
    if populated == 0 {
        return None;
    }
    // Required groups populate a leading prefix; trailing positions stay
    // empty (asymmetric 1x10+1x12 uses two fully populated groups).
    let positions_footprint = group
        .positions
        .iter()
        .take(populated)
        .copied()
        .collect::<Vec<_>>();
    if positions_footprint
        .iter()
        .any(|at| !at.x.is_finite() || !at.y.is_finite())
    {
        return None;
    }
    let positions_board = positions_footprint
        .iter()
        .map(|at| crate::geometry::part_to_world(*at, &part.pose, part.side.clone()))
        .collect::<Vec<_>>();
    let housing_footprint = housing_polygons(
        &positions_footprint,
        group.pitch_mm,
        group.orientation_deg,
        group.construction,
    );
    let housing_board = housing_footprint
        .iter()
        .map(|polygon| {
            polygon
                .iter()
                .map(|at| crate::geometry::part_to_world(*at, &part.pose, part.side.clone()))
                .collect()
        })
        .collect();
    Some(ResolvedSocketGroup {
        id: group.id.clone(),
        positions_footprint,
        positions_board,
        construction: group.construction,
        requirement: group.requirement,
        pitch_mm: group.pitch_mm,
        orientation_deg: group.orientation_deg,
        housing_footprint,
        housing_board,
    })
}

/// Typed mount-resolution failure so geometry consumers can report layout
/// errors reliably without matching error strings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MountResolveError {
    /// Authored socket layout failed validation (definition default,
    /// generator groups, or auto-grouped contacts).
    SocketLayout(String),
    /// Socket, stack, parent, or thickness failure.
    Stack(String),
}

impl MountResolveError {
    pub fn message(&self) -> &str {
        match self {
            Self::SocketLayout(message) | Self::Stack(message) => message,
        }
    }
    pub fn is_socket_layout(&self) -> bool {
        matches!(self, Self::SocketLayout(_))
    }
}

/// Pure unified mount resolver with a typed failure.
///
/// `part` must already carry its evaluated board pose
/// (`EvaluatedPartIndex::evaluated_part`); the ID still keys stack parents in
/// `document`. Returns `Err` on invalid socket/stack/layout data, missing
/// parents, or cycles.
pub fn resolve_part_mount_typed(
    document: &ProjectDoc,
    board_id: &str,
    part: &Part,
    definition: &PartDefinition,
    definitions: &HashMap<&str, &PartDefinition>,
    pcb_thickness: f64,
) -> Result<ResolvedPartMount, MountResolveError> {
    if !pcb_thickness.is_finite() || pcb_thickness <= 0.0 {
        return Err(MountResolveError::Stack(format!(
            "Part {}: PCB thickness must be positive.",
            part.id
        )));
    }
    let socket = super::clearance::effective_socket_kind(part, definition)
        .map_err(MountResolveError::Stack)?;
    let standoff_mm = socket.standoff_height_mm();
    if !standoff_mm.is_finite() || standoff_mm < 0.0 {
        return Err(MountResolveError::Stack(format!(
            "Part {}: socket standoff must be finite.",
            part.id
        )));
    }
    let board_offset_mm = super::clearance::part_z_offset_mm(document, board_id, part, definitions)
        .map_err(MountResolveError::Stack)?;
    let mounting_face = super::keepouts::component_band(part, definition);
    let seating_plane_z = match mounting_face {
        Band::PcbTop => board_offset_mm,
        Band::PcbBottom => -pcb_thickness - board_offset_mm,
    };
    let layout =
        resolve_socket_layout(part, definition).map_err(MountResolveError::SocketLayout)?;
    let mut groups = Vec::new();
    if let Some(layout) = layout {
        for group in &layout.groups {
            if let Some(resolved) = resolve_group(part, group) {
                groups.push(resolved);
            }
        }
    }
    let controller_height_mm = super::clearance::nominal_part_height_mm(part, definition);
    let usb = usb_interface(part, definition);
    let usb_center_z = usb.as_ref().map(|interface| {
        let center_above_seating = interface.z_bottom + interface.height / 2.0;
        match mounting_face {
            Band::PcbTop => seating_plane_z + center_above_seating,
            Band::PcbBottom => seating_plane_z - center_above_seating,
        }
    });
    Ok(ResolvedPartMount {
        part_id: part.id.clone(),
        mounting_face,
        socket,
        standoff_mm,
        board_offset_mm,
        seating_plane_z,
        pcb_thickness_mm: pcb_thickness,
        controller_height_mm,
        usb_center_z,
        usb_interface_id: usb.map(|interface| interface.id),
        groups,
    })
}

/// Pure unified mount resolver (string failure for the coordinator seam).
///
/// Same contract as [`resolve_part_mount_typed`]; geometry inside this crate
/// prefers the typed form so `socket-layout` vs `part-stack` diagnostics
/// never depend on error prose.
pub fn resolve_part_mount(
    document: &ProjectDoc,
    board_id: &str,
    part: &Part,
    definition: &PartDefinition,
    definitions: &HashMap<&str, &PartDefinition>,
    pcb_thickness: f64,
) -> Result<ResolvedPartMount, String> {
    resolve_part_mount_typed(
        document,
        board_id,
        part,
        definition,
        definitions,
        pcb_thickness,
    )
    .map_err(|error| error.message().to_owned())
}

/// One socket-hardware occupancy volume in board frame.
#[derive(Clone, Debug, PartialEq)]
pub struct MountOccupancy {
    pub id: String,
    pub opening: CaseOpening,
    pub purpose: ObstaclePurpose,
}

/// One discrete pin/tail contact square in board frame.
fn pin_square(at: Vec2) -> Option<Vec<Vec2>> {
    if !at.x.is_finite() || !at.y.is_finite() {
        return None;
    }
    let half = PIN_BODY_MM / 2.0;
    Some(vec![
        Vec2 {
            x: at.x - half,
            y: at.y - half,
        },
        Vec2 {
            x: at.x + half,
            y: at.y - half,
        },
        Vec2 {
            x: at.x + half,
            y: at.y + half,
        },
        Vec2 {
            x: at.x - half,
            y: at.y + half,
        },
    ])
}

/// Separate per-group occupancy anchored to the signed supporting face
/// ([`ResolvedPartMount::support_face_z`]): PCB housings, discrete MCU pin
/// bodies, retained carriers, and discrete solder tails (no solid block
/// under the MCU; the corridor between strips stays free). The controller
/// envelope itself continues via `synthesized_component_volume`.
///
/// Housing fills the support side of the standoff while a retained carrier
/// tiles the seating side without overlap; pins and tails stay discrete
/// per-contact squares even for strip housings. Solder tails protrude past
/// the supporting board, whose thickness is the nominal primary PCB
/// thickness (parent boards are not modeled separately in Wave 1A).
pub fn occupancy_volumes(mount: &ResolvedPartMount) -> Vec<MountOccupancy> {
    if !mount.has_hardware() {
        return Vec::new();
    }
    let support = mount.support_face_z();
    let seating = mount.seating_plane_z;
    let top = mount.mounting_face == Band::PcbTop;
    let carrier_h = if has_carrier(mount.socket) {
        CARRIER_HEIGHT_MM.min(mount.standoff_mm)
    } else {
        0.0
    };
    let housing_h = housing_height_mm(mount.socket)
        .min(mount.standoff_mm)
        .min((mount.standoff_mm - carrier_h).max(0.0));
    let protrusion = pin_protrusion_mm(mount.socket);
    let pins = has_pins(mount.socket);
    let mut volumes = Vec::new();
    for group in &mount.groups {
        for (seg, polygon) in group.housing_board.iter().enumerate() {
            if polygon.len() < 3 || !crate::geometry2d::is_finite_polygon(polygon) {
                continue;
            }
            let tag = format!("{}:{seg}", group.id);
            if housing_h > 1e-9 {
                let (z, height) = if top {
                    (support, housing_h)
                } else {
                    (support - housing_h, housing_h)
                };
                volumes.push(MountOccupancy {
                    id: format!("{}:housing:{tag}", mount.part_id),
                    opening: CaseOpening {
                        points: polygon.clone(),
                        z,
                        height,
                    },
                    purpose: ObstaclePurpose::Protected,
                });
            }
            if pins && carrier_h > 1e-9 {
                let (z, height) = if top {
                    (seating - carrier_h, carrier_h)
                } else {
                    (seating, carrier_h)
                };
                volumes.push(MountOccupancy {
                    id: format!("{}:carrier:{tag}", mount.part_id),
                    opening: CaseOpening {
                        points: polygon.clone(),
                        z,
                        height,
                    },
                    purpose: ObstaclePurpose::Protected,
                });
            }
        }
        if pins {
            for (index, at) in group.positions_board.iter().enumerate() {
                let Some(square) = pin_square(*at) else {
                    continue;
                };
                let tag = format!("{}:p{index}", group.id);
                let (z, height) = if top {
                    (
                        support,
                        seating + MCU_BOARD_THICKNESS_MM + protrusion - support,
                    )
                } else {
                    let bottom = seating - MCU_BOARD_THICKNESS_MM - protrusion;
                    (bottom, support - bottom)
                };
                if height > 1e-9 {
                    volumes.push(MountOccupancy {
                        id: format!("{}:pins:{tag}", mount.part_id),
                        opening: CaseOpening {
                            points: square.clone(),
                            z,
                            height,
                        },
                        purpose: ObstaclePurpose::Protected,
                    });
                }
                let (z, height) = if top {
                    (
                        support - mount.pcb_thickness_mm - TAIL_PROTRUSION_MM,
                        TAIL_PROTRUSION_MM,
                    )
                } else {
                    (support + mount.pcb_thickness_mm, TAIL_PROTRUSION_MM)
                };
                volumes.push(MountOccupancy {
                    id: format!("{}:tails:{tag}", mount.part_id),
                    opening: CaseOpening {
                        points: square,
                        z,
                        height,
                    },
                    purpose: ObstaclePurpose::Protected,
                });
            }
        }
    }
    volumes
        .into_iter()
        .filter(|volume| {
            volume.opening.z.is_finite()
                && volume.opening.height.is_finite()
                && volume.opening.height > 1e-9
        })
        .collect()
}

/// Free XY corridor between the two outermost row strips plus its Z band.
///
/// `None` when fewer than two populated groups exist or their spans do not
/// overlap. Wave 2 `UnderController` checks this XY against the battery plus
/// `height_mm` against the cell thickness and lead clearance; per-group
/// housings already block the rows themselves via [`occupancy_volumes`].
#[derive(Clone, Debug, PartialEq)]
pub struct UnderMcuCorridor {
    pub polygon_footprint: Vec<Vec2>,
    pub polygon_board: Vec<Vec2>,
    pub z_range: (f64, f64),
    pub height_mm: f64,
}

pub fn under_mcu_corridor(mount: &ResolvedPartMount, part: &Part) -> Option<UnderMcuCorridor> {
    if !mount.has_hardware() || mount.groups.len() < 2 {
        return None;
    }
    // Footprint-frame bounds per group from populated positions.
    let mut bounds: Vec<(f64, f64, f64, f64)> = Vec::new();
    for group in &mount.groups {
        if group.positions_footprint.is_empty() {
            continue;
        }
        let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
        let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for at in &group.positions_footprint {
            min_x = min_x.min(at.x);
            min_y = min_y.min(at.y);
            max_x = max_x.max(at.x);
            max_y = max_y.max(at.y);
        }
        bounds.push((min_x, min_y, max_x, max_y));
    }
    if bounds.len() < 2 {
        return None;
    }
    // Pick the pair with the widest X separation and Y overlap (vertical
    // rows); fall back to Y separation with X overlap (horizontal rows).
    let half_w = HOUSING_WIDTH_MM / 2.0;
    let mut best: Option<(Vec<Vec2>, f64)> = None;
    for (i, a) in bounds.iter().enumerate() {
        for b in bounds.iter().skip(i + 1) {
            let (x_gap, y_overlap) = if a.2 + half_w < b.0 - half_w {
                (b.0 - half_w - (a.2 + half_w), a.1.max(b.1)..a.3.min(b.3))
            } else if b.2 + half_w < a.0 - half_w {
                (a.0 - half_w - (b.2 + half_w), a.1.max(b.1)..a.3.min(b.3))
            } else {
                continue;
            };
            if x_gap < 2.0 || y_overlap.start >= y_overlap.end {
                continue;
            }
            let (lo_x, hi_x) = if a.2 < b.0 {
                (a.2 + half_w, b.0 - half_w)
            } else {
                (b.2 + half_w, a.0 - half_w)
            };
            let rect = vec![
                Vec2 {
                    x: lo_x,
                    y: y_overlap.start,
                },
                Vec2 {
                    x: hi_x,
                    y: y_overlap.start,
                },
                Vec2 {
                    x: hi_x,
                    y: y_overlap.end,
                },
                Vec2 {
                    x: lo_x,
                    y: y_overlap.end,
                },
            ];
            let area = x_gap * (y_overlap.end - y_overlap.start);
            if best.as_ref().is_none_or(|(_, best_area)| area > *best_area) {
                best = Some((rect, area));
            }
        }
    }
    if best.is_none() {
        for (i, a) in bounds.iter().enumerate() {
            for b in bounds.iter().skip(i + 1) {
                let (y_gap, x_overlap) = if a.3 + half_w < b.1 - half_w {
                    (b.1 - half_w - (a.3 + half_w), a.0.max(b.0)..a.2.min(b.2))
                } else if b.3 + half_w < a.1 - half_w {
                    (a.1 - half_w - (b.3 + half_w), a.0.max(b.0)..a.2.min(b.2))
                } else {
                    continue;
                };
                if y_gap < 2.0 || x_overlap.start >= x_overlap.end {
                    continue;
                }
                let (lo_y, hi_y) = if a.3 < b.1 {
                    (a.3 + half_w, b.1 - half_w)
                } else {
                    (b.3 + half_w, a.1 - half_w)
                };
                let rect = vec![
                    Vec2 {
                        x: x_overlap.start,
                        y: lo_y,
                    },
                    Vec2 {
                        x: x_overlap.end,
                        y: lo_y,
                    },
                    Vec2 {
                        x: x_overlap.end,
                        y: hi_y,
                    },
                    Vec2 {
                        x: x_overlap.start,
                        y: hi_y,
                    },
                ];
                let area = y_gap * (x_overlap.end - x_overlap.start);
                if best.as_ref().is_none_or(|(_, best_area)| area > *best_area) {
                    best = Some((rect, area));
                }
            }
        }
    }
    let (polygon_footprint, _) = best?;
    let polygon_board = polygon_footprint
        .iter()
        .map(|at| crate::geometry::part_to_world(*at, &part.pose, part.side.clone()))
        .collect();
    let support = mount.support_face_z();
    let z_range = if mount.mounting_face == Band::PcbTop {
        (support, mount.seating_plane_z)
    } else {
        (mount.seating_plane_z, support)
    };
    let height_mm = (z_range.1 - z_range.0).max(0.0);
    if height_mm <= 1e-9 {
        return None;
    }
    Some(UnderMcuCorridor {
        polygon_footprint,
        polygon_board,
        z_range,
        height_mm,
    })
}
