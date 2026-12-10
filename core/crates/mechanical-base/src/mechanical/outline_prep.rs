//! Outline preparation: placement geometry, automatic battery, gasket board outline.
use super::inputs;
use super::keepouts::{self, KeepoutMap};
use super::part_geometry::PartGeometry;
use super::placement;
use super::ports;
use super::profiles::empty_assembly;
use super::stack::resolve_profiles;
use super::types::MechanicalResolver;
use crate::model::*;

use std::borrow::Cow;

pub struct PlacementGeometry {
    pub keepouts: KeepoutMap,
    pub part_geometry: PartGeometry,
    pub part_volume_count: usize,
    pub modules: ModuleResolution,
    pub auto_openings: Vec<ports::AutoPort>,
    pub floor_z: f64,
}

/// Read-time settings use the same fixed interfaces as construction. This stops
/// after ports and battery placement, before resolving any pair-linked gaskets.
///
/// `fit` searches one requested size; `None` tries the automatic reference cells.
pub fn preview_automatic_battery(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    contours: &[Contour],
    fit: Option<&placement::BatteryFit>,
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
    let board = resolver.validate_base_inputs(contours, incompatible_switches)?;
    // Search the outline resolution validates against: the tabbed PCB outline,
    // bounded by its base board outline.
    let outline = gasket_board_outline(document, config, board, None)
        .ok()
        .flatten();
    let (contours, base) = outline.as_ref().map_or((contours, None), |outline| {
        let base = outline.base_board_contours.as_ref();
        (
            outline.board_contours.as_ref(),
            (!base.is_empty()).then_some(base),
        )
    });
    let frame = resolver.resolve_frame_contours(contours);
    let geometry = resolver.prepare_placement(board, contours, &frame);
    match fit {
        Some(fit) => placement::battery_fit(config, contours, base, &geometry.keepouts, fit),
        None => placement::battery(config, contours, base, &geometry.keepouts),
    }
}

pub struct GasketBoardOutline<'a> {
    pub base_board_contours: Cow<'a, [Contour]>,
    pub board_contours: Cow<'a, [Contour]>,
}

pub fn gasket_board_outline<'a>(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    board: &Board,
    accepted: Option<(&'a CaseOutlineProjection, &'a [Contour])>,
) -> Result<Option<GasketBoardOutline<'a>>, String> {
    let tabbed = document.definitions.iter().any(|definition| {
        super::gasket::is_gasket_tab_definition(definition)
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

    let flipped = document.physical_instance_id.as_deref().is_some_and(|id| {
        document
            .hardware
            .as_ref()
            .is_some_and(|hardware| hardware.is_flipped(id))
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
    let resolved = match accepted.filter(|_| !flipped) {
        Some((CaseOutlineProjection::Unchanged, contours)) => Ok((
            Cow::Borrowed(contours),
            Cow::Borrowed(contours),
            Cow::Borrowed(&[][..]),
        )),
        Some((CaseOutlineProjection::PcbFeatures(outline), contours)) => Ok((
            Cow::Borrowed(outline.base_contours.as_deref().unwrap_or(contours)),
            Cow::Borrowed(contours),
            Cow::Borrowed(outline.mounting_tabs.as_slice()),
        )),
        Some((CaseOutlineProjection::Failed(message), _)) => Err(message.to_string()),
        None => crate::geometry::resolve_board_outline_direct(source, &board.id).map(|outline| {
            (
                Cow::Owned(outline.base_board_contours),
                Cow::Owned(outline.board_contours),
                Cow::Owned(outline.resolved_mounting_tabs),
            )
        }),
    };
    let (mut base, mut contours, tabs) = match resolved {
        Ok(outline) if !outline.1.is_empty() => outline,
        Ok(_) | Err(_) if !pcb_features => return Ok(None),
        Ok(_) => return Err("PCB tabs and flex slots need a resolved base board outline.".into()),
        Err(message) => return Err(message),
    };
    let authored_tabs =
        boardstudio_core_kernel::outline_versions::active_version(source, &board.id)
            .is_some_and(|version| version.ownership.is_fixed())
            && tabs.iter().any(|tab| {
                tab.contact_pads
                    .iter()
                    .any(|pad| crate::geometry2d::polygon_within_contours(&pad.points, &base))
            });
    if flipped {
        contours = Cow::Owned(inputs::mirror_contours(contours.into_owned()));
        base = Cow::Owned(inputs::mirror_contours(base.into_owned()));
    }
    if authored_tabs || (pcb_features && base == contours) {
        // Fixed fabrication geometry can already contain the ears and slots.
        // Use a part envelope that excludes PCB tab providers in that case.
        base = Cow::Owned(inputs::fallback_case_contours(document, &board.id));
        if base.is_empty()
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
    Ok(Some(GasketBoardOutline {
        base_board_contours: base,
        board_contours: contours,
    }))
}

/// The exact keepout-build sequence of the compiler's placement stage,
/// shared with `live_interference::build_live_snapshot` so the live
/// evaluator can never drift from the compiler (plan §3.2).
pub fn build_keepouts(
    resolver: &mut super::types::MechanicalResolver<'_>,
    board: &Board,
    contours: &[Contour],
    frame_contours: &[Contour],
) -> PlacementGeometry {
    let pcb_bottom = -resolver.config.pcb_thickness;
    let bottom_foam_z = pcb_bottom - resolver.config.bottom_foam_thickness;
    let mut keepouts = keepouts::KeepoutMap::from_configuration(resolver.config);
    let mut geometry =
        super::part_geometry::collect_part_geometry(resolver, board, contours, &mut keepouts);
    let component_volumes = &mut geometry.component_volumes;
    let profile_openings = &mut geometry.profile_openings;
    let module_resolution =
        crate::modules::resolve_modules(resolver.document, &resolver.config.board_id);
    let part_volume_count = component_volumes.len();
    let module_floor = resolver.collect_module_and_hardware(
        board,
        &module_resolution,
        component_volumes,
        profile_openings,
        &mut keepouts,
    );
    for (index, (owner, volume)) in component_volumes.iter().enumerate() {
        let kind = if index < part_volume_count {
            keepouts::KeepoutKind::ComponentBody
        } else {
            keepouts::KeepoutKind::ModuleVolume
        };
        keepouts.add_volume(owner, kind, volume, resolver.config);
    }
    for opening in profile_openings {
        keepouts.add_volume(
            "",
            keepouts::KeepoutKind::PortAccessCorridor,
            opening,
            resolver.config,
        );
    }
    let mut floor_z = bottom_foam_z.min(module_floor);
    if super::dfm::bottom_rules(resolver.config).is_some() {
        // Reserve room for sockets and trimmed leads even when a footprint
        // supplies no vertical envelope. Deeper authored volumes lower it further.
        const MIN_UNDER_PCB_CLEARANCE: f64 = 2.5;
        floor_z = floor_z.min(pcb_bottom - MIN_UNDER_PCB_CLEARANCE);
    }
    floor_z = component_volumes
        .iter()
        .map(|(_, volume)| volume.z)
        .fold(floor_z, f64::min);
    let auto_openings = super::ports::openings(
        resolver.document,
        resolver.config,
        frame_contours,
        &mut floor_z,
        &mut keepouts,
        &mut resolver.result.diagnostics,
    );

    PlacementGeometry {
        keepouts,
        part_geometry: geometry,
        part_volume_count,
        modules: module_resolution,
        auto_openings,
        floor_z,
    }
}

/// Unified obstacle snapshot (`KeepoutMap` + all case/port openings) shared
/// between synthesized PCB gasket tabs and Slice 2 auto-placement.
pub struct PcbTabObstacles {
    pub keepouts: KeepoutMap,
    pub openings: Vec<CaseOpening>,
}

impl PcbTabObstacles {
    pub fn clears(&self, solid: &[Vec2]) -> bool {
        tab_solid_clears_obstacles(solid, &self.keepouts, &self.openings)
    }
}

/// Returns `true` when a gasket-tab solid clears both `keepouts` and `openings`.
pub fn tab_solid_clears_obstacles(
    solid: &[Vec2],
    keepouts: &KeepoutMap,
    openings: &[CaseOpening],
) -> bool {
    if keepouts.overlaps_excluding_owner(solid, None) {
        return false;
    }
    !openings
        .iter()
        .any(|opening| crate::geometry2d::overlaps(solid, &opening.points))
}

/// Builds the compiler-identical obstacle snapshot (`KeepoutMap` + authored,
/// profile, module, and automatic port openings) for PCB gasket-tab placement.
pub fn pcb_tab_obstacles(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    contours: &[Contour],
) -> PcbTabObstacles {
    let stage = resolve_profiles(document, config);
    let config = stage.as_ref().map_or(config, |stage| &stage.config);
    let mut openings: Vec<CaseOpening> = config
        .openings
        .iter()
        .flatten()
        .map(MechanicalOpening::as_case_opening)
        .collect();
    let Some(board) = document.boards.iter().find(|b| b.id == config.board_id) else {
        return PcbTabObstacles {
            keepouts: KeepoutMap::from_configuration(config),
            openings,
        };
    };
    let mut resolver = MechanicalResolver {
        document,
        config,
        result: empty_assembly(document.revision, contours),
    };
    let frame = resolver.resolve_frame_contours(contours);
    let geometry = build_keepouts(&mut resolver, board, contours, &frame);
    openings.extend(geometry.part_geometry.profile_openings);
    openings.extend(geometry.auto_openings.into_iter().map(|port| port.opening));
    PcbTabObstacles {
        keepouts: geometry.keepouts,
        openings,
    }
}
