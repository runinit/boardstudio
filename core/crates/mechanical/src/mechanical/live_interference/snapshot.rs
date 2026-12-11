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
    let default_settings;
    let settings = match config.internal_gasket.as_ref() {
        Some(settings) => settings,
        None => {
            default_settings = default_internal_gasket();
            &default_settings
        }
    };
    let closure_spec = match &config.architecture {
        Some(EnclosureArchitecture::Gasket { closure, .. }) => closure.clone(),
        _ => None,
    };
    let (keepout_map, frame, component_volumes) = match board {
        Some(board) => {
            let mut resolver = MechanicalResolver {
                document,
                config: &config,
                result: empty_assembly(document.revision, contours),
            };
            let frame = resolver.resolve_frame_contours(contours);
            let built = outline_prep::build_keepouts(&mut resolver, board, contours, &frame);
            (built.keepouts, frame, built.part_geometry.component_volumes)
        }
        None => {
            let frame = expanded_outline(
                contours,
                config.wall_thickness + config.clearance,
                document.revision,
            )
            .unwrap_or_else(|_| contours.to_vec());
            (KeepoutMap::from_configuration(&config), frame, Vec::new())
        }
    };
    // Walls come from the final compiled shell silhouette (gasket envelope
    // and auto-closure bezel expansion included), falling back to the closure's
    // minimum exterior offset when compilation is blocked before bodies emit.
    let outer = assembly_outer_rings(assembly).unwrap_or_else(|| {
        closure_spec
            .as_ref()
            .and_then(|closure| fallback_outer_offset(&config, settings, closure))
            .filter(|offset| *offset > config.wall_thickness + config.clearance)
            .and_then(|offset| expanded_outline(contours, offset, document.revision).ok())
            .unwrap_or(frame)
    });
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
    // Mirror the compiler's style selection: authored architecture style, or
    // the legacy gasket mount's Poron strip.
    let gasket_style = match &config.architecture {
        Some(EnclosureArchitecture::Gasket { style, .. }) => Some(*style),
        Some(_) => None,
        None => (config.mount == MechanicalMount::Gasket).then_some(GasketStyle::PoronStrip),
    };
    let is_gasket = gasket_style.is_some();
    let magnetic_shell = closure_spec.as_ref().and_then(|spec| {
        derive_magnetic_shell(&config, settings, assembly, spec, &outer, document.revision)
    });
    let mut mounts: Vec<(Mount, MechanicalMountCollection)> = config
        .mounts
        .iter()
        .cloned()
        .map(|mount| (mount, MechanicalMountCollection::Suspension))
        .collect();
    let effective_closures = config.effective_closure_mounts();
    let mut closure_mounts: Vec<Mount> = effective_closures.clone().unwrap_or_default();
    // Mirror `resolve` (auto closures are adopted and added as keepouts when
    // none are authored) and the internal gasket compiler (its closures are
    // compiled shell bosses): adopt the resolved assembly's closure mounts
    // so dragging into one is never a false green.
    if effective_closures.is_none() || is_gasket {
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
    let magnet_closure_sites = if matches!(closure_spec, Some(CaseClosureSpec::Magnets { .. })) {
        let openings = assembly
            .case
            .bodies
            .iter()
            .find(|entry| entry.body.id == "bottom")
            .and_then(|entry| entry.body.openings.as_deref())
            .unwrap_or(&[]);
        crate::mechanical::gasket::magnet_closure_sites(
            document,
            &config,
            contours,
            &assembly.plate_contours,
            openings,
            &keepout_map,
            &component_volumes,
            &outer,
        )
    } else {
        Vec::new()
    };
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
        magnet_closure_sites,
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
        battery_sloped_plane: crate::mechanical::SlopedUnderside::supports_wedge_recess(&config)
            .then(|| {
                crate::mechanical::SlopedUnderside::from_tilt_angles(
                    config.exterior_profile.typing_angle_deg,
                    config.exterior_profile.tenting_angle_deg,
                    Vec2 { x: 0.0, y: 0.0 },
                    Vec2 { x: 1.0, y: 1.0 },
                    0.0,
                )
            })
            .flatten(),
    }
}

struct GasketEnvelopeDims {
    clearance: f64,
    travel: f64,
    rail_inner: f64,
    groove_inner_offset: f64,
    default_seam: f64,
    bezel_top: f64,
}

fn gasket_envelope_dims(
    config: &MechanicalConfiguration,
    settings: &InternalGasketConfiguration,
    closure: &CaseClosureSpec,
) -> GasketEnvelopeDims {
    let (style, plate_mode, carrier, compression, two_piece) = match &config.architecture {
        Some(EnclosureArchitecture::Gasket {
            style,
            plate_mode,
            carrier,
            compression,
            two_piece,
            ..
        }) => (
            Some(*style),
            *plate_mode,
            *carrier,
            compression.as_ref(),
            two_piece.as_ref(),
        ),
        _ => (None, PlateMode::Plated, GasketCarrier::Plate, None, None),
    };
    let foam = config
        .gasket_layout
        .clone()
        .unwrap_or_else(crate::mechanical::profiles::default_gasket_layout);
    let clearance = config.clearance.max(settings.tolerance).max(0.0);
    let compressed = compression
        .map(|spec| spec.free_thickness_mm * (1.0 - spec.preload_ratio))
        .unwrap_or_else(|| crate::mechanical::datums::gasket_compressed_thickness(&foam));
    let travel = compression.map(|spec| spec.downward_travel_mm).unwrap_or(
        config
            .gasket_travel
            .unwrap_or(gasket::INTERNAL_GASKET_TRAVEL),
    );
    let lateral = compression.map_or(0.0, |spec| spec.lateral_clearance_mm);
    let front =
        (settings.support_clearance.unwrap_or(config.clearance) + settings.tolerance).max(lateral);
    let o_ring_cs = if style == Some(GasketStyle::ORing) {
        compression.map_or_else(
            || {
                if config.gasket_layout.is_some() {
                    foam.width.clamp(1.5, 4.0)
                } else {
                    2.0
                }
            },
            |spec| spec.free_thickness_mm.clamp(1.5, 4.0),
        )
    } else {
        0.0
    };
    let rail_inner = if style == Some(GasketStyle::ORing) {
        front + o_ring_cs + clearance
    } else {
        front
    };
    let wall = two_piece.map_or(config.wall_thickness, |spec| {
        config.wall_thickness.max(spec.bezel_margin)
    });
    let step_dims = two_piece
        .and_then(|spec| spec.lip.as_ref())
        .map(|lip| (lip.width, lip.radial_clearance))
        .or(match closure {
            CaseClosureSpec::Magnets {
                radial_clearance_mm,
                ..
            }
            | CaseClosureSpec::MagneticRails {
                radial_clearance_mm,
                ..
            } => Some((1.0, *radial_clearance_mm)),
            _ => None,
        });
    let groove_inner_offset = step_dims.map_or(0.0, |(w, rc)| (wall + rc).max(w + rc + 0.4));
    let effective_carrier =
        if plate_mode == PlateMode::Plateless && style == Some(GasketStyle::ORing) {
            GasketCarrier::Pcb
        } else {
            carrier
        };
    let carrier_top = match effective_carrier {
        GasketCarrier::Plate => config.plate_to_pcb + config.plate_thickness,
        GasketCarrier::Pcb => 0.0,
    };
    let bezel_top = two_piece.map(|spec| spec.bezel_top_height).unwrap_or(
        if plate_mode == PlateMode::Plateless {
            8.0
        } else {
            8.5
        },
    );
    let default_seam = two_piece
        .and_then(|spec| spec.parting_seam_z)
        .unwrap_or(carrier_top + compressed);
    GasketEnvelopeDims {
        clearance,
        travel,
        rail_inner,
        groove_inner_offset,
        default_seam,
        bezel_top,
    }
}

fn fallback_outer_offset(
    config: &MechanicalConfiguration,
    settings: &InternalGasketConfiguration,
    closure: &CaseClosureSpec,
) -> Option<f64> {
    let env = gasket_envelope_dims(config, settings, closure);
    let offset = match closure {
        CaseClosureSpec::Magnets { diameter_mm, .. } => {
            env.rail_inner
                + 1.0
                + env.clearance
                + (diameter_mm + 0.1)
                + 1.0
                + env.groove_inner_offset
                + 0.002
        }
        CaseClosureSpec::MagneticRails {
            strip_width_mm,
            recess_clearance_mm,
            min_wall_mm,
            ..
        } => {
            let channel_width = strip_width_mm + 2.0 * recess_clearance_mm;
            env.rail_inner
                + min_wall_mm
                + channel_width
                + min_wall_mm
                + env.groove_inner_offset
                + 0.002
        }
        _ => return None,
    };
    offset.is_finite().then_some(offset)
}

fn derive_magnetic_shell(
    config: &MechanicalConfiguration,
    settings: &InternalGasketConfiguration,
    assembly: &MechanicalAssembly,
    closure: &CaseClosureSpec,
    outer: &[Contour],
    revision: u64,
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
    let bottom = case("bottom").map(|entry| &entry.body);
    let top_case = case("top-case");
    let top = top_case.map(|entry| &entry.body);
    let env = gasket_envelope_dims(config, settings, closure);
    let seam = top
        .and_then(|body| body.z)
        .or_else(|| {
            assembly
                .magnetic_rails
                .first()
                .map(|rail| rail.lower_z_band.1)
                .filter(|z| z.is_finite())
        })
        .unwrap_or(env.default_seam);
    let floor = bottom
        .and_then(|body| Some(body.z? + body.thickness))
        .unwrap_or_else(|| {
            let occupied_bottom = assembly
                .stack
                .iter()
                .filter(|layer| matches!(layer.id.as_str(), "pcb" | "bottom-foam" | "battery"))
                .map(|layer| layer.z)
                .fold(-config.pcb_thickness, f64::min);
            crate::mechanical::datums::gasket_floor_and_bottom(
                config,
                settings,
                -config.pcb_thickness,
                occupied_bottom,
                env.travel,
            )
            .0
        });
    let (pocket_depth, min_wall) = match closure {
        CaseClosureSpec::Magnets { depth_mm, .. } => (*depth_mm, 1.0),
        CaseClosureSpec::MagneticRails {
            strip_depth_mm,
            min_wall_mm,
            ..
        } => (*strip_depth_mm, *min_wall_mm),
        _ => (0.0, 1.0),
    };
    let roof = top
        .and_then(|body| Some(body.z? + body.thickness))
        .unwrap_or_else(|| {
            env.bezel_top
                .max(seam + pocket_depth + min_wall)
                .max(seam + settings.hardware.roof)
        });
    // The gasket compiler restores stock inside the StepRabbet subtraction.
    // The restored contour is the inboard groove boundary, including corners.
    // When compilation is blocked before `top-case` is emitted, inset `outer`
    // by `groove_inner_offset` so magnetic drag validation keeps working.
    let step_interior = if let Some(top) = top.filter(|body| {
        body.ops
            .iter()
            .any(|op| matches!(op, BodyOp::StepRabbet { .. }))
    }) {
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
    } else if env.groove_inner_offset > 0.0 {
        let _ = revision;
        outer
            .iter()
            .filter(|ring| !ring.hole)
            .flat_map(|ring| {
                crate::case::offset_polygon(
                    &ring.points,
                    -env.groove_inner_offset,
                    "gasket-alignment-interior",
                )
                .unwrap_or_default()
            })
            .map(|points| Contour {
                points,
                hole: false,
            })
            .collect()
    } else {
        Vec::new()
    };
    let find_pocket = |body: Option<&CaseBody>| {
        body?.ops.iter().find_map(|op| match op {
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
    let (fallback_lower, fallback_upper) = match closure {
        CaseClosureSpec::Magnets {
            diameter_mm,
            depth_mm,
            ..
        } => {
            let radius = (diameter_mm + 0.1) / 2.0;
            (
                Some((radius, (seam - depth_mm, seam))),
                Some((radius, (seam, seam + depth_mm))),
            )
        }
        _ => (None, None),
    };
    let lower = find_pocket(bottom).or(fallback_lower);
    let upper = find_pocket(top).or(fallback_upper);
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
            .map(|top_case| {
                top_case
                    .contours
                    .iter()
                    .filter(|ring| ring.hole)
                    .map(|ring| ring.points.clone())
                    .collect()
            })
            .unwrap_or_default(),
        gasket_tower: bottom
            .and_then(|bottom| derive_gasket_tower(bottom, &assembly.gasket_supports)),
        gasket_grooves: if matches!(
            config.architecture,
            Some(EnclosureArchitecture::Gasket {
                style: GasketStyle::ORing,
                ..
            })
        ) {
            [bottom, top]
                .into_iter()
                .flatten()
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
