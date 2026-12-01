//! Outline preparation: placement geometry, automatic battery, gasket board outline.
use super::*;

pub(super) struct PlacementGeometry {
    pub(super) keepouts: KeepoutMap,
    pub(super) part_geometry: PartGeometry,
    pub(super) part_volume_count: usize,
    pub(super) modules: ModuleResolution,
    pub(super) auto_openings: Vec<ports::AutoPort>,
    pub(super) floor_z: f64,
}

/// Read-time settings use the same fixed interfaces as construction. This stops
/// after ports and battery placement, before resolving any pair-linked gaskets.
pub(super) fn preview_automatic_battery(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    contours: &[Contour],
) -> Option<MechanicalBattery> {
    if contours.is_empty() {
        return None;
    }
    let stage = resolve_profiles(document, config);
    let (config, incompatible_switches) = stage.as_ref().map_or((config, Vec::new()), |stage| {
        (&stage.config, stage.incompatible_switches.clone())
    });
    let mut resolver = MechanicalResolver {
        document,
        config,
        result: empty_assembly(document.revision, contours),
    };
    let frame = resolver.resolve_frame_contours(contours);
    let board = resolver.validate_base_inputs(contours, incompatible_switches)?;
    let geometry = resolver.prepare_placement(board, contours, &frame);
    placement::battery(config, contours, &geometry.keepouts)
}

pub(super) fn gasket_board_outline(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    board: &Board,
) -> Result<Option<crate::geometry::ResolvedBoardOutline>, String> {
    let tabbed = document.definitions.iter().any(|definition| {
        (!definition.mounting_tabs.is_empty()
            || definition
                .generator
                .as_ref()
                .is_some_and(|g| g.source == "boardstudio/gasket_tab"))
            && document.parts.iter().any(|part| {
                part.definition_id == definition.id
                    && board.part_ids.contains(&part.id)
                    && !part.is_visual_only()
            })
    });
    let pcb_features = tabbed
        || document
            .flex_slots
            .get(&board.id)
            .is_some_and(|slots| !slots.is_empty());
    let pcb_carrier = matches!(
        config.architecture,
        Some(EnclosureArchitecture::Gasket {
            carrier: GasketCarrier::Pcb,
            ..
        })
    );
    if !pcb_features && !pcb_carrier {
        return Ok(None);
    }

    let flipped = document.physical_instance_id.as_ref().is_some_and(|id| {
        document
            .hardware
            .iter()
            .flat_map(|hardware| &hardware.instances)
            .any(|instance| &instance.id == id && instance.flipped)
    });
    // The outline sources remain canonical in effective documents while the
    // physical half's parts have already been reflected.
    let canonical;
    let source = if flipped {
        canonical = {
            let mut copy = document.clone();
            inputs::mirror_document_parts(&mut copy, document, &board.id);
            copy
        };
        &canonical
    } else {
        document
    };
    let (cache, _, _) = crate::geometry::outlines(source, None, &[]);
    let mut outline = match crate::geometry::resolve_board_outline(source, &cache, &board.id) {
        Ok(outline) if !outline.board_contours.is_empty() => outline,
        Ok(_) | Err(_) if !pcb_features => return Ok(None),
        Ok(_) => return Err("PCB tabs and flex slots need a resolved base board outline.".into()),
        Err(message) => return Err(message),
    };
    let authored_tabs =
        boardstudio_core_kernel::outline_versions::active_version(source, &board.id)
            .is_some_and(|version| version.ownership.is_fixed())
            && outline.resolved_mounting_tabs.iter().any(|tab| {
                tab.contact_pads.iter().any(|pad| {
                    crate::geometry2d::polygon_within_contours(
                        &pad.points,
                        &outline.base_board_contours,
                    )
                })
            });
    if flipped {
        outline.board_contours = inputs::mirror_contours(outline.board_contours);
        outline.base_board_contours = inputs::mirror_contours(outline.base_board_contours);
    }
    if authored_tabs || (pcb_features && outline.base_board_contours == outline.board_contours) {
        // Fixed fabrication geometry can already contain the ears and slots.
        // Use a part envelope that excludes PCB tab providers in that case.
        outline.base_board_contours = inputs::fallback_case_contours(document, &board.id);
        if outline.base_board_contours.is_empty()
            && !matches!(
                config.architecture,
                Some(EnclosureArchitecture::Gasket {
                    plate_mode: PlateMode::Plateless,
                    ..
                })
            )
        {
            return Err("The switch plate needs a base board outline or part envelope independent of PCB tabs and flex slots.".into());
        }
    }
    Ok(Some(outline))
}
