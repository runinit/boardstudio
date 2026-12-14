//! Outline preparation: placement geometry, automatic battery, gasket board outline.
use super::inputs;
use super::keepouts::{self, KeepoutMap};
use super::part_geometry::PartGeometry;
use super::placement;
use super::ports;
use super::stack::resolve_profiles;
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
    let config = stage.as_ref().map_or(config, |stage| &stage.config);
    let board = super::resolver::valid_base_board(document, config, contours)?;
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
    let (frame, geometry, floor_z) =
        build_keepouts_with_bezel_probe(document, config, board, contours, base);
    let (occupied_floor_z, occupied_bands) =
        occupied_bands_and_floor(config, &geometry.part_geometry.component_volumes);
    let height_inputs = placement::BatterySearchHeightInputs {
        nominal_floor_z: floor_z,
        occupied_floor_z,
        outer_contours: &frame,
        occupied_bands: &occupied_bands,
    };
    match fit {
        Some(fit) => placement::battery_fit_with_height_inputs(
            config,
            contours,
            base,
            &geometry.keepouts,
            fit,
            Some(height_inputs),
        ),
        None => placement::battery_with_height_inputs(
            config,
            contours,
            base,
            &geometry.keepouts,
            Some(height_inputs),
        ),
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
/// to (not including) the frame-dependent automatic port openings. `BezelProbe`
/// clones this and calls [`apply_frame_ports`] on expanded frame contours
/// without re-running part/module/keepout collection.
#[derive(Clone)]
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
    build_base_keepouts_direct(
        resolver.document,
        resolver.config,
        board,
        contours,
        Some(&mut resolver.result.plate_contours),
        &mut resolver.result.diagnostics,
        &mut resolver.result.generation_blocked,
    )
}

/// Resolver-free core of [`build_base_keepouts`] for paths that must not
/// construct a [`super::types::MechanicalResolver`] (see [`pcb_tab_obstacles`]).
fn build_base_keepouts_direct(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    board: &Board,
    contours: &[Contour],
    plate_contours: Option<&mut Vec<Contour>>,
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
        plate_contours,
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
        &mut geometry.component_volume_purposes,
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
        let purpose = geometry
            .component_volume_purposes
            .get(index)
            .copied()
            .unwrap_or_else(|| kind.default_purpose());
        keepouts.add_volume_with_purpose(owner, kind, purpose, volume, config);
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

/// Canonical `(occupied_floor_z, occupied_bands)` from PCB + component/module volumes.
pub fn occupied_bands_and_floor(
    config: &MechanicalConfiguration,
    component_volumes: &[(String, CaseOpening)],
) -> (f64, Vec<(f64, f64)>) {
    let mut occupied_bands = vec![(-config.pcb_thickness, 0.0)];
    for (_, volume) in component_volumes {
        if volume.z.is_finite() && volume.height.is_finite() && volume.height > 0.0 {
            occupied_bands.push((volume.z, volume.z + volume.height));
        }
    }
    let occupied_floor_z = component_volumes
        .iter()
        .map(|(_, volume)| volume.z)
        .fold(-config.pcb_thickness, f64::min);
    (occupied_floor_z, occupied_bands)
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

/// Speculative bezel-expansion probe shared by [`stages::run_bezel_probe`]
/// and [`preview_automatic_battery`]: when automatic closures do not fit the
/// resolved frame, retry placement against a wider frame grown for closure
/// bosses and keep whichever layout fits more closures.
#[allow(clippy::too_many_arguments)]
pub fn probe_winning_bezel_frame(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    contours: &[Contour],
    mut frame_contours: Vec<Contour>,
    mut placement: PlacementGeometry,
    base_keepouts: &BaseKeepouts,
    base_board_contours: Option<&[Contour]>,
    plate_contours: &mut Vec<Contour>,
    diagnostics: &mut Vec<Finding>,
    generation_blocked: bool,
    base_diagnostics: Vec<Finding>,
    mut proposals: Option<&mut placement::ClosureProposalCache>,
) -> (Vec<Contour>, PlacementGeometry, f64) {
    let mut floor_z = placement.floor_z;
    let precision_plate_mount = matches!(
        config.architecture,
        EnclosureArchitecture::TopMount { .. } | EnclosureArchitecture::BottomMount { .. }
    );
    let gasket = config.architecture.is_gasket();
    let sheet = super::rules::uses_sheet_bottom(config);
    let monolithic_tray = super::types::is_monolithic_tray(config);
    if !gasket
        && !sheet
        && !monolithic_tray
        && !precision_plate_mount
        && config.effective_closure_mounts().is_none()
    {
        let switches = placement
            .keepouts
            .entries()
            .iter()
            .filter(|entry| entry.kind == keepouts::KeepoutKind::SwitchHousing)
            .count();
        let initial = placement::closures_with_cache(
            config,
            contours,
            plate_contours,
            &placement.keepouts,
            config.plate_to_pcb - floor_z,
            proposals.as_deref_mut(),
        );
        if switches >= 1
            && initial.len() < placement::target_count(contours)
            && super::stack::frame_dimensions_are_valid(config)
        {
            // Expand only the case bezel outward so closure bosses can sit outside a snug PCB
            // without slicing into PCB corners.
            let closure_boss_r = 2.7 / 2.0 + placement::radial_wall(config);
            let extra = 2.0 * closure_boss_r + config.clearance.max(0.2) + 0.6;
            let mut expanded_diagnostics = base_diagnostics;
            let mut expanded_blocked = generation_blocked;
            let (expanded_frame, expanded_ok) = super::types::expand_frame_contours(
                document,
                config,
                contours,
                extra,
                &mut expanded_diagnostics,
                &mut expanded_blocked,
            );
            if expanded_ok {
                // Keep the resolved switch cutouts on the probed plate so
                // closure search and winning `plate_contours` match.
                let mut expanded_plate = if let Some(base) = base_board_contours {
                    base.to_vec()
                } else {
                    expanded_frame.clone()
                };
                expanded_plate.extend(
                    plate_contours
                        .iter()
                        .filter(|contour| contour.hole)
                        .cloned(),
                );
                let expanded_placement = apply_frame_ports(
                    document,
                    config,
                    base_keepouts.clone(),
                    &expanded_frame,
                    &mut expanded_diagnostics,
                );
                let expanded_closures = placement::closures_with_cache(
                    config,
                    contours,
                    &expanded_plate,
                    &expanded_placement.keepouts,
                    config.plate_to_pcb - expanded_placement.floor_z,
                    proposals,
                );
                if expanded_closures.len() > initial.len() {
                    frame_contours = expanded_frame;
                    placement = expanded_placement;
                    floor_z = placement.floor_z;
                    *diagnostics = expanded_diagnostics;
                    *plate_contours = expanded_plate;
                }
            }
        }
    }
    (frame_contours, placement, floor_z)
}

fn build_keepouts_with_bezel_probe(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    board: &Board,
    contours: &[Contour],
    base_board_contours: Option<&[Contour]>,
) -> (Vec<Contour>, PlacementGeometry, f64) {
    let mut diagnostics = Vec::new();
    let mut generation_blocked = false;
    let mut plate_contours = contours.to_vec();
    let (frame, expanded_ok) = super::types::expand_frame_contours(
        document,
        config,
        contours,
        0.0,
        &mut diagnostics,
        &mut generation_blocked,
    );
    let monolithic_tray = super::types::is_monolithic_tray(config);
    if expanded_ok {
        if monolithic_tray {
            plate_contours = contours.to_vec();
        } else if !config.architecture.is_gasket() {
            plate_contours = frame.clone();
        }
    }
    let pcb_carrier_gasket = matches!(
        config.architecture,
        EnclosureArchitecture::Gasket {
            carrier: GasketCarrier::Pcb,
            ..
        }
    );
    if let Some(base) = base_board_contours
        && (pcb_carrier_gasket || monolithic_tray)
    {
        plate_contours = base.to_vec();
    }
    let base_keepouts = build_base_keepouts_direct(
        document,
        config,
        board,
        contours,
        Some(&mut plate_contours),
        &mut diagnostics,
        &mut generation_blocked,
    );
    let base_diagnostics = diagnostics.clone();
    let initial_placement = apply_frame_ports(
        document,
        config,
        base_keepouts.clone(),
        &frame,
        &mut diagnostics,
    );
    probe_winning_bezel_frame(
        document,
        config,
        contours,
        frame,
        initial_placement,
        &base_keepouts,
        base_board_contours,
        &mut plate_contours,
        &mut diagnostics,
        generation_blocked,
        base_diagnostics,
        None,
    )
}

fn build_keepouts_direct(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    board: &Board,
    contours: &[Contour],
) -> (Vec<Contour>, PlacementGeometry) {
    let mut diagnostics = Vec::new();
    let mut generation_blocked = false;
    let frame = super::types::expand_frame_contours(
        document,
        config,
        contours,
        0.0,
        &mut diagnostics,
        &mut generation_blocked,
    )
    .0;
    let base = build_base_keepouts_direct(
        document,
        config,
        board,
        contours,
        None,
        &mut diagnostics,
        &mut generation_blocked,
    );
    let geometry = apply_frame_ports(document, config, base, &frame, &mut diagnostics);
    (frame, geometry)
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
    let geometry = build_keepouts_direct(document, config, board, contours).1;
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
    use crate::mechanical::{MechanicalResolver, empty_assembly};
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
            cable_access: None,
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

    // Lane B B2 Stage 1: the swept USB corridor plus DFM web reserves keepout
    // space that a receptacle-only corridor would clear. An MCU at (30, 25) on
    // a 60x50 board puts its USB anchor near (29.87, 43.03); a tab solid just
    // outside the 13.75 mm swept jamb but inside the +0.8 mm web reserve must
    // still block.
    #[test]
    fn usb_keepout_reserve_covers_overmold_plus_web() {
        use serde_json::json;
        let def = definition(
            "mcu-def",
            "controller",
            Some(("ceoloide/mcu_nice_nano", json!({}))),
        );
        let doc = switch_document(vec![part_at("mcu", "mcu-def", 30.0, 25.0)], vec![def]);
        let config = configuration("board");
        let contours = vec![rectangle(0.0, 0.0, 60.0, 50.0)];
        let obstacles = pcb_tab_obstacles(&doc, &config, &contours);
        assert!(
            !obstacles.openings.is_empty(),
            "MCU USB must emit an auto opening"
        );
        // Far field still clears.
        assert!(obstacles.clears(&rect_points(1000.0, 1000.0, 1004.0, 1004.0)));
        // On the corridor centerline the opening blocks.
        let anchor_y = 25.0 + 18.034;
        assert!(
            !obstacles.clears(&rect_points(29.0, anchor_y - 1.0, 31.0, anchor_y + 1.0)),
            "centerline solid must hit the USB corridor"
        );
        // Swept jamb at 29.873 + 6.875 = 36.748; web reserve to 37.548. A solid
        // at 36.8..37.4 clears the opening but must hit the web keepout.
        assert!(
            !obstacles.clears(&rect_points(36.8, anchor_y - 1.0, 37.4, anchor_y + 1.0)),
            "DFM web reserve must block the tab solid"
        );
    }
}
