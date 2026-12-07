use super::geometry::centroid;
use super::lowering::valid_band;
use super::types::{
    GasketTower, LiveClearanceSnapshot, MagneticShell, SUPPORT_END_GAP_MM, SnapshotKeepout,
    sanitized,
};
use crate::mechanical::gasket::shared as gasket;
use crate::mechanical::inputs::MechanicalInputs;
use crate::mechanical::keepouts::KeepoutMap;
use crate::mechanical::outline_prep::{self, gasket_board_outline};
use crate::mechanical::profiles::{default_internal_gasket, empty_assembly};
use crate::mechanical::stack;
use crate::mechanical::types::{MechanicalResolver, expanded_outline};
use crate::model::*;
use boardstudio_core_kernel::geometry::tessellate_exact_ring;
use boardstudio_model::mechanical::change::MechanicalMountCollection;

/// Cached, immutable clearance context for one accepted `(scope, revision)`.
pub(super) fn build_live_snapshot_impl(
    document: &ProjectDoc,
    inputs: &MechanicalInputs,
    assembly: &MechanicalAssembly,
) -> LiveClearanceSnapshot {
    let config = stack::resolve_profiles(document, &inputs.configuration)
        .map(|stage| stage.config)
        .unwrap_or_else(|| inputs.configuration.clone());
    let board = document.boards.iter().find(|b| b.id == config.board_id);
    // Mirror `resolve`: swap in the tabbed board outline before placement so
    // keepouts, base rings, and the frame all see the compiler's contours.
    let effective;
    let contours: &[Contour] = match board {
        Some(board) => match gasket_board_outline(document, &config, board, None) {
            Ok(Some(outline)) => {
                effective = outline.board_contours;
                &effective
            }
            _ => &inputs.board_contours,
        },
        None => &inputs.board_contours,
    };
    let (keepout_map, frame) = match board {
        Some(board) => {
            let mut resolver = MechanicalResolver {
                document,
                config: &config,
                result: empty_assembly(document.revision, contours),
            };
            let frame = resolver.resolve_frame_contours(contours);
            let built = outline_prep::build_keepouts(&mut resolver, board, contours, &frame);
            (built.keepouts, frame)
        }
        None => {
            let frame = expanded_outline(
                contours,
                config.wall_thickness + config.clearance,
                document.revision,
            )
            .unwrap_or_else(|_| contours.to_vec());
            (KeepoutMap::from_configuration(&config), frame)
        }
    };
    // Walls come from the final compiled shell silhouette (gasket envelope
    // and auto-closure bezel expansion included), never a re-derived offset.
    let outer = assembly_outer_rings(assembly).unwrap_or(frame);
    let keepouts = keepout_map
        .entries()
        .iter()
        .map(|entry| SnapshotKeepout {
            owner: entry.owner.clone(),
            kind: entry.kind,
            points: entry.points.clone(),
            bounds: entry.bounds,
            circle: entry.circle,
            z_range: entry.z_range,
            courtyard_only: entry.courtyard_only,
        })
        .collect();
    let mut holes: Vec<Vec<Vec2>> = Vec::new();
    for contour in contours.iter().chain(outer.iter()).filter(|c| c.hole) {
        if !holes.contains(&contour.points) {
            holes.push(contour.points.clone());
        }
    }
    let mut supports = assembly.gasket_supports.clone();
    for support in &inputs.gasket_supports {
        if !supports.iter().any(|known| known.id == support.id) {
            supports.push(support.clone());
        }
    }
    let mut magnetic_rails = assembly.magnetic_rails.clone();
    for rail in &inputs.magnetic_rails {
        if !magnetic_rails.iter().any(|known| known.id == rail.id) {
            magnetic_rails.push(rail.clone());
        }
    }
    let default_settings;
    let settings = match config.internal_gasket.as_ref() {
        Some(settings) => settings,
        None => {
            default_settings = default_internal_gasket();
            &default_settings
        }
    };
    // Mirror the compiler's style selection: authored architecture style, or
    // the legacy gasket mount's Poron strip.
    let gasket_style = match &config.architecture {
        Some(EnclosureArchitecture::Gasket { style, .. }) => Some(*style),
        Some(_) => None,
        None => (config.mount == MechanicalMount::Gasket).then_some(GasketStyle::PoronStrip),
    };
    let is_gasket = gasket_style.is_some();
    let closure_spec = match &config.architecture {
        Some(EnclosureArchitecture::Gasket { closure, .. }) => closure.clone(),
        _ => None,
    };
    let magnetic_shell = closure_spec
        .as_ref()
        .and_then(|spec| derive_magnetic_shell(&config, assembly, spec));
    let mut mounts: Vec<(Mount, MechanicalMountCollection)> = config
        .mounts
        .iter()
        .cloned()
        .map(|mount| (mount, MechanicalMountCollection::Suspension))
        .collect();
    let mut closure_mounts: Vec<Mount> = config.closure_mounts.iter().flatten().cloned().collect();
    // Mirror `resolve` (auto closures are adopted and added as keepouts when
    // none are authored) and the internal gasket compiler (its closures are
    // compiled shell bosses): adopt the resolved assembly's closure mounts
    // so dragging into one is never a false green.
    if config.closure_mounts.is_none() || is_gasket {
        for mount in &assembly.suggested_mounts {
            if let Some(existing) = closure_mounts.iter_mut().find(|m| m.id == mount.id) {
                existing.clone_from(mount);
            } else {
                closure_mounts.push(mount.clone());
            }
        }
    }
    if !matches!(closure_spec, Some(CaseClosureSpec::MagneticRails { .. })) {
        mounts.extend(
            closure_mounts
                .into_iter()
                .map(|mount| (mount, MechanicalMountCollection::Closure)),
        );
    }
    let (travel_down, travel_up, travel_tolerance) = if !is_gasket {
        (0.0, 0.0, 0.0)
    } else if let Some(EnclosureArchitecture::Gasket {
        compression: Some(spec),
        ..
    }) = &config.architecture
        && [
            spec.downward_travel_mm,
            spec.upward_travel_mm,
            spec.tolerance_mm,
        ]
        .iter()
        .all(|value| value.is_finite() && *value >= 0.0)
    {
        (
            spec.downward_travel_mm,
            spec.upward_travel_mm,
            spec.tolerance_mm,
        )
    } else {
        let travel = sanitized(
            config
                .gasket_travel
                .unwrap_or(gasket::INTERNAL_GASKET_TRAVEL),
        );
        (travel, travel, sanitized(settings.tolerance))
    };
    let is_tray = match &config.architecture {
        Some(architecture) => matches!(architecture, EnclosureArchitecture::Tray),
        None => config.mount == MechanicalMount::Tray,
    };
    let tray_driver_radius = if is_tray {
        let radius = crate::mechanical::types::TRAY_PLATE_DRIVER_HOLE_MM / 2.0
            + crate::mechanical::dfm::minimum_web(&config);
        (radius.is_finite() && radius > 0.0).then_some(radius)
    } else {
        None
    };
    let DerivedGasketPads {
        pad_inner: derived_pad_inner,
        upper: gasket_upper_z,
        tadpole_stem: gasket_tadpole_stem,
    } = derive_gasket_pads(assembly, &supports);
    let gasket_pad_inner = derived_pad_inner.unwrap_or_else(|| {
        if is_gasket {
            // No compiled pad bodies (e.g. O-ring cord or a blocked build):
            // fall back to the envelope front offset plus the tab margin.
            let lateral = match &config.architecture {
                Some(EnclosureArchitecture::Gasket {
                    compression: Some(spec),
                    ..
                }) => spec.lateral_clearance_mm,
                _ => 0.0,
            };
            let front = (settings.support_clearance.unwrap_or(config.clearance)
                + settings.tolerance)
                .max(lateral);
            sanitized(front) + SUPPORT_END_GAP_MM
        } else {
            0.0
        }
    });
    LiveClearanceSnapshot {
        keepouts,
        base_rings: contours.to_vec(),
        outer,
        holes,
        supports,
        tracks: assembly.gasket_tracks.clone(),
        magnetic_rails,
        closure_spec,
        magnetic_shell,
        mounts,
        battery: config.battery.clone(),
        clearance: sanitized(config.clearance),
        gasket_pad_inner,
        gasket_upper_z,
        gasket_style,
        gasket_tadpole_stem,
        minimum_wall: sanitized(settings.minimum_wall) + sanitized(settings.tolerance),
        settings_tolerance: sanitized(settings.tolerance),
        pcb_bottom: keepout_map.pcb_bottom(),
        plate_bottom: keepout_map.plate_bottom(),
        suspension_top: keepout_map.suspension_top(),
        stack_range: keepout_map.stack_range(),
        travel_down,
        travel_up,
        travel_tolerance,
        tray_driver_radius,
    }
}

fn derive_magnetic_shell(
    config: &MechanicalConfiguration,
    assembly: &MechanicalAssembly,
    closure: &CaseClosureSpec,
) -> Option<MagneticShell> {
    if !matches!(
        closure,
        CaseClosureSpec::Magnets { .. } | CaseClosureSpec::MagneticRails { .. }
    ) {
        return None;
    }
    let case = |id| {
        assembly
            .case
            .bodies
            .iter()
            .find(|entry| entry.body.id == id)
    };
    let bottom = &case("bottom")?.body;
    let top_case = case("top-case")?;
    let top = &top_case.body;
    let seam = top.z?;
    let floor = bottom.z? + bottom.thickness;
    let roof = seam + top.thickness;
    // The gasket compiler restores stock inside the StepRabbet subtraction.
    // The restored contour is the inboard groove boundary, including corners.
    let step_interior = if top
        .ops
        .iter()
        .any(|op| matches!(op, BodyOp::StepRabbet { .. }))
    {
        top.ops
            .iter()
            .filter_map(|op| match op {
                BodyOp::Extrude { id, outer, .. } if id.starts_with("alignment-interior:") => {
                    Some(Contour {
                        points: tessellate_exact_ring(outer, 0.01),
                        hole: false,
                    })
                }
                _ => None,
            })
            .collect()
    } else {
        Vec::new()
    };
    let find_pocket = |body: &CaseBody| {
        body.ops.iter().find_map(|op| match op {
            BodyOp::SubtractCylinder {
                radius,
                z_min,
                z_max,
                semantic: Some(FeatureSemantic::MagnetPocket),
                ..
            } => Some((*radius, (*z_min, *z_max))),
            _ => None,
        })
    };
    let lower = find_pocket(bottom);
    let upper = find_pocket(top);
    let rounded = |body| match closure {
        CaseClosureSpec::MagneticRails {
            profile: MagneticRailProfile::Bar { end_cap },
            ..
        } => match end_cap {
            MagneticRailEndCap::Rounded => true,
            MagneticRailEndCap::Square => false,
            MagneticRailEndCap::Auto => *gasket::part_method(config, body) == PlateMethod::Cnc,
        },
        _ => false,
    };
    Some(MagneticShell {
        floor,
        seam,
        roof,
        step_interior,
        top_cutouts: top_case
            .contours
            .iter()
            .filter(|ring| ring.hole)
            .map(|ring| ring.points.clone())
            .collect(),
        gasket_tower: derive_gasket_tower(bottom, &assembly.gasket_supports),
        gasket_grooves: if matches!(
            config.architecture,
            Some(EnclosureArchitecture::Gasket {
                style: GasketStyle::ORing,
                ..
            })
        ) {
            [bottom, top]
                .into_iter()
                .flat_map(|body| &body.ops)
                .filter_map(|op| match op {
                    BodyOp::SubtractPrism {
                        ring,
                        z_min,
                        z_max,
                        semantic: Some(FeatureSemantic::GasketSeat),
                        ..
                    } => Some(CaseOpening {
                        points: tessellate_exact_ring(ring, 0.01),
                        z: *z_min,
                        height: z_max - z_min,
                    }),
                    _ => None,
                })
                .collect()
        } else {
            Vec::new()
        },
        magnet_pocket_radius: lower.or(upper).map(|(radius, _)| radius),
        lower_pocket: lower.map(|(_, band)| band),
        upper_pocket: upper.map(|(_, band)| band),
        lower_bar_rounded: rounded("bottom"),
        upper_bar_rounded: rounded("top-case"),
    })
}

fn derive_gasket_tower(
    bottom: &CaseBody,
    supports: &[MechanicalGasketSupport],
) -> Option<GasketTower> {
    bottom.ops.iter().find_map(|op| {
        let BodyOp::UnionPrism {
            id,
            ring,
            z_min,
            z_max,
            ..
        } = op
        else {
            return None;
        };
        // Exact lowering appends the op index to the original feature id.
        let (support_id, _) = id.strip_prefix("tower:")?.rsplit_once(':')?;
        let support = supports.iter().find(|support| support.id == support_id)?;
        let points = tessellate_exact_ring(ring, 0.01);
        let extent = |axis: Vec2| {
            points
                .iter()
                .map(|p| (p.x - support.at.x) * axis.x + (p.y - support.at.y) * axis.y)
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), distance| {
                    (lo.min(distance), hi.max(distance))
                })
        };
        let (inner, outer) = extent(support.normal);
        let (start, end) = extent(support.tangent);
        Some(GasketTower {
            inner,
            width: outer - inner,
            extra_length: end - start - support.length,
            z_band: valid_band((*z_min, *z_max))?,
        })
    })
}

/// Final compiled shell silhouette: the resolved bottom body's contours
/// (includes the gasket envelope and auto-closure bezel expansion).
fn assembly_outer_rings(assembly: &MechanicalAssembly) -> Option<Vec<Contour>> {
    let bottom = assembly
        .case
        .bodies
        .iter()
        .find(|entry| entry.body.id == "bottom")?;
    bottom
        .contours
        .iter()
        .any(|contour| !contour.hole && contour.points.len() >= 3)
        .then(|| bottom.contours.clone())
}

/// Gasket pad facts recovered from the compiled assembly.
struct DerivedGasketPads {
    pad_inner: Option<f64>,
    upper: Option<(f64, f64)>,
    tadpole_stem: Option<((f64, f64), ExplosionGroup)>,
}

/// Recover `env.pad_inner`, the upper pad Z band, and the tadpole stem band
/// and explosion group from the compiled gasket pad bodies in `assembly`
/// (zero drift: no envelope recomputation). Rect and sock pads expose
/// `pad_inner` as their inner edge; the tadpole bulb is centred at
/// `pad_inner + width / 2`.
fn derive_gasket_pads(
    assembly: &MechanicalAssembly,
    supports: &[MechanicalGasketSupport],
) -> DerivedGasketPads {
    let body = |id: &str| {
        assembly
            .case
            .bodies
            .iter()
            .find(|entry| entry.body.id == id)
    };
    let mut pad_inner = None;
    let mut upper = None;
    let mut tadpole_stem = None;
    for support in supports {
        if tadpole_stem.is_none() {
            tadpole_stem = body(&format!("gasket:{}:tadpole-stem", support.id)).and_then(|entry| {
                let band = valid_band(entry.body.z.map(|z| (z, z + entry.body.thickness))?)?;
                Some((band, entry.body.explosion_group?))
            });
        }
        if upper.is_none() {
            upper = ["upper", "sock-upper", "tadpole-upper"]
                .iter()
                .find_map(|suffix| body(&format!("gasket:{}:{suffix}", support.id)))
                .and_then(|entry| entry.body.z.map(|z| (z, z + entry.body.thickness)))
                .filter(|band| valid_band(*band).is_some());
        }
        if pad_inner.is_none() {
            let along_normal = |point: Vec2| {
                (point.x - support.at.x) * support.normal.x
                    + (point.y - support.at.y) * support.normal.y
            };
            pad_inner = ["lower", "sock"]
                .iter()
                .find_map(|suffix| body(&format!("gasket:{}:{suffix}", support.id)))
                .and_then(|entry| {
                    entry
                        .contours
                        .iter()
                        .filter(|contour| !contour.hole)
                        .flat_map(|contour| contour.points.iter())
                        .map(|point| along_normal(*point))
                        .fold(None, |acc: Option<f64>, value| {
                            Some(acc.map_or(value, |best| best.min(value)))
                        })
                })
                .or_else(|| {
                    body(&format!("gasket:{}:tadpole", support.id)).and_then(|entry| {
                        let points: Vec<Vec2> = entry
                            .contours
                            .iter()
                            .filter(|contour| !contour.hole)
                            .flat_map(|contour| contour.points.iter().copied())
                            .collect();
                        (!points.is_empty())
                            .then(|| along_normal(centroid(&points)) - support.width / 2.0)
                    })
                })
                .filter(|value| value.is_finite() && *value >= 0.0);
        }
        if pad_inner.is_some() && upper.is_some() && tadpole_stem.is_some() {
            break;
        }
    }
    DerivedGasketPads {
        pad_inner,
        upper,
        tadpole_stem,
    }
}
