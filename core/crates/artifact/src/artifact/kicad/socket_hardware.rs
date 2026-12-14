//! Parametric MCU socket hardware for KiCad export (Wave 3F, Workstream A4).
//!
//! Each placed part resolves its `ResolvedPartMount` once; every populated
//! contact group then contributes one PCB-side and (when
//! mating pins exist) one MCU-side parametric `(model ...)` reference plus
//! typed pieces and mounting BOM rows. Hardware rides on the existing mounting
//! pads: zero footprints, pads, copper, or nets are added.
//!
//! Standalone footprint exports carry no socket models (mounting is
//! placement-specific: part socket overrides, reverse mounts, and stacks only
//! exist on a board). Explicitly disabled models (`models: Some([])`) stay
//! disabled, explicit model transforms are never rewritten, and legacy
//! non-assembly sockets keep exact Z datums with no hardware. Disabling 3D
//! models hides visuals only: the physical mounting BOM still lists the
//! hardware an explicitly selected assembly requires.
use super::*;
use boardstudio_core_mechanical_base::mechanical::part_mount::{
    self, CARRIER_HEIGHT_MM, GAP_SPLIT_MULTIPLIER, HOUSING_WIDTH_MM, MCU_BOARD_THICKNESS_MM,
    TAIL_PROTRUSION_MM,
};
use boardstudio_footprints::models::{parametric_socket_asset_id, parametric_socket_path};

/// One emitted parametric socket model: deterministic asset ID, path, and
/// rendered KiCad `(model ...)` form.
#[derive(Clone, Debug, PartialEq)]
pub struct SocketModelEmission {
    pub part_id: String,
    pub group_id: String,
    pub owner: SocketHardwareOwner,
    pub asset_id: String,
    pub path: String,
    pub form: String,
}

fn mount_z_spans(socket: SocketKind, standoff_mm: f64) -> (f64, f64, f64, f64) {
    // Mirrors `part_mount::occupancy_volumes` clamping: a retained carrier
    // tiles the seating side while the housing fills the support side.
    let carrier_h = if part_mount::has_carrier(socket) {
        CARRIER_HEIGHT_MM.min(standoff_mm)
    } else {
        0.0
    };
    let housing_h = part_mount::housing_height_mm(socket)
        .min(standoff_mm)
        .min((standoff_mm - carrier_h).max(0.0));
    let pin_top = standoff_mm + MCU_BOARD_THICKNESS_MM + part_mount::pin_protrusion_mm(socket);
    (housing_h, carrier_h, pin_top, standoff_mm)
}

fn is_axis_orientation(orientation_deg: f64) -> bool {
    // Matches `part_mount`'s non-finite fallback to the +X row direction.
    if !orientation_deg.is_finite() {
        return true;
    }
    let reduced = orientation_deg.rem_euclid(90.0);
    reduced < 1e-9 || 90.0 - reduced < 1e-9
}

fn is_usable_outline(polygon: &[Vec2]) -> bool {
    polygon.len() >= 3 && crate::geometry2d::is_finite_polygon(polygon)
}

/// Oriented housing outlines for one resolved group, in footprint frame.
///
/// Upstream footprints are exact for axis-aligned and `Individual` rows and
/// are preserved verbatim (never collapsed to bounding boxes). Non-axis
/// strips recompute tight oriented quads from contacts + row direction with
/// the same gap-split rule, so oblique BOM lengths stay exact.
fn housing_outlines(group: &part_mount::ResolvedSocketGroup) -> Vec<Vec<Vec2>> {
    if group.construction == SocketConstruction::Individual
        || is_axis_orientation(group.orientation_deg)
    {
        return group
            .housing_footprint
            .iter()
            .filter(|polygon| is_usable_outline(polygon))
            .cloned()
            .collect();
    }
    oriented_strip_outlines(
        &group.positions_footprint,
        group.pitch_mm,
        group.orientation_deg,
    )
}

/// Tight oriented quads for one non-axis strip group: sort along the row,
/// split on gaps wider than `pitch * GAP_SPLIT_MULTIPLIER` (mirroring
/// `part_mount`), expand half a pitch along the row and half the strip
/// width across it. Corners run CCW from `(min along, min across)`.
fn oriented_strip_outlines(
    positions: &[Vec2],
    pitch_mm: f64,
    orientation_deg: f64,
) -> Vec<Vec<Vec2>> {
    if positions.is_empty() {
        return Vec::new();
    }
    let (sin, cos) = orientation_deg.to_radians().sin_cos();
    let (dx, dy) = (cos, sin);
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
        .filter(|quad| is_usable_outline(quad))
        .collect()
}

pub(super) fn resolve_mount(
    document: &ProjectDoc,
    board: &Board,
    part: &Part,
    definition: &PartDefinition,
    definitions: &HashMap<&str, &PartDefinition>,
) -> Result<part_mount::ResolvedPartMount, ArtifactError> {
    part_mount::resolve_part_mount(
        document,
        &board.id,
        part,
        definition,
        definitions,
        board.thickness,
    )
    .map_err(validation)
}

/// Typed mounting-hardware pieces for one evaluated placement.
///
/// Returns empty for legacy/disabled sockets (no hardware invented) and for
/// explicitly disabled models. Errors only on invalid authored mount data.
pub fn socket_hardware_pieces(
    document: &ProjectDoc,
    board: &Board,
    part: &Part,
    definition: &PartDefinition,
    definitions: &HashMap<&str, &PartDefinition>,
) -> Result<Vec<SocketHardwarePiece>, ArtifactError> {
    if definition.models.as_ref().is_some_and(Vec::is_empty) {
        return Ok(Vec::new());
    }
    socket_hardware_pieces_inner(document, board, part, definition, definitions)
}

/// Unfiltered pieces: the physical mounting BOM reads through here so
/// explicitly disabled 3D models never erase real mounting hardware.
fn socket_hardware_pieces_inner(
    document: &ProjectDoc,
    board: &Board,
    part: &Part,
    definition: &PartDefinition,
    definitions: &HashMap<&str, &PartDefinition>,
) -> Result<Vec<SocketHardwarePiece>, ArtifactError> {
    let mount = resolve_mount(document, board, part, definition, definitions)?;
    if !mount.has_hardware() {
        return Ok(Vec::new());
    }
    let socket = mount.socket();
    let standoff_mm = mount.standoff_mm();
    let (housing_h, carrier_h, pin_top, _) = mount_z_spans(socket, standoff_mm);
    let pins = part_mount::has_pins(socket);
    let pcb_phrase = describe_pcb_preset(match socket {
        SocketKind::Assembly { pcb, .. } => pcb,
        _ => return Ok(Vec::new()),
    });
    let mcu_phrase = match socket {
        SocketKind::Assembly { mcu_pin, .. } => describe_mcu_pin(mcu_pin),
        _ => return Ok(Vec::new()),
    };
    let mut pieces = Vec::new();
    for group in mount.groups() {
        let outlines = housing_outlines(group);
        let contacts = group.positions_footprint.clone();
        #[allow(clippy::cast_possible_truncation)]
        let count = contacts.len() as u32;
        if housing_h > 1e-9 {
            for (segment, outline) in outlines.iter().enumerate() {
                #[allow(clippy::cast_possible_truncation)]
                let segment_id = segment as u32;
                let mut piece = SocketHardwarePiece {
                    id: format!("{}:{}:pcb-strip:{segment}", part.id, group.id),
                    part_id: part.id.clone(),
                    group_id: group.id.clone(),
                    owner: SocketHardwareOwner::Pcb,
                    kind: SocketHardwareKind::PcbStrip,
                    segment: Some(segment_id),
                    contacts: Vec::new(),
                    rect: None,
                    polygon: Some(outline.clone()),
                    z_mm: 0.0,
                    height_mm: housing_h,
                    count: 1,
                    pitch_mm: Some(group.pitch_mm),
                    description: String::new(),
                };
                piece.description = format!(
                    "{pcb_phrase} · group {} · strip {}/{} · {:.2} mm",
                    group.id,
                    segment + 1,
                    outlines.len(),
                    piece.housing_length_mm().unwrap_or(0.0),
                );
                pieces.push(piece);
            }
            if !contacts.is_empty() {
                pieces.push(SocketHardwarePiece {
                    id: format!("{}:{}:female-contacts", part.id, group.id),
                    part_id: part.id.clone(),
                    group_id: group.id.clone(),
                    owner: SocketHardwareOwner::Pcb,
                    kind: SocketHardwareKind::FemaleContact,
                    segment: None,
                    contacts: contacts.clone(),
                    rect: None,
                    polygon: None,
                    z_mm: 0.0,
                    height_mm: housing_h,
                    count,
                    pitch_mm: Some(group.pitch_mm),
                    description: format!(
                        "{pcb_phrase} · group {} · {count} female contacts",
                        group.id
                    ),
                });
            }
        }
        if pins && !contacts.is_empty() {
            pieces.push(SocketHardwarePiece {
                id: format!("{}:{}:solder-tails", part.id, group.id),
                part_id: part.id.clone(),
                group_id: group.id.clone(),
                owner: SocketHardwareOwner::Pcb,
                kind: SocketHardwareKind::SolderTail,
                segment: None,
                contacts: contacts.clone(),
                rect: None,
                polygon: None,
                z_mm: -(mount.pcb_thickness_mm() + TAIL_PROTRUSION_MM),
                height_mm: TAIL_PROTRUSION_MM,
                count,
                pitch_mm: Some(group.pitch_mm),
                description: format!("{pcb_phrase} · group {} · {count} solder tails", group.id),
            });
            pieces.push(SocketHardwarePiece {
                id: format!("{}:{}:mcu-pins", part.id, group.id),
                part_id: part.id.clone(),
                group_id: group.id.clone(),
                owner: SocketHardwareOwner::Mcu,
                kind: SocketHardwareKind::McuPin,
                segment: None,
                contacts,
                rect: None,
                polygon: None,
                z_mm: 0.0,
                height_mm: pin_top,
                count,
                pitch_mm: Some(group.pitch_mm),
                description: format!("{mcu_phrase} · group {} · {count} pins", group.id),
            });
        }
        if pins && carrier_h > 1e-9 {
            for (segment, outline) in outlines.iter().enumerate() {
                #[allow(clippy::cast_possible_truncation)]
                let segment_id = segment as u32;
                let mut piece = SocketHardwarePiece {
                    id: format!("{}:{}:mcu-carrier:{segment}", part.id, group.id),
                    part_id: part.id.clone(),
                    group_id: group.id.clone(),
                    owner: SocketHardwareOwner::Mcu,
                    kind: SocketHardwareKind::McuCarrier,
                    segment: Some(segment_id),
                    contacts: Vec::new(),
                    rect: None,
                    polygon: Some(outline.clone()),
                    z_mm: standoff_mm - carrier_h,
                    height_mm: carrier_h,
                    count: 1,
                    pitch_mm: Some(group.pitch_mm),
                    description: String::new(),
                };
                piece.description = format!(
                    "Retained header carrier · group {} · strip {}/{} · {:.2} mm",
                    group.id,
                    segment + 1,
                    outlines.len(),
                    piece.housing_length_mm().unwrap_or(0.0),
                );
                pieces.push(piece);
            }
        }
    }
    for piece in &pieces {
        piece.validate().map_err(validation)?;
    }
    Ok(pieces)
}

/// Typed mounting BOM rows for one evaluated placement: strip/carrier rows
/// aggregate split segments per group (count = segments, length = total),
/// contact/pin/tail rows carry populated counts. Separate from case bodies.
/// Reads unfiltered pieces so explicitly disabled 3D models never erase the
/// physical BOM of a selected assembly.
pub fn mounting_bom_items(
    document: &ProjectDoc,
    board: &Board,
    part: &Part,
    definition: &PartDefinition,
    definitions: &HashMap<&str, &PartDefinition>,
) -> Result<Vec<MountingBomItem>, ArtifactError> {
    let pieces = socket_hardware_pieces_inner(document, board, part, definition, definitions)?;
    let mut items: Vec<MountingBomItem> = Vec::new();
    let mut strips: BTreeMap<(String, SocketHardwareKind), Vec<&SocketHardwarePiece>> =
        BTreeMap::new();
    for piece in &pieces {
        match piece.kind {
            SocketHardwareKind::PcbStrip | SocketHardwareKind::McuCarrier => {
                strips
                    .entry((piece.group_id.clone(), piece.kind))
                    .or_default()
                    .push(piece);
            }
            SocketHardwareKind::FemaleContact
            | SocketHardwareKind::SolderTail
            | SocketHardwareKind::McuPin => {
                items.push(MountingBomItem {
                    part_id: piece.part_id.clone(),
                    reference: part.reference.clone(),
                    group_id: piece.group_id.clone(),
                    owner: piece.owner,
                    kind: piece.kind,
                    count: piece.count,
                    pitch_mm: piece.pitch_mm,
                    length_mm: None,
                    description: piece.description.clone(),
                });
            }
        }
    }
    for ((group_id, kind), segments) in &strips {
        let total: f64 = segments
            .iter()
            .filter_map(|piece| piece.housing_length_mm())
            .sum();
        #[allow(clippy::cast_possible_truncation)]
        let count = segments.len() as u32;
        let pitch_mm = segments.first().and_then(|piece| piece.pitch_mm);
        let owner = kind.owner();
        let description = if segments.len() > 1 {
            format!(
                "{} · {} segments · {:.2} mm total",
                segments
                    .first()
                    .map(|piece| piece.description.clone())
                    .unwrap_or_default()
                    .split(" · strip ")
                    .next()
                    .unwrap_or_default(),
                segments.len(),
                total,
            )
        } else {
            segments
                .first()
                .map(|piece| piece.description.clone())
                .unwrap_or_default()
        };
        items.push(MountingBomItem {
            part_id: part.id.clone(),
            reference: part.reference.clone(),
            group_id: group_id.clone(),
            owner,
            kind: *kind,
            count,
            pitch_mm,
            length_mm: Some(total),
            description,
        });
    }
    items.sort_by(|left, right| {
        (
            left.part_id.clone(),
            left.group_id.clone(),
            left.kind.as_str(),
        )
            .cmp(&(
                right.part_id.clone(),
                right.group_id.clone(),
                right.kind.as_str(),
            ))
    });
    for item in &items {
        item.validate().map_err(validation)?;
    }
    Ok(items)
}

/// Parametric `(model ...)` emissions for one evaluated placement: one
/// PCB-side model per group (housing + contacts + tails merged) and one
/// MCU-side model per group when mating pins exist. Identity offsets: the
/// spec geometry is absolute in footprint frame, so explicit custom model
/// transforms elsewhere are never touched.
pub fn socket_model_emissions(
    document: &ProjectDoc,
    board: &Board,
    part: &Part,
    definition: &PartDefinition,
    definitions: &HashMap<&str, &PartDefinition>,
) -> Result<Vec<SocketModelEmission>, ArtifactError> {
    if definition.models.as_ref().is_some_and(Vec::is_empty) {
        return Ok(Vec::new());
    }
    let mount = resolve_mount(document, board, part, definition, definitions)?;
    if !mount.has_hardware() {
        return Ok(Vec::new());
    }
    let socket = mount.socket();
    let SocketKind::Assembly { mcu_pin, .. } = socket else {
        return Ok(Vec::new());
    };
    let standoff_mm = mount.standoff_mm();
    let (housing_h, carrier_h, pin_top, _) = mount_z_spans(socket, standoff_mm);
    let pins = part_mount::has_pins(socket);
    let mut emissions = Vec::new();
    // KiCad already reflects B-side models. Convert the support plane to
    // that footprint frame and reverse only Z for a face/layer mismatch.
    let back = part.side == Side::Back;
    let support = if back {
        -board.thickness - mount.support_face_z()
    } else {
        mount.support_face_z()
    };
    let reversed = back
        != (mount.mounting_face()
            == boardstudio_core_mechanical_base::mechanical::keepouts::Band::PcbBottom);
    let lower = |start: f64, height: f64| {
        if reversed {
            support - start - height
        } else {
            support + start
        }
    };
    let mut seen = BTreeSet::new();
    for group in mount.groups() {
        let outlines = housing_outlines(group);
        let housings: Vec<(Vec<Vec2>, f64, f64)> = outlines
            .iter()
            .map(|outline| (outline.clone(), lower(0.0, housing_h), housing_h))
            .filter(|(_, _, height)| *height > 1e-9)
            .collect();
        let contacts = group.positions_footprint.clone();
        if contacts.is_empty() {
            continue;
        }
        let tails = if pins {
            (
                lower(
                    -(mount.pcb_thickness_mm() + TAIL_PROTRUSION_MM),
                    TAIL_PROTRUSION_MM,
                ),
                TAIL_PROTRUSION_MM,
            )
        } else {
            (0.0, 0.0)
        };
        if !housings.is_empty() || tails.1 > 0.0 {
            let spec = DecodedSocketSpec {
                owner: SocketHardwareOwner::Pcb,
                pin_style: None,
                rects: Vec::new(),
                rect_spans: Vec::new(),
                quads: housings
                    .iter()
                    .map(|(outline, _, _)| outline.clone())
                    .collect(),
                quad_spans: housings
                    .iter()
                    .map(|(_, z0, height)| (*z0, *height))
                    .collect(),
                contacts: contacts.clone(),
                contact_size_mm: FEMALE_CONTACT_MM,
                pin_span: Some(tails),
            }
            .encode_spec()
            .ok_or_else(|| validation("Parametric socket housing spec is out of range"))?;
            if seen.insert(spec.clone()) {
                emissions.push(render_emission(
                    part,
                    group,
                    SocketHardwareOwner::Pcb,
                    &spec,
                )?);
            }
        }
        if pins {
            let carriers: Vec<(Vec<Vec2>, f64, f64)> = if carrier_h > 1e-9 {
                outlines
                    .iter()
                    .map(|outline| {
                        (
                            outline.clone(),
                            lower(standoff_mm - carrier_h, carrier_h),
                            carrier_h,
                        )
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let pin_start = lower(0.0, pin_top);
            let spec = DecodedSocketSpec {
                owner: SocketHardwareOwner::Mcu,
                pin_style: Some(mcu_pin),
                rects: Vec::new(),
                rect_spans: Vec::new(),
                quads: carriers
                    .iter()
                    .map(|(outline, _, _)| outline.clone())
                    .collect(),
                quad_spans: carriers
                    .iter()
                    .map(|(_, z0, height)| (*z0, *height))
                    .collect(),
                contacts,
                contact_size_mm: 0.0,
                pin_span: Some((pin_start, pin_start + pin_top)),
            }
            .encode_spec()
            .ok_or_else(|| validation("Parametric socket pin spec is out of range"))?;
            if seen.insert(spec.clone()) {
                emissions.push(render_emission(
                    part,
                    group,
                    SocketHardwareOwner::Mcu,
                    &spec,
                )?);
            }
        }
    }
    Ok(emissions)
}

fn render_emission(
    part: &Part,
    group: &part_mount::ResolvedSocketGroup,
    owner: SocketHardwareOwner,
    spec: &str,
) -> Result<SocketModelEmission, ArtifactError> {
    let path = parametric_socket_path(spec);
    if !safe_model_path(&path) {
        return Err(validation(
            "Parametric socket model needs a safe relative path",
        ));
    }
    // Round-trip through asset identity so emitted paths always decode.
    let asset_id = parametric_socket_asset_id(spec);
    if boardstudio_footprints::models::model_asset_id(&format!("${{KIPRJMOD}}/{path}")).as_deref()
        != Some(asset_id.as_str())
    {
        return Err(validation(
            "Parametric socket model identity does not round-trip",
        ));
    }
    let form = render(&format!(
        "(model {} (offset (xyz {} {} {})) (scale (xyz {} {} {})) (rotate (xyz {} {} {})))",
        q(&format!("${{KIPRJMOD}}/{path}"))?,
        num(0.0)?,
        num(0.0)?,
        num(0.0)?,
        num(1.0)?,
        num(1.0)?,
        num(1.0)?,
        num(0.0)?,
        num(0.0)?,
        num(0.0)?,
    ))?;
    Ok(SocketModelEmission {
        part_id: part.id.clone(),
        group_id: group.id.clone(),
        owner,
        asset_id,
        path,
        form,
    })
}

/// Append socket model forms to a finished footprint source (inserted before
/// the closing paren, mirroring `override_models`). Empty emissions return
/// the source unchanged.
pub fn append_socket_models(
    source: String,
    emissions: &[SocketModelEmission],
    model_paths: &BTreeMap<String, String>,
) -> Result<String, ArtifactError> {
    if emissions.is_empty() {
        return Ok(source);
    }
    let mut result = source;
    let at = result
        .rfind(')')
        .ok_or_else(|| validation("Invalid footprint"))?;
    let mut forms = Vec::with_capacity(emissions.len());
    for emission in emissions {
        if let Some(path) = model_paths.get(&emission.asset_id) {
            if !safe_model_path(path) {
                return Err(validation("Unsafe socket model archive path"));
            }
            forms.push(emission.form.replacen(
                &q(&format!("${{KIPRJMOD}}/{}", emission.path))?,
                &q(&format!("${{KIPRJMOD}}/{path}"))?,
                1,
            ));
        } else {
            forms.push(emission.form.clone());
        }
    }
    result.insert_str(at, &forms.join("\n"));
    Ok(result)
}

/// Typed mounting BOM for every socketed part on one board.
pub fn mounting_bom_for_board(
    document: &ProjectDoc,
    board_id: &str,
) -> Result<Vec<MountingBomItem>, ArtifactError> {
    let (board, parts, definitions) = board_and_maps(document, board_id)?;
    let mut items = Vec::new();
    for part_id in &board.part_ids {
        let stored = parts
            .get(part_id.as_str())
            .ok_or_else(|| validation(format!("Missing part or definition: {part_id}")))?;
        let part = crate::matrix::layout::evaluated_part(document, stored);
        let definition = definitions
            .get(part.definition_id.as_str())
            .ok_or_else(|| validation(format!("Missing part or definition: {part_id}")))?;
        items.extend(mounting_bom_items(
            document,
            board,
            &part,
            definition,
            &definitions,
        )?);
    }
    Ok(items)
}

/// Parametric socket model emissions for every socketed part on one board,
/// deduplicated by spec so identical groups share one mesh and STL.
pub fn parametric_socket_models_for_board(
    document: &ProjectDoc,
    board_id: &str,
) -> Result<Vec<SocketModelEmission>, ArtifactError> {
    let (board, parts, definitions) = board_and_maps(document, board_id)?;
    let mut seen = BTreeSet::new();
    let mut emissions = Vec::new();
    for part_id in &board.part_ids {
        let stored = parts
            .get(part_id.as_str())
            .ok_or_else(|| validation(format!("Missing part or definition: {part_id}")))?;
        let part = crate::matrix::layout::evaluated_part(document, stored);
        let definition = definitions
            .get(part.definition_id.as_str())
            .ok_or_else(|| validation(format!("Missing part or definition: {part_id}")))?;
        for emission in socket_model_emissions(document, board, &part, definition, &definitions)? {
            if seen.insert(emission.asset_id.clone()) {
                emissions.push(emission);
            }
        }
    }
    Ok(emissions)
}

#[cfg(test)]
mod tests {
    use super::super::output::{BoardPartOutputs, PartEmitContext, emit_generated_part};
    use super::*;

    const ASSEMBLY: SocketKind = SocketKind::Assembly {
        pcb: PcbSocketPreset::MillMax315,
        mcu_pin: McuPinPreset::MachinedRoundPin,
    };

    fn tht_pad(id: &str, number: &str, x: f64, y: f64) -> Pad {
        Pad {
            id: id.into(),
            number: number.into(),
            at: Vec2 { x, y },
            size: Vec2 { x: 1.7, y: 1.7 },
            shape: PadShape::Circle,
            drill: Some(1.0),
            plated: None,
            side: None,
            rotation: None,
            net_id: None,
        }
    }

    fn promicro_pads() -> Vec<Pad> {
        let mut pads = Vec::new();
        for row in 0..12 {
            let y = -12.7 + row as f64 * 2.54;
            pads.push(tht_pad(
                &format!("L{row}"),
                &format!("{}", row + 1),
                -7.62,
                y,
            ));
            pads.push(tht_pad(
                &format!("R{row}"),
                &format!("{}", row + 13),
                7.62,
                y,
            ));
        }
        pads
    }

    fn controller_definition(
        socket: Option<SocketKind>,
        layout: Option<SocketLayout>,
    ) -> PartDefinition {
        PartDefinition {
            hardware_profile: None,
            input_profile: None,
            mechanical_profile: Some(MechanicalPartProfile {
                source_geometry: None,
                pcb_holes: None,
                clearance_volumes: None,
                openings: None,
                clearances: None,
                supported_thickness: None,
                switch_family: None,
                socket,
                socket_layout: layout,
                underside_purpose: None,
                definition_id: "mcu-def".into(),
                source: "test".into(),
                cutouts: vec![],
                plate_to_pcb: 0.0,
            }),
            port_interfaces: vec![],
            mounting_tabs: vec![],
            top_interfaces: vec![],
            id: "mcu-def".into(),
            name: "Test MCU".into(),
            kind: PartKind::Controller,
            keycap: None,
            envelope_source: None,
            kicad_source: None,
            terminals: BTreeMap::new(),
            matrix_terminals: None,
            envelope_notice: None,
            courtyard: vec![
                Vec2 { x: -10.0, y: -18.0 },
                Vec2 { x: 10.0, y: -18.0 },
                Vec2 { x: 10.0, y: 18.0 },
                Vec2 { x: -10.0, y: 18.0 },
            ],
            pads: promicro_pads(),
            models: None,
            generator: None,
        }
    }

    fn placed_part(definition_id: &str) -> Part {
        Part {
            anchor: None,
            id: "mcu".into(),
            definition_id: definition_id.into(),
            reference: "U1".into(),
            pose: Pose2 {
                at: Vec2 { x: 20.0, y: 10.0 },
                rotation: 0.0,
            },
            side: Side::Front,
            keycap: None,
            outline: None,
            locked: None,
            properties: None,
            generator_parameters: None,
        }
    }

    fn board_document(definition: PartDefinition, part: Part) -> ProjectDoc {
        let mut document = ProjectDoc::empty("doc", "Document");
        document.definitions.push(definition);
        document.parts.push(part);
        document.nets.push(Net {
            id: "gnd".into(),
            name: "GND".into(),
            pins: vec![
                Pin {
                    part_id: "mcu".into(),
                    pad_id: "L1".into(),
                },
                Pin {
                    part_id: "mcu".into(),
                    pad_id: "R1".into(),
                },
            ],
        });
        document.nets.push(Net {
            id: "vcc".into(),
            name: "VCC".into(),
            pins: vec![Pin {
                part_id: "mcu".into(),
                pad_id: "L3".into(),
            }],
        });
        document.boards.push(Board {
            id: "board".into(),
            name: "Main board".into(),
            outline_ids: vec![],
            part_ids: vec!["mcu".into()],
            net_ids: vec!["gnd".into(), "vcc".into()],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        document
    }

    fn contours() -> Vec<Contour> {
        vec![Contour {
            points: vec![
                Vec2 { x: 0.0, y: 0.0 },
                Vec2 { x: 60.0, y: 0.0 },
                Vec2 { x: 60.0, y: 40.0 },
                Vec2 { x: 0.0, y: 40.0 },
            ],
            hole: false,
        }]
    }

    fn export_board(document: &ProjectDoc, model_paths: BTreeMap<String, String>) -> String {
        crate::artifact::export_pcb(PrepareExportRequest {
            snapshot_token: "socket-test".into(),
            expected_revision: document.revision,
            document: document.clone(),
            target: ExportTarget::Board {
                board_id: "board".into(),
            },
            contours: contours(),
            model_paths,
        })
        .expect("export")
        .files
        .into_iter()
        .next()
        .expect("board file")
        .content
    }

    fn preview_board(document: &ProjectDoc) -> PcbPreview {
        crate::artifact::preview_pcb(PrepareExportRequest {
            snapshot_token: "socket-test".into(),
            expected_revision: document.revision,
            document: document.clone(),
            target: ExportTarget::Board {
                board_id: "board".into(),
            },
            contours: contours(),
            model_paths: BTreeMap::new(),
        })
        .expect("preview")
    }

    fn definitions_map(document: &ProjectDoc) -> HashMap<&str, &PartDefinition> {
        document
            .definitions
            .iter()
            .map(|definition| (definition.id.as_str(), definition))
            .collect()
    }

    fn net_forms(board: &str) -> Vec<&str> {
        // Board-level net declarations only; pad-level `(net ...)` assignments
        // sit mid-line inside the single-line footprint form.
        board
            .lines()
            .filter(|line| line.starts_with("  (net "))
            .collect()
    }

    #[test]
    fn auto_grouped_rows_emit_strips_pins_and_typed_bom() {
        // Standard 2x12 with no authored layout: through-hole auto-grouping
        // supplies the contact groups.
        let mut part = placed_part("mcu-def");
        part.set_socket_kind(Some(ASSEMBLY));
        let document = board_document(controller_definition(None, None), part);
        let definitions = definitions_map(&document);
        let board = &document.boards[0];
        let part = &document.parts[0];
        let definition = &document.definitions[0];

        let pieces = socket_hardware_pieces(&document, board, part, definition, &definitions)
            .expect("pieces");
        assert_eq!(pieces.len(), 8, "{pieces:#?}");
        for piece in &pieces {
            assert!(piece.id.starts_with("mcu:"), "{}", piece.id);
        }
        let strips: Vec<_> = pieces
            .iter()
            .filter(|piece| piece.kind == SocketHardwareKind::PcbStrip)
            .collect();
        assert_eq!(strips.len(), 2);
        for strip in &strips {
            assert_eq!((strip.z_mm, strip.height_mm), (0.0, 1.8));
            assert_eq!(strip.count, 1);
        }
        let pins: Vec<_> = pieces
            .iter()
            .filter(|piece| piece.kind == SocketHardwareKind::McuPin)
            .collect();
        assert_eq!(pins.len(), 2);
        for pin in &pins {
            assert_eq!(pin.count, 12);
            assert_eq!(pin.contacts.len(), 12);
            // Mill-Max 315 seating (2.41) + MCU board (1.6) + protrusion (1.0).
            assert!((pin.height_mm - 5.01).abs() < 1e-9, "{}", pin.height_mm);
        }
        let tails: Vec<_> = pieces
            .iter()
            .filter(|piece| piece.kind == SocketHardwareKind::SolderTail)
            .collect();
        assert_eq!(tails.len(), 2);
        for tail in &tails {
            assert_eq!((tail.z_mm, tail.height_mm), (-2.6, 1.0));
        }

        let bom =
            mounting_bom_items(&document, board, part, definition, &definitions).expect("bom");
        assert_eq!(bom.len(), 8);
        let strip_rows: Vec<_> = bom
            .iter()
            .filter(|item| item.kind == SocketHardwareKind::PcbStrip)
            .collect();
        assert_eq!(strip_rows.len(), 2);
        for row in &strip_rows {
            assert_eq!(row.count, 1);
            assert_eq!(row.pitch_mm, Some(2.54));
            // 11 x 2.54 span plus one pitch of end overhang.
            assert!((row.length_mm.expect("length") - 30.48).abs() < 1e-9);
            assert!(
                row.description.contains("Mill-Max 315"),
                "{}",
                row.description
            );
            assert_eq!(row.reference, "U1");
        }
        let pin_rows: Vec<_> = bom
            .iter()
            .filter(|item| item.kind == SocketHardwareKind::McuPin)
            .collect();
        assert_eq!(pin_rows.len(), 2);
        for row in &pin_rows {
            assert_eq!(row.count, 12);
            assert!(
                row.description.contains("Machined round"),
                "{}",
                row.description
            );
        }

        let emissions = socket_model_emissions(&document, board, part, definition, &definitions)
            .expect("emissions");
        assert_eq!(emissions.len(), 4);
        for emission in &emissions {
            assert!(
                emission
                    .form
                    .contains("(model \"${KIPRJMOD}/models/parametric/")
            );
            assert!(emission.form.contains("(offset (xyz 0 0 0))"));
        }
    }

    #[test]
    fn socketed_export_adds_models_with_identical_pads_nets_and_copper() {
        let mut socketed = placed_part("mcu-def");
        socketed.set_socket_kind(Some(ASSEMBLY));
        let socketed_doc = board_document(controller_definition(None, None), socketed);
        let direct_doc = board_document(controller_definition(None, None), placed_part("mcu-def"));

        let models =
            parametric_socket_models_for_board(&socketed_doc, &socketed_doc.boards[0].id).unwrap();
        let paths = models
            .iter()
            .enumerate()
            .map(|(i, model)| (model.asset_id.clone(), format!("models/{i}.stl")))
            .collect();
        let archived = export_board(&socketed_doc, paths);
        assert_eq!(models.len(), 4);
        for i in 0..models.len() {
            assert!(archived.contains(&format!("${{KIPRJMOD}}/models/{i}.stl")));
        }
        assert!(!archived.contains("models/parametric/"));
        let socketed_board = export_board(&socketed_doc, BTreeMap::new());
        let direct_board = export_board(&direct_doc, BTreeMap::new());
        assert_eq!(
            socketed_board.matches("(model ").count(),
            4,
            "one PCB + one MCU model per row"
        );
        assert_eq!(direct_board.matches("(model ").count(), 0);
        assert_eq!(
            socketed_board.matches("(pad ").count(),
            direct_board.matches("(pad ").count(),
            "socket hardware adds zero pads"
        );
        assert_eq!(
            net_forms(&socketed_board),
            net_forms(&direct_board),
            "socket hardware adds zero nets"
        );

        let socketed_preview = preview_board(&socketed_doc);
        let direct_preview = preview_board(&direct_doc);
        assert_eq!(socketed_preview.models.len(), 4);
        assert!(direct_preview.models.is_empty());
        for model in &socketed_preview.models {
            assert!(is_parametric_socket_path(&model.path), "{}", model.path);
            assert_eq!(model.reference, "U1");
            assert_eq!(model.pose.at, Vec2 { x: 20.0, y: 10.0 });
        }
        assert_eq!(socketed_preview.surfaces, direct_preview.surfaces);
        assert_eq!(socketed_preview.holes, direct_preview.holes);
        assert_eq!(socketed_preview.contours, direct_preview.contours);
    }

    #[test]
    fn nonstandard_layouts_split_strips_and_gate_optional_groups() {
        // Asymmetric 10+12 rows plus an optional 3-pin extra: splits follow
        // contact gaps, and a depopulated optional group emits nothing.
        let row = |x: f64, id: &str, start: f64, count: usize| SocketContactGroup {
            id: id.into(),
            pad_ids: vec![],
            positions: (0..count)
                .map(|i| Vec2 {
                    x,
                    y: start + i as f64 * 2.54,
                })
                .collect(),
            pitch_mm: 2.54,
            orientation_deg: 90.0,
            spacing_mm: None,
            populated_count: count as u32,
            construction: SocketConstruction::Strip,
            requirement: SocketRequirement::Required,
        };
        let layout = SocketLayout {
            groups: vec![
                row(-7.62, "left", -11.43, 10),
                row(7.62, "right", -12.7, 12),
                SocketContactGroup {
                    id: "extra".into(),
                    pad_ids: vec![],
                    positions: vec![
                        Vec2 {
                            x: -5.08,
                            y: -10.16,
                        },
                        Vec2 {
                            x: -2.54,
                            y: -10.16,
                        },
                        Vec2 { x: 0.0, y: -10.16 },
                    ],
                    pitch_mm: 2.54,
                    orientation_deg: 0.0,
                    spacing_mm: None,
                    populated_count: 0,
                    construction: SocketConstruction::Strip,
                    requirement: SocketRequirement::Optional,
                },
            ],
        };
        layout.validate().expect("layout");
        let mut part = placed_part("mcu-def");
        part.set_socket_kind(Some(ASSEMBLY));
        let document = board_document(controller_definition(None, Some(layout)), part);
        let definitions = definitions_map(&document);
        let (board, part, definition) = (
            &document.boards[0],
            &document.parts[0],
            &document.definitions[0],
        );

        let pieces = socket_hardware_pieces(&document, board, part, definition, &definitions)
            .expect("pieces");
        assert!(
            pieces.iter().all(|piece| piece.group_id != "extra"),
            "depopulated optional groups emit no hardware"
        );
        let left_pins = pieces
            .iter()
            .find(|piece| piece.group_id == "left" && piece.kind == SocketHardwareKind::McuPin)
            .expect("left pins");
        assert_eq!(left_pins.count, 10);
        let bom =
            mounting_bom_items(&document, board, part, definition, &definitions).expect("bom");
        let left_strip = bom
            .iter()
            .find(|item| item.group_id == "left" && item.kind == SocketHardwareKind::PcbStrip)
            .expect("left strip");
        assert!((left_strip.length_mm.expect("length") - 25.4).abs() < 1e-9);

        // Opting the extra group in populates it; a gapped row splits.
        let mut document = document.clone();
        let profile = document.definitions[0]
            .mechanical_profile
            .as_mut()
            .expect("profile");
        let layout = profile.socket_layout.as_mut().expect("layout");
        layout.groups[2].populated_count = 3;
        layout.groups[0].positions[5].y += 5.08;
        layout.validate().expect("edited layout");
        let definitions = definitions_map(&document);
        let (board, part, definition) = (
            &document.boards[0],
            &document.parts[0],
            &document.definitions[0],
        );
        let pieces = socket_hardware_pieces(&document, board, part, definition, &definitions)
            .expect("pieces");
        assert!(
            pieces.iter().any(|piece| piece.group_id == "extra"
                && piece.kind == SocketHardwareKind::McuPin
                && piece.count == 3),
            "opted-in extras populate"
        );
        let left_strips: Vec<_> = pieces
            .iter()
            .filter(|piece| piece.group_id == "left" && piece.kind == SocketHardwareKind::PcbStrip)
            .collect();
        assert_eq!(
            left_strips.len(),
            2,
            "a 5.08 gap splits one row into two strips"
        );
        let bom =
            mounting_bom_items(&document, board, part, definition, &definitions).expect("bom");
        let left_strip = bom
            .iter()
            .find(|item| item.group_id == "left" && item.kind == SocketHardwareKind::PcbStrip)
            .expect("left strip");
        assert_eq!(left_strip.count, 2);
    }

    #[test]
    fn oblique_rows_keep_oriented_housings_carriers_and_lengths() {
        const OBLIQUE: SocketKind = SocketKind::Assembly {
            pcb: PcbSocketPreset::LowProfile45,
            mcu_pin: McuPinPreset::SquareHeaderPin,
        };
        // Asymmetric 30-degree rows over non-zero origins: 6 continuous plus
        // a gapped 2+2, with 0/90-degree axis controls.
        let angled = |id: &str, ox: f64, oy: f64, count: usize, gap_after: Option<usize>| {
            let (sin, cos) = 30.0_f64.to_radians().sin_cos();
            let mut positions = Vec::new();
            let mut shift = 0.0;
            for i in 0..count {
                if Some(i) == gap_after {
                    shift += 2.0 * 2.54;
                }
                let along = i as f64 * 2.54 + shift;
                positions.push(Vec2 {
                    x: ox + cos * along,
                    y: oy + sin * along,
                });
            }
            SocketContactGroup {
                id: id.into(),
                pad_ids: vec![],
                positions,
                pitch_mm: 2.54,
                orientation_deg: 30.0,
                spacing_mm: None,
                populated_count: count as u32,
                construction: SocketConstruction::Strip,
                requirement: SocketRequirement::Required,
            }
        };
        let axis = |id: &str, ox: f64, oy: f64, orientation_deg: f64| {
            let (sin, cos) = orientation_deg.to_radians().sin_cos();
            SocketContactGroup {
                id: id.into(),
                pad_ids: vec![],
                positions: (0..3)
                    .map(|i| Vec2 {
                        x: ox + cos * i as f64 * 2.54,
                        y: oy + sin * i as f64 * 2.54,
                    })
                    .collect(),
                pitch_mm: 2.54,
                orientation_deg,
                spacing_mm: None,
                populated_count: 3,
                construction: SocketConstruction::Strip,
                requirement: SocketRequirement::Required,
            }
        };
        let layout = SocketLayout {
            groups: vec![
                angled("diag_a", 3.0, -5.0, 6, None),
                angled("diag_b", -9.0, 4.0, 4, Some(2)),
                axis("horiz", -4.0, 8.0, 0.0),
                axis("vert", 6.0, -9.0, 90.0),
            ],
        };
        layout.validate().expect("layout");
        let mut part = placed_part("mcu-def");
        part.set_socket_kind(Some(OBLIQUE));
        let document = board_document(controller_definition(None, Some(layout)), part);
        let definitions = definitions_map(&document);
        let (board, part, definition) = (
            &document.boards[0],
            &document.parts[0],
            &document.definitions[0],
        );

        let pieces = socket_hardware_pieces(&document, board, part, definition, &definitions)
            .expect("pieces");
        let strips = |group: &str, kind: SocketHardwareKind| {
            pieces
                .iter()
                .filter(|piece| piece.group_id == group && piece.kind == kind)
                .collect::<Vec<_>>()
        };
        // Continuous oblique housing + carrier: oriented quads, never rects,
        // with the true 6 x 2.54 along-row length (an axis box would read
        // ~14.5 mm instead of 15.24 mm).
        for kind in [SocketHardwareKind::PcbStrip, SocketHardwareKind::McuCarrier] {
            let found = strips("diag_a", kind);
            assert_eq!(found.len(), 1);
            let outline = found[0].polygon.as_ref().expect("oriented polygon");
            assert!(found[0].rect.is_none());
            assert_eq!(outline.len(), 4);
            assert!(
                (outline[0].x - outline[1].x).abs() > 1.0
                    && (outline[0].y - outline[1].y).abs() > 1.0,
                "first edge runs diagonally: {outline:?}"
            );
            let mut edges: Vec<f64> = outline
                .iter()
                .chain(outline.first())
                .collect::<Vec<_>>()
                .windows(2)
                .map(|edge| (edge[1].x - edge[0].x).hypot(edge[1].y - edge[0].y))
                .collect();
            edges.sort_by(f64::total_cmp);
            assert!((edges[0] - 2.54).abs() < 1e-6, "{edges:?}");
            assert!((edges[3] - 15.24).abs() < 1e-6, "{edges:?}");
            assert!((found[0].housing_length_mm().expect("length") - 15.24).abs() < 1e-6);
        }
        // The gapped oblique row splits into two 2 x 2.54 segments.
        assert_eq!(strips("diag_b", SocketHardwareKind::PcbStrip).len(), 2);
        assert_eq!(strips("diag_b", SocketHardwareKind::McuCarrier).len(), 2);

        // Axis controls preserve the upstream footprints verbatim.
        let mount = resolve_mount(&document, board, part, definition, &definitions).unwrap();
        for group_id in ["horiz", "vert"] {
            let resolved = mount
                .groups()
                .iter()
                .find(|group| group.id == group_id)
                .expect("resolved group");
            let found = strips(group_id, SocketHardwareKind::PcbStrip);
            assert_eq!(found.len(), 1);
            assert_eq!(
                found[0].polygon.as_ref().expect("polygon"),
                &resolved.housing_footprint[0]
            );
            assert!((found[0].housing_length_mm().expect("length") - 7.62).abs() < 1e-9);
        }

        let bom =
            mounting_bom_items(&document, board, part, definition, &definitions).expect("bom");
        let bom_len = |group: &str, kind: SocketHardwareKind| {
            bom.iter()
                .find(|item| item.group_id == group && item.kind == kind)
                .expect("bom row")
        };
        assert!(
            (bom_len("diag_a", SocketHardwareKind::PcbStrip)
                .length_mm
                .expect("length")
                - 15.24)
                .abs()
                < 1e-6
        );
        let split = bom_len("diag_b", SocketHardwareKind::PcbStrip);
        assert_eq!(split.count, 2);
        assert!((split.length_mm.expect("length") - 10.16).abs() < 1e-6);
        let split_carrier = bom_len("diag_b", SocketHardwareKind::McuCarrier);
        assert_eq!(split_carrier.count, 2);
        assert!((split_carrier.length_mm.expect("length") - 10.16).abs() < 1e-6);

        // Emissions carry the oriented outlines verbatim with face-relative
        // spans (4.5 standoff: 1.96 housing below a 2.54 carrier at 1.96).
        let emissions = socket_model_emissions(&document, board, part, definition, &definitions)
            .expect("emissions");
        assert_eq!(emissions.len(), 8);
        for (owner, kind, spans) in [
            (
                SocketHardwareOwner::Pcb,
                SocketHardwareKind::PcbStrip,
                (0.0, 1.96),
            ),
            (
                SocketHardwareOwner::Mcu,
                SocketHardwareKind::McuCarrier,
                (1.96, 2.54),
            ),
        ] {
            let emission = emissions
                .iter()
                .find(|emission| emission.group_id == "diag_a" && emission.owner == owner)
                .expect("emission");
            let decoded = decode_socket_spec(
                parametric_socket_spec_from_asset_id(&emission.asset_id).unwrap(),
            )
            .unwrap();
            assert_eq!(
                decoded.quads,
                vec![strips("diag_a", kind)[0].polygon.clone().expect("polygon")]
            );
            assert_eq!(decoded.quad_spans.len(), 1);
            assert!((decoded.quad_spans[0].0 - spans.0).abs() < 1e-9);
            assert!((decoded.quad_spans[0].1 - spans.1).abs() < 1e-9);
        }
    }

    #[test]
    fn back_side_and_stacked_mounts_keep_face_relative_hardware() {
        // Reverse (back-side) mounts mirror the board frame; face-relative
        // hardware spans stay identical.
        let mut back = placed_part("mcu-def");
        back.side = Side::Back;
        back.set_socket_kind(Some(ASSEMBLY));
        let document = board_document(controller_definition(None, None), back);
        let definitions = definitions_map(&document);
        let (board, part, definition) = (
            &document.boards[0],
            &document.parts[0],
            &document.definitions[0],
        );
        let pieces = socket_hardware_pieces(&document, board, part, definition, &definitions)
            .expect("pieces");
        assert_eq!(pieces.len(), 8);
        for piece in pieces
            .iter()
            .filter(|piece| piece.kind == SocketHardwareKind::PcbStrip)
        {
            assert_eq!((piece.z_mm, piece.height_mm), (0.0, 1.8));
        }

        // A stacked child resolves through its parent's standoff.
        let mut document = ProjectDoc::empty("doc", "Document");
        document.definitions.push(controller_definition(None, None));
        let mut child_definition = controller_definition(None, None);
        child_definition.id = "display-def".into();
        child_definition.name = "Display".into();
        child_definition.pads = vec![
            tht_pad("D0", "1", -2.54, -1.27),
            tht_pad("D1", "2", -2.54, 1.27),
            tht_pad("D2", "3", 2.54, -1.27),
            tht_pad("D3", "4", 2.54, 1.27),
        ];
        document.definitions.push(child_definition);
        let mut parent = placed_part("mcu-def");
        parent.set_socket_kind(Some(ASSEMBLY));
        document.parts.push(parent);
        let mut child = placed_part("display-def");
        child.id = "display".into();
        child.reference = "U2".into();
        child.set_socket_kind(Some(SocketKind::Assembly {
            pcb: PcbSocketPreset::LowProfile45,
            mcu_pin: McuPinPreset::SquareHeaderPin,
        }));
        child.set_stacked_on(Some(PartStackSpec {
            parent_part_id: "mcu".into(),
            clearance_z_mm: 1.0,
        }));
        document.parts.push(child);
        document.boards.push(Board {
            id: "board".into(),
            name: "Main board".into(),
            outline_ids: vec![],
            part_ids: vec!["mcu".into(), "display".into()],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        let definitions = definitions_map(&document);
        let board = &document.boards[0];
        let child = &document.parts[1];
        let child_definition = &document.definitions[1];
        let mount = resolve_mount(&document, board, child, child_definition, &definitions).unwrap();
        assert!(mount.support_face_z() > 1.0);
        for emission in
            socket_model_emissions(&document, board, child, child_definition, &definitions).unwrap()
        {
            let spec = decode_socket_spec(
                parametric_socket_spec_from_asset_id(&emission.asset_id).unwrap(),
            )
            .unwrap();
            let base = match emission.owner {
                SocketHardwareOwner::Pcb => spec.quad_spans[0].0,
                SocketHardwareOwner::Mcu => spec.pin_span.unwrap().0,
            };
            assert!((base - mount.support_face_z()).abs() < 1e-6);
        }
        let pieces =
            socket_hardware_pieces(&document, board, child, child_definition, &definitions)
                .expect("stacked pieces");
        assert!(
            pieces.len() >= 6,
            "stacked child resolves its own socket: {pieces:#?}"
        );
        assert!(
            pieces
                .iter()
                .any(|piece| piece.kind == SocketHardwareKind::McuCarrier),
            "square headers retain their carrier: {pieces:#?}"
        );
        for piece in pieces
            .iter()
            .filter(|piece| piece.kind == SocketHardwareKind::PcbStrip)
        {
            // The retained 2.54 mm carrier tiles the seating side, so the 4.5
            // mm standoff leaves 1.96 mm of PCB housing (mirrors occupancy).
            assert!((piece.z_mm - 0.0).abs() < 1e-9);
            assert!((piece.height_mm - 1.96).abs() < 1e-9, "{}", piece.height_mm);
        }
        for piece in pieces
            .iter()
            .filter(|piece| piece.kind == SocketHardwareKind::McuCarrier)
        {
            assert!((piece.z_mm - 1.96).abs() < 1e-9, "{}", piece.z_mm);
            assert!((piece.height_mm - 2.54).abs() < 1e-9);
        }
    }

    #[test]
    fn legacy_disabled_and_direct_sockets_emit_no_hardware() {
        // Legacy datums resolve with zero invented hardware.
        let legacy = [
            SocketKind::MillMaxLow,
            SocketKind::PinHeader,
            SocketKind::Custom { height_mm: 3.5 },
        ];
        for socket in legacy {
            let document = board_document(
                controller_definition(Some(socket), None),
                placed_part("mcu-def"),
            );
            let definitions = definitions_map(&document);
            let (board, part, definition) = (
                &document.boards[0],
                &document.parts[0],
                &document.definitions[0],
            );
            assert!(
                socket_hardware_pieces(&document, board, part, definition, &definitions)
                    .expect("pieces")
                    .is_empty()
            );
            assert!(
                socket_model_emissions(&document, board, part, definition, &definitions)
                    .expect("emissions")
                    .is_empty()
            );
            assert!(
                !export_board(&document, BTreeMap::new()).contains("models/parametric"),
                "legacy {socket:?} exports no socket models"
            );
        }

        // Explicitly disabled models stay disabled even when socketed.
        let mut definition = controller_definition(None, None);
        definition.models = Some(vec![]);
        let mut part = placed_part("mcu-def");
        part.set_socket_kind(Some(ASSEMBLY));
        let document = board_document(definition, part);
        let definitions = definitions_map(&document);
        let (board, part, definition) = (
            &document.boards[0],
            &document.parts[0],
            &document.definitions[0],
        );
        assert!(
            socket_hardware_pieces(&document, board, part, definition, &definitions)
                .expect("pieces")
                .is_empty()
        );
        assert!(
            socket_model_emissions(&document, board, part, definition, &definitions)
                .expect("emissions")
                .is_empty()
        );
        assert!(!export_board(&document, BTreeMap::new()).contains("(model "));
        // Hiding visuals never erases the physical mounting BOM of an
        // explicitly selected assembly.
        let bom =
            mounting_bom_items(&document, board, part, definition, &definitions).expect("bom");
        assert_eq!(bom.len(), 8);
        assert!(
            bom.iter()
                .any(|item| item.kind == SocketHardwareKind::PcbStrip
                    && (item.length_mm.expect("length") - 30.48).abs() < 1e-9)
        );

        // Explicit Direct overrides a socketed definition default to zero.
        let mut part = placed_part("mcu-def");
        part.set_socket_kind(Some(SocketKind::Direct));
        let document = board_document(controller_definition(Some(ASSEMBLY), None), part);
        let definitions = definitions_map(&document);
        let (board, part, definition) = (
            &document.boards[0],
            &document.parts[0],
            &document.definitions[0],
        );
        assert!(
            socket_model_emissions(&document, board, part, definition, &definitions)
                .expect("emissions")
                .is_empty()
        );
    }

    #[test]
    fn explicit_model_transforms_survive_socket_appends() {
        let mut definition = controller_definition(None, None);
        definition.models = Some(vec![PartModel {
            asset_id: "mcu".into(),
            offset: Vec3 {
                x: 1.0,
                y: 2.0,
                z: 3.0,
            },
            rotation: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 90.0,
            },
            scale: Vec3 {
                x: 1.0,
                y: 1.0,
                z: 1.0,
            },
        }]);
        let mut part = placed_part("mcu-def");
        part.set_socket_kind(Some(ASSEMBLY));
        let document = board_document(definition, part);
        let board = export_board(
            &document,
            BTreeMap::from([("mcu".into(), "models/mcu.step".into())]),
        );
        // KiCad negates footprint Y on offsets and Z on rotations.
        assert!(
            board.contains("(model \"${KIPRJMOD}/models/mcu.step\" (offset (xyz 1 -2 3))"),
            "explicit model transform preserved"
        );
        assert!(board.contains("(rotate (xyz 0 0 -90))"));
        assert_eq!(board.matches("models/parametric/").count(), 4);
    }

    #[test]
    fn generated_footprints_socket_only_the_primary_form() {
        // Generator-declared ceoloide groups resolve without rendering; helper
        // footprints from the same job never duplicate the hardware.
        let mut definition = controller_definition(None, None);
        definition.pads = vec![];
        definition.generator = Some(PartGenerator {
            source: "ceoloide/mcu_nice_nano".into(),
            version: "1".into(),
            parameters: BTreeMap::new(),
        });
        let mut part = placed_part("mcu-def");
        part.set_socket_kind(Some(ASSEMBLY));
        let document = board_document(definition, part);
        let definitions = definitions_map(&document);
        let board = &document.boards[0];
        let part = &document.parts[0];
        let definition = &document.definitions[0];
        let emissions = socket_model_emissions(&document, board, part, definition, &definitions)
            .expect("emissions");
        assert_eq!(emissions.len(), 4, "declared 2x12 groups resolve");

        let mut out = BoardPartOutputs {
            footprints: vec![],
            generated_objects: vec![],
            traces: vec![],
            vias: vec![],
        };
        let model_paths = BTreeMap::new();
        let context = PartEmitContext {
            document: &document,
            board,
            definitions: &definitions,
            model_paths: &model_paths,
        };
        emit_generated_part(
            &[
                "(footprint \"mcu\" (layer \"F.Cu\") (at 20 10))".to_owned(),
                "(footprint \"helper\" (layer \"F.Cu\") (at 0 0))".to_owned(),
            ],
            part,
            definition,
            &context,
            &mut out,
        )
        .expect("emit");
        assert_eq!(out.footprints.len(), 2);
        assert_eq!(out.footprints[0].matches("models/parametric/").count(), 4);
        assert!(
            !out.footprints[1].contains("models/parametric"),
            "helper footprints stay clean"
        );
    }

    #[test]
    fn invalid_layouts_fail_closed_without_partial_hardware() {
        let layout = SocketLayout {
            groups: vec![SocketContactGroup {
                id: "left".into(),
                pad_ids: vec![],
                positions: vec![Vec2 { x: 0.0, y: 0.0 }],
                pitch_mm: 2.54,
                orientation_deg: 90.0,
                spacing_mm: None,
                populated_count: 7,
                construction: SocketConstruction::Strip,
                requirement: SocketRequirement::Required,
            }],
        };
        let mut part = placed_part("mcu-def");
        part.set_socket_kind(Some(ASSEMBLY));
        let document = board_document(controller_definition(None, Some(layout)), part);
        let definitions = definitions_map(&document);
        let (board, part, definition) = (
            &document.boards[0],
            &document.parts[0],
            &document.definitions[0],
        );
        assert!(socket_hardware_pieces(&document, board, part, definition, &definitions).is_err());
        assert!(socket_model_emissions(&document, board, part, definition, &definitions).is_err());
        assert!(
            mounting_bom_for_board(&document, "board").is_err(),
            "board BOM fails closed too"
        );
    }
}
