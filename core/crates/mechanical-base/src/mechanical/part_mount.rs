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
//! datums without inventing hardware for existing projects.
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
    /// Populated pad identities in contact order, empty for coordinate-only layouts.
    pub pad_ids: Vec<String>,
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

/// Resolved face-relative hardware dimensions (mm) for one socketed mount.
///
/// Captures the clamped support-side housing, seating-side retained carrier,
/// pin protrusion beyond the daughterboard, and full pin span above the
/// support face so mechanical occupancy, KiCad pieces/BOM, and parametric 3D
/// models share one calculation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SocketHardwareDimensions {
    pub housing_height_mm: f64,
    pub carrier_height_mm: f64,
    pub pin_protrusion_mm: f64,
    pub pin_top_mm: f64,
    pub has_pins: bool,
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
    /// Only paired assemblies explicitly request physical mounting hardware.
    pub fn has_hardware(&self) -> bool {
        matches!(self.socket, SocketKind::Assembly { .. }) && self.standoff_mm > 1e-9
    }
    /// Resolved hardware dimensions for an active assembly mount, or `None`
    /// when the socket produces no physical hardware.
    pub fn hardware_dimensions(&self) -> Option<SocketHardwareDimensions> {
        if !self.has_hardware() {
            return None;
        }
        let carrier_height_mm = if has_carrier(self.socket) {
            CARRIER_HEIGHT_MM.min(self.standoff_mm)
        } else {
            0.0
        };
        let housing_height_mm = housing_height_mm(self.socket)
            .min(self.standoff_mm)
            .min((self.standoff_mm - carrier_height_mm).max(0.0));
        let pin_protrusion_mm = pin_protrusion_mm(self.socket);
        let has_pins = has_pins(self.socket);
        let pin_top_mm = self.standoff_mm + MCU_BOARD_THICKNESS_MM + pin_protrusion_mm;
        Some(SocketHardwareDimensions {
            housing_height_mm,
            carrier_height_mm,
            pin_protrusion_mm,
            pin_top_mm,
            has_pins,
        })
    }
}

/// Nominal PCB housing height (mm) before accounting for a retained carrier.
pub fn housing_height_mm(socket: SocketKind) -> f64 {
    match socket {
        SocketKind::Direct
        | SocketKind::MillMaxLow
        | SocketKind::PinHeader
        | SocketKind::Custom { .. } => 0.0,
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
        SocketKind::Direct
        | SocketKind::MillMaxLow
        | SocketKind::PinHeader
        | SocketKind::Custom { .. } => 0.0,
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
        SocketKind::Assembly { mcu_pin, .. } => mcu_pin != McuPinPreset::DirectSolder,
        _ => false,
    }
}

/// Where the effective socket layout comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutSource {
    /// Authored on the definition's mechanical profile.
    Authored,
    /// Declared by the footprint generator with catalogue defaults.
    Generator,
    /// Auto-grouped from suitable through-hole pads.
    Automatic,
    /// No mounting contacts.
    None,
}

/// Select without validation so Parts can edit incomplete authored groups.
/// Only placed parts contribute instance generator parameters.
pub fn select_socket_layout(
    definition: &PartDefinition,
    part: Option<&Part>,
) -> (Option<SocketLayout>, LayoutSource) {
    if let Some(layout) = definition
        .mechanical_profile
        .as_ref()
        .and_then(|profile| profile.socket_layout.clone())
    {
        return (Some(layout), LayoutSource::Authored);
    }
    if let Some(generator) = definition.generator.as_ref() {
        let mut parameters = generator.parameters.clone();
        if let Some(overrides) = part.and_then(|part| part.generator_parameters.as_ref()) {
            parameters.extend(overrides.clone());
        }
        if let Some(layout) =
            boardstudio_footprints::registry::socket_layout(&generator.source, &parameters)
        {
            return (Some(layout), LayoutSource::Generator);
        }
    }
    if definition.kind == PartKind::Controller
        && let Some(layout) = definition.auto_socket_layout()
    {
        return (Some(layout), LayoutSource::Automatic);
    }
    (None, LayoutSource::None)
}

/// Production rejects invalid layouts from any source without falling back.
pub fn resolve_socket_layout(
    part: &Part,
    definition: &PartDefinition,
) -> Result<Option<SocketLayout>, String> {
    let (layout, _) = select_socket_layout(definition, Some(part));
    if let Some(layout) = &layout {
        layout
            .validate()
            .map_err(|reason| format!("Part {}: {reason}", part.id))?;
    }
    Ok(layout)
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
/// `pitch * GAP_SPLIT_MULTIPLIER`; each segment expands by half a pitch along
/// the row and half the housing width across it, in the same frame used by export.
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
    // Keep cardinal rows exact when projecting to and from the row frame.
    let (dx, dy) = if dx.abs() < 1e-12 {
        (0.0, dy.signum())
    } else if dy.abs() < 1e-12 {
        (dx.signum(), 0.0)
    } else {
        (dx, dy)
    };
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
            let (mut min_along, mut max_along) = (f64::INFINITY, f64::NEG_INFINITY);
            let (mut min_across, mut max_across) = (f64::INFINITY, f64::NEG_INFINITY);
            for at in &segment {
                let along = at.x * dx + at.y * dy;
                let across = -at.x * dy + at.y * dx;
                min_along = min_along.min(along);
                max_along = max_along.max(along);
                min_across = min_across.min(across);
                max_across = max_across.max(across);
            }
            let corner = |along: f64, across: f64| Vec2 {
                x: dx * along - dy * across,
                y: dy * along + dx * across,
            };
            vec![
                corner(min_along - half_pitch, min_across - half_w),
                corner(max_along + half_pitch, min_across - half_w),
                corner(max_along + half_pitch, max_across + half_w),
                corner(min_along - half_pitch, max_across + half_w),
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
        pad_ids: group.pad_ids.iter().take(populated).cloned().collect(),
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
    let Some(dims) = mount.hardware_dimensions() else {
        return Vec::new();
    };
    let support = mount.support_face_z();
    let seating = mount.seating_plane_z;
    let top = mount.mounting_face == Band::PcbTop;
    let mut volumes = Vec::new();
    let mut push = |kind: &str, tag: &str, points: Vec<Vec2>, z: f64, height: f64| {
        if z.is_finite() && height.is_finite() && height > 1e-9 {
            volumes.push(MountOccupancy {
                id: format!("{}:{kind}:{tag}", mount.part_id),
                opening: CaseOpening { points, z, height },
                purpose: ObstaclePurpose::Protected,
            });
        }
    };
    for group in &mount.groups {
        for (seg, polygon) in group.housing_board.iter().enumerate() {
            if polygon.len() < 3 || !crate::geometry2d::is_finite_polygon(polygon) {
                continue;
            }
            let tag = format!("{}:{seg}", group.id);
            let h = dims.housing_height_mm;
            push(
                "housing",
                &tag,
                polygon.clone(),
                if top { support } else { support - h },
                h,
            );
            if dims.has_pins {
                let c = dims.carrier_height_mm;
                push(
                    "carrier",
                    &tag,
                    polygon.clone(),
                    if top { seating - c } else { seating },
                    c,
                );
            }
        }
        if dims.has_pins {
            for (index, at) in group.positions_board.iter().enumerate() {
                let Some(square) = pin_square(*at) else {
                    continue;
                };
                let tag = format!("{}:p{index}", group.id);
                let (z, height) = if top {
                    (
                        support,
                        seating + MCU_BOARD_THICKNESS_MM + dims.pin_protrusion_mm - support,
                    )
                } else {
                    let bottom = seating - MCU_BOARD_THICKNESS_MM - dims.pin_protrusion_mm;
                    (bottom, support - bottom)
                };
                push("pins", &tag, square.clone(), z, height);
                let tail_z = if top {
                    support - mount.pcb_thickness_mm - TAIL_PROTRUSION_MM
                } else {
                    support + mount.pcb_thickness_mm
                };
                push("tails", &tag, square, tail_z, TAIL_PROTRUSION_MM);
            }
        }
    }
    volumes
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{definition, part_at, profile, switch_document};

    #[test]
    fn occupancy_37_deg_nonzero_origin_pins_exact_bits() {
        let (sin37, cos37) = 37.0_f64.to_radians().sin_cos();
        let positions: Vec<Vec2> = (0..4)
            .map(|i| {
                let along = i as f64 * 2.54;
                Vec2 {
                    x: -4.25 + cos37 * along,
                    y: 6.5 + sin37 * along,
                }
            })
            .collect();
        let layout = SocketLayout {
            groups: vec![SocketContactGroup {
                id: "diag37".into(),
                pad_ids: vec![],
                positions,
                pitch_mm: 2.54,
                orientation_deg: 37.0,
                spacing_mm: None,
                populated_count: 4,
                construction: SocketConstruction::Strip,
                requirement: SocketRequirement::Required,
            }],
        };
        layout.validate().unwrap();
        let mut definition = definition("mcu-37", "controller", None);
        definition.mechanical_profile = Some(MechanicalPartProfile {
            socket_layout: Some(layout),
            ..profile("mcu-37")
        });
        let mut part = part_at("mcu", "mcu-37", 13.75, -9.25);
        part.pose.rotation = 37.0;
        part.set_socket_kind(Some(SocketKind::Assembly {
            pcb: PcbSocketPreset::LowProfile45,
            mcu_pin: McuPinPreset::SquareHeaderPin,
        }));
        let document = switch_document(vec![part], vec![definition]);
        let definitions: HashMap<&str, &PartDefinition> = document
            .definitions
            .iter()
            .map(|d| (d.id.as_str(), d))
            .collect();
        let mount = resolve_part_mount(
            &document,
            "board",
            &document.parts[0],
            &document.definitions[0],
            &definitions,
            1.6,
        )
        .unwrap();
        let dims = mount.hardware_dimensions().expect("hardware dimensions");
        assert_eq!(dims.housing_height_mm.to_bits(), 0x3fff_5c28_f5c2_8f5c);
        assert_eq!(dims.carrier_height_mm.to_bits(), 0x4004_51eb_851e_b852);
        assert_eq!(dims.pin_protrusion_mm.to_bits(), 1.5_f64.to_bits());
        assert_eq!(dims.pin_top_mm.to_bits(), 0x401e_6666_6666_6666);
        assert!(dims.has_pins);

        let volumes = occupancy_volumes(&mount);
        let expected = [
            (
                "mcu:housing:diag37:0",
                0x0000_0000_0000_0000,
                0x3fff_5c28_f5c2_8f5c,
                [
                    (0x401d_424c_575c_485c, 0xc020_5ff8_c4c3_27de),
                    (0x4024_3afe_1997_2714, 0x3ff9_437a_3e37_5d60),
                    (0x401e_b1c8_2ce9_4461, 0x4002_3b95_0d04_b194),
                    (0x4013_7e18_5117_3e94, 0xc01d_f305_9291_ce4a),
                ],
            ),
            (
                "mcu:carrier:diag37:0",
                0x3fff_5c28_f5c2_8f5c,
                0x4004_51eb_851e_b852,
                [
                    (0x401d_424c_575c_485c, 0xc020_5ff8_c4c3_27de),
                    (0x4024_3afe_1997_2714, 0x3ff9_437a_3e37_5d60),
                    (0x401e_b1c8_2ce9_4461, 0x4002_3b95_0d04_b194),
                    (0x4013_7e18_5117_3e94, 0xc01d_f305_9291_ce4a),
                ],
            ),
            (
                "mcu:pins:diag37:p0",
                0x0000_0000_0000_0000,
                0x401e_6666_6666_6666,
                [
                    (0x4017_c6a8_4fb4_0432, 0xc01c_7761_8ae9_8a20),
                    (0x401b_c6a8_4fb4_0432, 0xc01c_7761_8ae9_8a20),
                    (0x401b_c6a8_4fb4_0432, 0xc018_7761_8ae9_8a20),
                    (0x4017_c6a8_4fb4_0432, 0xc018_7761_8ae9_8a20),
                ],
            ),
            (
                "mcu:tails:diag37:p0",
                0xc004_cccc_cccc_cccd,
                0x3ff0_0000_0000_0000,
                [
                    (0x4017_c6a8_4fb4_0432, 0xc01c_7761_8ae9_8a20),
                    (0x401b_c6a8_4fb4_0432, 0xc01c_7761_8ae9_8a20),
                    (0x401b_c6a8_4fb4_0432, 0xc018_7761_8ae9_8a20),
                    (0x4017_c6a8_4fb4_0432, 0xc018_7761_8ae9_8a20),
                ],
            ),
            (
                "mcu:pins:diag37:p1",
                0x0000_0000_0000_0000,
                0x401e_6666_6666_6666,
                [
                    (0x401a_9394_46a8_85a5, 0xc012_b32d_84a4_805b),
                    (0x401e_9394_46a8_85a5, 0xc012_b32d_84a4_805b),
                    (0x401e_9394_46a8_85a5, 0xc00d_665b_0949_00b6),
                    (0x401a_9394_46a8_85a5, 0xc00d_665b_0949_00b6),
                ],
            ),
            (
                "mcu:tails:diag37:p1",
                0xc004_cccc_cccc_cccd,
                0x3ff0_0000_0000_0000,
                [
                    (0x401a_9394_46a8_85a5, 0xc012_b32d_84a4_805b),
                    (0x401e_9394_46a8_85a5, 0xc012_b32d_84a4_805b),
                    (0x401e_9394_46a8_85a5, 0xc00d_665b_0949_00b6),
                    (0x401a_9394_46a8_85a5, 0xc00d_665b_0949_00b6),
                ],
            ),
            (
                "mcu:pins:diag37:p2",
                0x0000_0000_0000_0000,
                0x401e_6666_6666_6666,
                [
                    (0x401d_6080_3d9d_0716, 0xc001_ddf2_fcbe_ed2e),
                    (0x4020_b040_1ece_838b, 0xc001_ddf2_fcbe_ed2e),
                    (0x4020_b040_1ece_838b, 0xbff3_bbe5_f97d_da5c),
                    (0x401d_6080_3d9d_0716, 0xbff3_bbe5_f97d_da5c),
                ],
            ),
            (
                "mcu:tails:diag37:p2",
                0xc004_cccc_cccc_cccd,
                0x3ff0_0000_0000_0000,
                [
                    (0x401d_6080_3d9d_0716, 0xc001_ddf2_fcbe_ed2e),
                    (0x4020_b040_1ece_838b, 0xc001_ddf2_fcbe_ed2e),
                    (0x4020_b040_1ece_838b, 0xbff3_bbe5_f97d_da5c),
                    (0x401d_6080_3d9d_0716, 0xbff3_bbe5_f97d_da5c),
                ],
            ),
            (
                "mcu:pins:diag37:p3",
                0x0000_0000_0000_0000,
                0x401e_6666_6666_6666,
                [
                    (0x4020_16b6_1a48_c444, 0x3fca_a750_fcb2_6600),
                    (0x4022_16b6_1a48_c444, 0x3fca_a750_fcb2_6600),
                    (0x4022_16b6_1a48_c444, 0x3ff3_54ea_1f96_4cc0),
                    (0x4020_16b6_1a48_c444, 0x3ff3_54ea_1f96_4cc0),
                ],
            ),
            (
                "mcu:tails:diag37:p3",
                0xc004_cccc_cccc_cccd,
                0x3ff0_0000_0000_0000,
                [
                    (0x4020_16b6_1a48_c444, 0x3fca_a750_fcb2_6600),
                    (0x4022_16b6_1a48_c444, 0x3fca_a750_fcb2_6600),
                    (0x4022_16b6_1a48_c444, 0x3ff3_54ea_1f96_4cc0),
                    (0x4020_16b6_1a48_c444, 0x3ff3_54ea_1f96_4cc0),
                ],
            ),
        ];
        assert_eq!(volumes.len(), expected.len());
        for (actual, (id, z_bits, h_bits, pts_bits)) in volumes.iter().zip(expected.iter()) {
            assert_eq!(actual.id, *id);
            assert_eq!(actual.opening.z.to_bits(), *z_bits, "{id} z");
            assert_eq!(actual.opening.height.to_bits(), *h_bits, "{id} height");
            let actual_pts: Vec<(u64, u64)> = actual
                .opening
                .points
                .iter()
                .map(|p| (p.x.to_bits(), p.y.to_bits()))
                .collect();
            assert_eq!(actual_pts, pts_bits, "{id} points");
        }

        // A stacked pin's world-space subtraction differs from its KiCad span by one ULP.
        let parent_def = crate::test_support::catalogue_definition("ceoloide/mcu_nice_nano");
        let parent = part_at("parent", &parent_def.id, 13.75, -9.25);
        let mut child = document.parts[0].clone();
        child.set_stacked_on(Some(PartStackSpec {
            parent_part_id: parent.id.clone(),
            clearance_z_mm: 4.325,
        }));
        let stacked = switch_document(
            vec![child, parent],
            vec![document.definitions[0].clone(), parent_def],
        );
        let definitions = stacked
            .definitions
            .iter()
            .map(|d| (d.id.as_str(), d))
            .collect();
        let mount = resolve_part_mount(
            &stacked,
            "board",
            &stacked.parts[0],
            &stacked.definitions[0],
            &definitions,
            1.6,
        )
        .unwrap();
        assert_eq!(mount.support_face_z(), 9.125);
        let volumes = occupancy_volumes(&mount);
        let pin = volumes
            .iter()
            .find(|v| v.id == "mcu:pins:diag37:p0")
            .unwrap();
        assert_eq!(pin.opening.z, 9.125);
        assert_eq!(pin.opening.height, 7.600000000000001);
        assert_eq!(mount.hardware_dimensions().unwrap().pin_top_mm, 7.6);
    }
}
