//! Part Z-stack resolution: nominal heights, stacking offsets, and synthesized volumes.
use super::super::keepouts::Band;
use super::*;

/// Declared top-face interfaces for one part: authored `definition.top_interfaces`
/// win; generator-backed definitions that predate the metadata fall back to the
/// live footprint registry with merged (definition + part-override) parameters.
pub fn resolve_top_interfaces(part: &Part, definition: &PartDefinition) -> Vec<TopInterface> {
    if !definition.top_interfaces.is_empty() {
        return definition.top_interfaces.clone();
    }
    let Some(generator) = definition.generator.as_ref() else {
        return Vec::new();
    };
    let mut parameters = generator.parameters.clone();
    if let Some(overrides) = &part.generator_parameters {
        parameters.extend(
            overrides
                .iter()
                .map(|(name, value)| (name.clone(), value.clone())),
        );
    }
    boardstudio_footprints::registry::top_interfaces(&generator.source, &parameters)
}

pub fn nominal_part_height_mm(part: &Part, definition: &PartDefinition) -> Option<f64> {
    fn highest_top(bands: impl Iterator<Item = (f64, f64)>) -> Option<f64> {
        bands
            .filter(|(bottom, height)| bottom.is_finite() && height.is_finite() && *height > 0.0)
            .map(|(bottom, height)| bottom + height)
            .filter(|top| top.is_finite() && *top > 0.0)
            .reduce(f64::max)
    }

    let top_interfaces = resolve_top_interfaces(part, definition);
    highest_top(top_interfaces.iter().map(|i| (i.z_bottom, i.height)))
        // The MCU body height excludes the plug and fit space in its USB port interface.
        .or_else(|| {
            (crate::mechanical::ports::is_controller(definition)
                || definition.kind == PartKind::Controller)
                .then_some(4.8)
        })
        .or_else(|| {
            let ports = if !definition.port_interfaces.is_empty() {
                std::borrow::Cow::Borrowed(definition.port_interfaces.as_slice())
            } else {
                std::borrow::Cow::Owned(crate::mechanical::ports::registry_port_interfaces(
                    part, definition,
                ))
            };
            highest_top(ports.iter().map(|i| (i.z_bottom, i.height)))
        })
        .or_else(|| {
            let source = definition.generator.as_ref()?.source.as_str();
            match source {
                // EC11/EC12 rotary encoder body (6.5 mm) extends above MX/Choc switch plates.
                "ceoloide/rotary_encoder_ec11_ec12" => Some(6.5),
                // Horizontal JST-PH 2-pin shrouded header (S2B-PH-K) height is 4.5 mm.
                "ceoloide/battery_connector_jst_ph_2" => Some(4.5),
                _ => None,
            }
        })
        .or_else(|| {
            let volumes = definition
                .mechanical_profile
                .as_ref()?
                .clearance_volumes
                .as_ref()?;
            highest_top(volumes.iter().map(|v| (v.z, v.height)))
        })
}

/// Return the length-prefixed mirror namespace of a projected standalone part.
fn mirrored_part_prefix(id: &str) -> Option<&str> {
    let (length, rest) = id.split_once('/')?;
    let after_pair = rest.get(length.parse::<usize>().ok()?..)?;
    let source = after_pair.strip_prefix("/part/")?;
    id.get(..id.len() - source.len())
}

pub fn is_mirrored_part_id(id: &str) -> bool {
    mirrored_part_prefix(id).is_some()
}

/// Effective socket for one placement (validate-before-use).
///
/// Part `properties["socket"]` wins, else the definition default, else `Direct`
/// (0.0 mm, no hardware). Explicit `Direct` overrides a socketed definition to
/// zero without hardware; legacy variants keep exact Z datums.
pub fn effective_socket_kind(
    part: &Part,
    definition: &PartDefinition,
) -> Result<SocketKind, String> {
    if let Some(socket) = part.socket_kind() {
        socket
            .validate()
            .map_err(|reason| format!("Part {}: {reason}", part.id))?;
        return Ok(socket);
    }
    if part
        .properties
        .as_ref()
        .is_some_and(|properties| properties.contains_key("socket"))
    {
        return Err(format!(
            "Part {} has an invalid socket specification.",
            part.id
        ));
    }
    if let Some(socket) = definition.socket_kind() {
        socket
            .validate()
            .map_err(|reason| format!("Part {}: {reason}", part.id))?;
        return Ok(socket);
    }
    Ok(SocketKind::Direct)
}

pub fn part_z_offset_mm(
    document: &ProjectDoc,
    board_id: &str,
    part: &Part,
    definitions: &HashMap<&str, &PartDefinition>,
) -> Result<f64, String> {
    let mut current = part;
    let mut layers: Vec<(&str, &Part, f64, f64)> = Vec::new();
    let base = loop {
        if let Some(start) = layers.iter().position(|(id, ..)| *id == current.id) {
            let cycle: Vec<_> = layers[start..]
                .iter()
                .map(|(id, ..)| *id)
                .chain(std::iter::once(current.id.as_str()))
                .collect();
            return Err(format!("Part stack cycle: {}.", cycle.join(" -> ")));
        }
        let has_property = |key| {
            current
                .properties
                .as_ref()
                .is_some_and(|p| p.contains_key(key))
        };
        // Single socket source: part override, definition default, else Direct.
        // Missing definitions (deleted library entries) resolve part-only.
        let standoff = match definitions.get(current.definition_id.as_str()) {
            Some(definition) => effective_socket_kind(current, definition)?.standoff_height_mm(),
            None => match current.socket_kind() {
                Some(socket) => {
                    socket
                        .validate()
                        .map_err(|reason| format!("Part {}: {reason}", current.id))?;
                    socket.standoff_height_mm()
                }
                None if has_property("socket") => {
                    return Err(format!(
                        "Part {} has an invalid socket specification.",
                        current.id
                    ));
                }
                None => 0.0,
            },
        };
        let Some(stack) = current.stacked_on() else {
            if has_property("stackedOn") {
                return Err(format!(
                    "Part {} has an invalid stacking specification.",
                    current.id
                ));
            }
            break standoff;
        };
        stack
            .validate()
            .map_err(|reason| format!("Part {}: {reason}", current.id))?;
        let board = document.boards.iter().find(|board| board.id == board_id);
        let on_board = |id: &str| {
            board
                .filter(|board| board.part_ids.iter().any(|part_id| part_id == id))
                .and_then(|_| document.parts.iter().find(|part| part.id == id))
        };
        // On a board containing both halves, prefer the parent in the child's mirror namespace.
        let parent = mirrored_part_prefix(&current.id)
            .and_then(|prefix| on_board(&format!("{prefix}{}", stack.parent_part_id)))
            .or_else(|| on_board(&stack.parent_part_id))
            .ok_or_else(|| {
                format!(
                    "Part {} has missing stack parent {} on board {board_id}.",
                    current.id, stack.parent_part_id
                )
            })?;
        let current_band = definitions
            .get(current.definition_id.as_str())
            .map(|def| crate::mechanical::keepouts::component_band(current, def));
        let parent_band = definitions
            .get(parent.definition_id.as_str())
            .map(|def| crate::mechanical::keepouts::component_band(parent, def));
        if let (Some(cb), Some(pb)) = (current_band, parent_band)
            && cb != pb
        {
            return Err(format!(
                "Part {} cannot stack on parent {} on the opposite PCB face.",
                current.id, parent.id
            ));
        }
        layers.push((&current.id, parent, stack.clearance_z_mm, standoff));
        current = parent;
    };
    let offset =
        layers
            .into_iter()
            .rev()
            .try_fold(base, |offset, (_, parent, gap, standoff)| {
                let height = definitions
                    .get(parent.definition_id.as_str())
                    .and_then(|definition| nominal_part_height_mm(parent, definition))
                    .ok_or_else(|| format!("Stack parent {} has no nominal height.", parent.id))?;
                Ok::<_, String>(offset + height + gap + standoff)
            })?;
    if offset.is_finite() {
        Ok(offset)
    } else {
        Err(format!("Part {} has a non-finite stack height.", part.id))
    }
}

pub fn synthesized_component_volume(
    part: &Part,
    definition: &PartDefinition,
    pcb_thickness: f64,
    offset: f64,
) -> Option<CaseOpening> {
    let height = nominal_part_height_mm(part, definition)?;
    let top_interfaces = resolve_top_interfaces(part, definition);
    let mut local_points: Vec<Vec2> = top_interfaces
        .iter()
        .filter(|interface| crate::geometry2d::is_finite_polygon(&interface.body))
        .flat_map(|interface| interface.body.iter().copied())
        .collect();
    let courtyard = definition.effective_courtyard(part.keycap);
    let points = if !local_points.is_empty() {
        if crate::geometry2d::is_finite_polygon(&courtyard.points) {
            local_points.extend(courtyard.points.iter().copied());
        }
        crate::mechanical::profiles::transform_part_points(
            part,
            &crate::geometry2d::convex_hull(local_points),
        )
    } else if crate::geometry2d::is_finite_polygon(&courtyard.points) {
        crate::mechanical::profiles::transform_part_points(part, &courtyard.points)
    } else {
        return None;
    };
    let z = match crate::mechanical::keepouts::component_band(part, definition) {
        Band::PcbTop => offset,
        Band::PcbBottom => -pcb_thickness - offset - height,
    };
    (crate::geometry2d::is_finite_polygon(&points) && z.is_finite() && (z + height).is_finite())
        .then_some(CaseOpening { points, z, height })
}

#[cfg(test)]
mod tests {
    use super::part_z_offset_mm;
    use crate::model::{PartDefinition, PartKind, SocketKind};
    use crate::test_support::{part_at, switch_document};

    #[test]
    fn definition_socket_kind_supplies_default_standoff_when_part_is_unset() {
        let mut doc = switch_document(vec![part_at("mcu", "mcu-def", 0.0, 0.0)], vec![]);
        doc.definitions.push(PartDefinition {
            hardware_profile: None,
            input_profile: None,
            id: "mcu-def".into(),
            name: "MCU".into(),
            kind: PartKind::Controller,
            keycap: None,
            envelope_source: None,
            kicad_source: None,
            terminals: Default::default(),
            matrix_terminals: None,
            envelope_notice: None,
            courtyard: vec![],
            pads: vec![],
            models: None,
            generator: None,
            mechanical_profile: Some(crate::model::MechanicalPartProfile {
                source_geometry: None,
                pcb_holes: None,
                clearance_volumes: None,
                openings: None,
                clearances: None,
                supported_thickness: None,
                switch_family: None,
                socket: Some(SocketKind::PinHeader),
                socket_layout: None,
                underside_purpose: None,
                definition_id: "mcu-def".into(),
                source: "Parts library".into(),
                cutouts: vec![],
                plate_to_pcb: 0.0,
            }),
            port_interfaces: vec![],
            mounting_tabs: vec![],
            top_interfaces: vec![],
        });
        let defs: std::collections::HashMap<_, _> =
            doc.definitions.iter().map(|d| (d.id.as_str(), d)).collect();
        let offset = part_z_offset_mm(&doc, "board", &doc.parts[0], &defs).unwrap();
        assert!((offset - 5.0).abs() < 1e-9);
    }
}
