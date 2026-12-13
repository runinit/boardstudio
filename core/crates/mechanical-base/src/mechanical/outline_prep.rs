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
        super::profiles::is_gasket_tab_definition(definition)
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
        EnclosureArchitecture::Gasket {
            carrier: GasketCarrier::Pcb,
            ..
        }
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
                EnclosureArchitecture::Gasket {
                    plate_mode: PlateMode::Plateless,
                    ..
                }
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

/// Frame-independent keepout state: everything [`build_keepouts`] computes up
/// to (not including) the frame-dependent automatic port openings. Wave 4C
/// `BezelProbe` borrows this and calls [`apply_frame_ports`] on expanded
/// frame contours, so it stays free of any frame input. (`KeepoutMap` is not
/// `Clone`, so this struct borrows instead of cloning.)
pub struct BaseKeepouts {
    pub keepouts: KeepoutMap,
    pub part_geometry: PartGeometry,
    pub part_volume_count: usize,
    pub modules: ModuleResolution,
    pub floor_z: f64,
}

/// The exact keepout-build sequence of the compiler's placement stage,
/// shared with `live_interference::build_live_snapshot` so the live
/// evaluator can never drift from the compiler (plan §3.2).
///
/// Runs everything up to (not including) the frame-dependent automatic port
/// openings; pair with [`apply_frame_ports`] (or call [`build_keepouts`]).
pub fn build_base_keepouts(
    resolver: &mut super::types::MechanicalResolver<'_>,
    board: &Board,
    contours: &[Contour],
) -> BaseKeepouts {
    let mut keepouts = keepouts::KeepoutMap::from_configuration(resolver.config);
    let mut geometry =
        super::part_geometry::collect_part_geometry(resolver, board, contours, &mut keepouts);
    let module_resolution =
        crate::modules::resolve_modules(resolver.document, &resolver.config.board_id);
    let part_volume_count = geometry.component_volumes.len();
    let module_floor = resolver.collect_module_and_hardware(
        board,
        &module_resolution,
        &mut geometry.component_volumes,
        &mut geometry.profile_openings,
        &mut keepouts,
    );
    add_base_volumes(resolver.config, &mut keepouts, &geometry, part_volume_count);
    let floor_z = base_floor_z(resolver.config, &geometry, module_floor);
    BaseKeepouts {
        keepouts,
        part_geometry: geometry,
        part_volume_count,
        modules: module_resolution,
        floor_z,
    }
}

/// Resolver-free core of [`build_base_keepouts`] for paths that must not
/// construct a [`super::types::MechanicalResolver`] (see [`pcb_tab_obstacles`]).
fn build_base_keepouts_direct(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    board: &Board,
    contours: &[Contour],
    diagnostics: &mut Vec<Finding>,
    generation_blocked: &mut bool,
) -> BaseKeepouts {
    let mut keepouts = keepouts::KeepoutMap::from_configuration(config);
    let mut geometry = super::part_geometry::collect_part_geometry_inner(
        document,
        config,
        board,
        contours,
        &mut keepouts,
        None,
        diagnostics,
        generation_blocked,
    );
    let module_resolution = crate::modules::resolve_modules(document, &config.board_id);
    let part_volume_count = geometry.component_volumes.len();
    let module_floor = super::resolver::collect_module_and_hardware_inner(
        document,
        config,
        board,
        &module_resolution,
        &mut geometry.component_volumes,
        &mut geometry.profile_openings,
        &mut keepouts,
        diagnostics,
        generation_blocked,
    );
    add_base_volumes(config, &mut keepouts, &geometry, part_volume_count);
    let floor_z = base_floor_z(config, &geometry, module_floor);
    BaseKeepouts {
        keepouts,
        part_geometry: geometry,
        part_volume_count,
        modules: module_resolution,
        floor_z,
    }
}

/// Folds part, module, and profile-opening volumes into the keepout map.
/// Volumes before `part_volume_count` are part bodies; later ones arrived
/// with the module resolution.
fn add_base_volumes(
    config: &MechanicalConfiguration,
    keepouts: &mut KeepoutMap,
    geometry: &PartGeometry,
    part_volume_count: usize,
) {
    for (index, (owner, volume)) in geometry.component_volumes.iter().enumerate() {
        let kind = if index < part_volume_count {
            keepouts::KeepoutKind::ComponentBody
        } else {
            keepouts::KeepoutKind::ModuleVolume
        };
        keepouts.add_volume(owner, kind, volume, config);
    }
    for opening in &geometry.profile_openings {
        keepouts.add_volume(
            "",
            keepouts::KeepoutKind::PortAccessCorridor,
            opening,
            config,
        );
    }
}

/// Lowest occupied Z over the foam base, module floor, socket reserve, and
/// every component volume.
fn base_floor_z(
    config: &MechanicalConfiguration,
    geometry: &PartGeometry,
    module_floor: f64,
) -> f64 {
    let pcb_bottom = -config.pcb_thickness;
    let bottom_foam_z = pcb_bottom - config.bottom_foam_thickness;
    let mut floor_z = bottom_foam_z.min(module_floor);
    if super::dfm::bottom_rules(config).is_some() {
        // Reserve room for sockets and trimmed leads even when a footprint
        // supplies no vertical envelope. Deeper authored volumes lower it further.
        const MIN_UNDER_PCB_CLEARANCE: f64 = 2.5;
        floor_z = floor_z.min(pcb_bottom - MIN_UNDER_PCB_CLEARANCE);
    }
    geometry
        .component_volumes
        .iter()
        .map(|(_, volume)| volume.z)
        .fold(floor_z, f64::min)
}

/// Frame-dependent second half of [`build_keepouts`]: cuts the automatic
/// port openings for `frame_contours` into a [`BaseKeepouts`], returning the
/// full [`PlacementGeometry`]. Clean for reuse on expanded frame contours.
pub fn apply_frame_ports(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    mut base: BaseKeepouts,
    frame_contours: &[Contour],
    diagnostics: &mut Vec<Finding>,
) -> PlacementGeometry {
    let auto_openings = super::ports::openings(
        document,
        config,
        frame_contours,
        &mut base.floor_z,
        &mut base.keepouts,
        diagnostics,
    );
    PlacementGeometry {
        keepouts: base.keepouts,
        part_geometry: base.part_geometry,
        part_volume_count: base.part_volume_count,
        modules: base.modules,
        auto_openings,
        floor_z: base.floor_z,
    }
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
    let base = build_base_keepouts(resolver, board, contours);
    let (document, config) = (resolver.document, resolver.config);
    apply_frame_ports(
        document,
        config,
        base,
        frame_contours,
        &mut resolver.result.diagnostics,
    )
}

/// Resolver-free frame-contour resolution using the exact same
/// `frame_dimensions_are_valid` + `wall_thickness + clearance` rule as
/// [`super::types::MechanicalResolver::resolve_frame_contours`]. Unlike the
/// resolver method this never touches `plate_contours`, which no
/// resolver-free path reads back.
fn resolve_frame_contours_only(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    contours: &[Contour],
    diagnostics: &mut Vec<Finding>,
) -> Vec<Contour> {
    let mut frame_contours = contours.to_vec();
    if super::stack::frame_dimensions_are_valid(config) {
        match super::types::expanded_outline(
            contours,
            config.wall_thickness + config.clearance,
            document.revision,
        ) {
            Ok(expanded) => {
                frame_contours = expanded;
            }
            Err(message) => {
                diagnostics.push(Finding {
                    id: "mechanical:frame-outline".into(),
                    severity: Severity::Error,
                    scope: Scope::Case,
                    message,
                    target_ids: vec![],
                });
            }
        }
    }
    frame_contours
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
    // Resolver-free: the obstacle snapshot needs no assembly, only the
    // keepout map and the authored/profile/automatic openings.
    let mut diagnostics = Vec::new();
    let mut generation_blocked = false;
    let frame = resolve_frame_contours_only(document, config, contours, &mut diagnostics);
    let base = build_base_keepouts_direct(
        document,
        config,
        board,
        contours,
        &mut diagnostics,
        &mut generation_blocked,
    );
    let geometry = apply_frame_ports(document, config, base, &frame, &mut diagnostics);
    openings.extend(geometry.part_geometry.profile_openings);
    openings.extend(geometry.auto_openings.into_iter().map(|port| port.opening));
    PcbTabObstacles {
        keepouts: geometry.keepouts,
        openings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{
        configuration, definition, part_at, rect_points, rectangle, switch_document,
    };

    fn usb_jack_document() -> ProjectDoc {
        let mut jack = definition("usb-c", "connector", None);
        jack.port_interfaces = vec![PortInterface {
            id: "usb-c".into(),
            label: "USB-C".into(),
            at: Vec2 { x: 0.0, y: 16.51 },
            out: Vec2 { x: 0.0, y: 1.0 },
            width: 9.0,
            z_bottom: 1.5,
            height: 4.5,
            corner_radius: 1.2,
            max_reach: None,
        }];
        switch_document(vec![part_at("jack", "usb-c", 36.0, 30.0)], vec![jack])
    }

    #[test]
    fn split_keepouts_matches_unified_build() {
        let doc = usb_jack_document();
        let config = configuration("board");
        let contours = vec![rectangle(0.0, 0.0, 60.0, 50.0)];
        let board = doc
            .boards
            .iter()
            .find(|board| board.id == config.board_id)
            .expect("fixture board");
        let mut unified_resolver = MechanicalResolver {
            document: &doc,
            config: &config,
            result: empty_assembly(doc.revision, &contours),
        };
        let frame = unified_resolver.resolve_frame_contours(&contours);
        let unified = build_keepouts(&mut unified_resolver, board, &contours, &frame);
        let unified_diagnostics = unified_resolver.result.diagnostics.clone();

        let mut split_resolver = MechanicalResolver {
            document: &doc,
            config: &config,
            result: empty_assembly(doc.revision, &contours),
        };
        let split_frame = split_resolver.resolve_frame_contours(&contours);
        let base = build_base_keepouts(&mut split_resolver, board, &contours);
        let (document, config_ref) = (split_resolver.document, split_resolver.config);
        let split = apply_frame_ports(
            document,
            config_ref,
            base,
            &split_frame,
            &mut split_resolver.result.diagnostics,
        );

        assert_eq!(split.floor_z, unified.floor_z);
        assert_eq!(split.part_volume_count, unified.part_volume_count);
        assert_eq!(split.modules, unified.modules);
        assert_eq!(
            split.part_geometry.component_volumes,
            unified.part_geometry.component_volumes
        );
        assert_eq!(
            split.part_geometry.profile_openings,
            unified.part_geometry.profile_openings
        );
        assert_eq!(split.auto_openings.len(), unified.auto_openings.len());
        assert!(
            !unified.auto_openings.is_empty(),
            "fixture should exercise the automatic port path"
        );
        for (actual, expected) in split.auto_openings.iter().zip(unified.auto_openings.iter()) {
            assert_eq!(actual.part_id, expected.part_id);
            assert_eq!(actual.max_reach, expected.max_reach);
            assert_eq!(actual.corner_radius, expected.corner_radius);
            assert_eq!(actual.opening, expected.opening);
        }
        assert_eq!(split_resolver.result.diagnostics, unified_diagnostics);
    }

    #[test]
    fn pcb_tab_obstacles_matches_unified_snapshot() {
        let doc = usb_jack_document();
        let config = configuration("board");
        let contours = vec![rectangle(0.0, 0.0, 60.0, 50.0)];
        let obstacles = pcb_tab_obstacles(&doc, &config, &contours);
        // Far outside the board clears every snapshot.
        assert!(obstacles.clears(&rect_points(1000.0, 1000.0, 1004.0, 1004.0)));

        let board = doc
            .boards
            .iter()
            .find(|board| board.id == config.board_id)
            .expect("fixture board");
        let mut resolver = MechanicalResolver {
            document: &doc,
            config: &config,
            result: empty_assembly(doc.revision, &contours),
        };
        let frame = resolver.resolve_frame_contours(&contours);
        let unified = build_keepouts(&mut resolver, board, &contours, &frame);
        let mut unified_openings: Vec<CaseOpening> = config
            .openings
            .iter()
            .flatten()
            .map(MechanicalOpening::as_case_opening)
            .collect();
        unified_openings.extend(unified.part_geometry.profile_openings.iter().cloned());
        unified_openings.extend(
            unified
                .auto_openings
                .iter()
                .map(|port| port.opening.clone()),
        );
        assert_eq!(obstacles.openings.len(), unified_openings.len());
        let mut probe = vec![rect_points(1000.0, 1000.0, 1004.0, 1004.0)];
        for x in (0..60).step_by(10) {
            for y in (0..50).step_by(10) {
                probe.push(rect_points(
                    x as f64,
                    y as f64,
                    x as f64 + 4.0,
                    y as f64 + 4.0,
                ));
            }
        }
        for solid in &probe {
            assert_eq!(
                obstacles.clears(solid),
                tab_solid_clears_obstacles(solid, &unified.keepouts, &unified_openings),
                "obstacle mismatch at {solid:?}"
            );
        }
    }
}
