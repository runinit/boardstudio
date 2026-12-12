//! Shared enclosure compiler types and stage helpers.

use crate::mechanical::datums::EnclosureDatums;
use crate::mechanical::dfm;
use crate::mechanical::joints::{JointKind, JointSpec};
use crate::mechanical::keepouts::KeepoutMap;
use crate::mechanical::ports::AutoPort;
use crate::mechanical::stack::build_stack;
use crate::mechanical::tilt::ResolvedUnderside;
pub use crate::mechanical::types::{
    TRAY_PLATE_DRIVER_HOLE_MM, TRAY_RECESSED_RIM_TOP_MM, is_monolithic_tray, push_subtract_prism,
};
use crate::model::*;
use boardstudio_core_mechanical_base::mechanical::shell_builder::ShellBuilder;
use std::collections::BTreeMap;

use crate::geometry::part_to_world;
use crate::geometry2d::{add, centered_rect, convex_hull, distance, inside_outline, points_bounds, regular_polygon, scale, sub};
use crate::mechanical::clearance::overlaps_pcb;
use crate::mechanical::keepouts::{KeepoutKind, edge_distance};
use crate::mechanical::profiles::is_switch_position;
use crate::mechanical::types::expanded_outline;
use super::mounts;
use crate::mechanical::placement;

pub struct CompileContext<'a> {
    pub document: &'a ProjectDoc,
    pub config: &'a MechanicalConfiguration,
    pub contours: &'a [Contour],
    pub plate_contours: &'a [Contour],
    pub frame_contours: &'a [Contour],
    pub plate_foam_contours: &'a [Contour],
    pub bottom_foam_contours: &'a [Contour],
    pub profile_openings: &'a [CaseOpening],
    pub auto_openings: &'a [AutoPort],
    pub component_volumes: &'a [(String, CaseOpening)],
    pub keepouts: &'a KeepoutMap,
    pub datums: &'a EnclosureDatums,
    pub suspension_bosses: &'a [Mount],
    pub prior_blocked: bool,
    /// Non-`None` when the exterior profile has a positive typing angle or a
    /// non-zero tenting angle, anchored at `z_origin = 0.0` over Stage-1 bounds.
    pub underside_tilt: Option<crate::mechanical::tilt::SlopedUnderside>,
}

impl CompileContext<'_> {
    pub fn has_underside_tilt(&self) -> bool {
        self.underside_tilt.is_some()
    }
}

#[derive(Default)]
pub struct CompiledEnclosure {
    pub bodies: Vec<CaseIR>,
    pub stack: Vec<MechanicalStackLayer>,
    pub joints: Vec<JointSpec>,
    pub diagnostics: Vec<Finding>,
    pub generated_hardware: Vec<MechanicalHardwareSpecification>,
    pub generated_materials: Vec<MechanicalMaterialSpecification>,
    pub gasket_supports: Vec<MechanicalGasketSupport>,
    pub gasket_tracks: Vec<MechanicalGasketTrack>,
    pub closure_sites: Vec<MechanicalClosureSite>,
    pub magnetic_rails: Vec<ResolvedMagneticRail>,
    pub suggested_mounts: Option<Vec<ClosureMount>>,
    pub plate_contours: Option<Vec<Contour>>,
    pub nominal_plate_contours: Option<Vec<Contour>>,
    pub extra_ports: Vec<AutoPort>,
    pub generation_blocked: bool,
}

pub(crate) trait ArchitectureCompiler {
    /// Compiler-selection test seam (the only consumer is the
    /// `select_compiler` test); not part of the production surface.
    #[cfg(test)]
    fn name(&self) -> &'static str;
    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure;
}

pub(super) fn push_issue(
    out: &mut CompiledEnclosure,
    id: &str,
    severity: Severity,
    message: &str,
    targets: Vec<String>,
) {
    if severity == Severity::Error {
        out.generation_blocked = true;
    }
    out.diagnostics.push(Finding {
        id: format!("mechanical:{id}"),
        severity,
        scope: Scope::Case,
        message: message.into(),
        target_ids: targets,
    });
}

/// Single alignment-tongue [`BodyOp::StepRabbet`] for ring `index`.
/// Shared by [`emit_alignment_lip_ops`] and bespoke staging loops.
pub(super) fn alignment_lip_op(
    index: usize,
    ring: &Contour,
    seam_z: f64,
    tongue_height: f64,
    tongue_inset: f64,
) -> BodyOp {
    BodyOp::StepRabbet {
        id: format!("alignment-lip:{index}"),
        ring: ExactRing::from_polygon(&ring.points),
        z_min: seam_z,
        z_max: seam_z + tongue_height,
        inset: tongue_inset,
        semantic: Some(FeatureSemantic::AlignmentLip),
    }
}

/// Single alignment-groove [`BodyOp::StepRabbet`] for ring `index`.
/// Shared by [`emit_alignment_lip_ops`] and the gasket groove loop, which
/// interleaves interior restoration per ring (order-sensitive) and cannot
/// take the batched half.
pub(super) fn alignment_rabbet_op(
    index: usize,
    ring: &Contour,
    seam_z: f64,
    groove_depth: f64,
    groove_inset: f64,
) -> BodyOp {
    BodyOp::StepRabbet {
        id: format!("alignment-rabbet:{index}"),
        ring: ExactRing::from_polygon(&ring.points),
        z_min: seam_z,
        z_max: seam_z + groove_depth,
        inset: -groove_inset,
        semantic: Some(FeatureSemantic::AlignmentLip),
    }
}

/// Geometry for one alignment tongue-and-groove pair: the bottom tongue
/// stands proud of the parting seam by `tongue_height` with a positive
/// `tongue_inset`, and the top groove mirrors it with `groove_depth` and a
/// negative `groove_inset`.
pub(super) struct AlignmentLipRequest<'a> {
    pub outer: &'a [Contour],
    pub rabbet_rings: &'a [Contour],
    pub seam_z: f64,
    pub tongue_height: f64,
    pub groove_depth: f64,
    pub tongue_inset: f64,
    pub groove_inset: f64,
}

/// Shared alignment tongue-and-groove [`BodyOp::StepRabbet`] emission for
/// two-piece skirts and gasket stepped shells. Either sink may be `None` when
/// the caller stages the two halves at different points (gasket stock vs.
/// groove interior). Op ids (`alignment-lip:{i}` / `alignment-rabbet:{i}`)
/// match the historical per-compiler output exactly.
pub(super) fn emit_alignment_lip_ops(
    bottom_ops: Option<&mut Vec<BodyOp>>,
    top_ops: Option<&mut Vec<BodyOp>>,
    request: &AlignmentLipRequest<'_>,
) {
    if let Some(bottom_ops) = bottom_ops {
        bottom_ops.extend(request.outer.iter().enumerate().map(|(index, ring)| {
            alignment_lip_op(
                index,
                ring,
                request.seam_z,
                request.tongue_height,
                request.tongue_inset,
            )
        }));
    }
    if let Some(top_ops) = top_ops {
        top_ops.extend(
            request
                .rabbet_rings
                .iter()
                .enumerate()
                .map(|(index, ring)| {
                    alignment_rabbet_op(
                        index,
                        ring,
                        request.seam_z,
                        request.groove_depth,
                        request.groove_inset,
                    )
                }),
        );
    }
}

pub(super) fn cnc_body_contours(
    config: &MechanicalConfiguration,
    revision: u64,
    contours: Vec<Contour>,
    radius: Option<f64>,
    out: &mut CompiledEnclosure,
) -> Vec<Contour> {
    let clearance = config.clearance;
    let relief = dfm::cavity_clearance(clearance, radius) - clearance;
    if relief <= 0.0 {
        return contours;
    }
    match crate::mechanical::types::expanded_outline(&contours, relief, revision) {
        Ok(expanded) if expanded.len() == contours.len() => expanded,
        Ok(_) => {
            push_issue(
                out,
                "cnc-cavity-clearance",
                Severity::Error,
                "CNC corner clearance merges disconnected case regions.",
                vec![],
            );
            contours
        }
        Err(message) => {
            push_issue(
                out,
                "cnc-cavity-clearance",
                Severity::Error,
                &message,
                vec![],
            );
            contours
        }
    }
}

pub(super) fn enclosure_openings(
    ctx: &CompileContext<'_>,
    include_auto_openings: bool,
) -> (Vec<CaseOpening>, BTreeMap<String, FeatureSemantic>) {
    let mut feature_semantics = BTreeMap::new();
    let mut openings: Vec<CaseOpening> = ctx
        .config
        .openings
        .iter()
        .flatten()
        .map(MechanicalOpening::as_case_opening)
        .collect();
    openings.extend(ctx.profile_openings.iter().cloned());
    if include_auto_openings {
        for port in ctx.auto_openings {
            let idx = openings.len();
            openings.push(port.opening.clone());
            feature_semantics.insert(format!("opening:{idx}"), FeatureSemantic::PortCutout);
        }
    }
    (openings, feature_semantics)
}

fn validate_sheet_and_middle_frame(
    integrated: bool,
    sheet_bottom: bool,
    middle_frame: bool,
    out: &mut CompiledEnclosure,
) {
    if sheet_bottom && !middle_frame && !integrated {
        push_issue(
            out,
            "sheet-enclosure",
            Severity::Warning,
            "A sheet bottom without a middle frame leaves the assembly sides open.",
            vec!["bottom".into()],
        );
    }
    if middle_frame && (!sheet_bottom || integrated) {
        push_issue(
            out,
            "middle-frame-configuration",
            Severity::Error,
            "A separate middle frame requires a sheet bottom and a separate plate.",
            vec!["middle-frame".into()],
        );
    }
}

pub(super) fn build_base_enclosure(
    ctx: &CompileContext<'_>,
    is_gasket: bool,
    integrated: bool,
    sheet_bottom: bool,
    middle_frame: bool,
    out: &mut CompiledEnclosure,
) {
    build_base_bodies(
        ctx,
        BaseFlags {
            is_gasket,
            integrated,
            sheet_bottom,
            middle_frame,
            raise_tray_rim: false,
        },
        out,
    );
}

/// Tray base enclosure. A monolithic tub (neither integrated nor sheet
/// bottom) raises its perimeter wall from the plate underside to the
/// configured rim top instead of stopping flush at the plate.
pub(super) fn build_tray_enclosure(
    ctx: &CompileContext<'_>,
    integrated: bool,
    sheet_bottom: bool,
    middle_frame: bool,
    out: &mut CompiledEnclosure,
) {
    build_base_bodies(
        ctx,
        BaseFlags {
            is_gasket: false,
            integrated,
            sheet_bottom,
            middle_frame,
            raise_tray_rim: !integrated && !sheet_bottom,
        },
        out,
    );
}

#[derive(Clone, Copy)]
struct BaseFlags {
    is_gasket: bool,
    integrated: bool,
    sheet_bottom: bool,
    middle_frame: bool,
    raise_tray_rim: bool,
}

fn build_base_bodies(ctx: &CompileContext<'_>, flags: BaseFlags, out: &mut CompiledEnclosure) {
    let BaseFlags {
        is_gasket,
        integrated,
        sheet_bottom,
        middle_frame,
        raise_tray_rim,
    } = flags;
    let config = ctx.config;
    let datums = ctx.datums;
    let revision = ctx.document.revision;

    out.stack.extend(build_stack(
        config,
        datums.pcb_bottom,
        datums.bottom_foam_z,
        datums.battery_z,
        datums.battery_height,
        datums.bottom_z,
    ));

    validate_sheet_and_middle_frame(integrated, sheet_bottom, middle_frame, out);

    // Walled bodies rise from the floor to the plate underside, less the
    // gasket's downward travel.
    let nominal_wall = config.plate_to_pcb
        - datums.floor_z
        - if is_gasket {
            config
                .architecture
                .gasket_compression()
                .map_or(0.0, |compression| compression.downward_travel_mm)
        } else {
            0.0
        };
    // Raw auto-ports are left to Stage 3 port fitting; only manual and
    // profile openings are cut here.
    let (manual, _) = enclosure_openings(ctx, false);

    if config.plate_thickness > 0.0 {
        let plate = if integrated {
            let radius = dfm::cavity_corner_radius(config, "plate", nominal_wall);
            let contours =
                cnc_body_contours(config, revision, ctx.plate_contours.to_vec(), radius, out);
            lid_shell(
                ctx,
                ShellSpec {
                    id: "plate",
                    name: "plate",
                    role: BodyRole::Plate,
                    z: datums.bottom_z + datums.bottom_thickness,
                    thickness: config.plate_thickness,
                    wall_height: nominal_wall,
                    wall_thickness: config.wall_thickness,
                    radius,
                    contours,
                },
            )
            .map(|mut plate| {
                push_opening_ops(&mut plate, &manual, None);
                // The integrated frame cavity can leave the switch plate as
                // a separate island from its surrounding frame band.
                plate.body.allow_multi_shell = true;
                plate
            })
        } else {
            let contours =
                cnc_body_contours(config, revision, ctx.plate_contours.to_vec(), None, out);
            flat_body(
                ctx,
                "plate",
                "plate",
                BodyRole::Plate,
                config.plate_to_pcb,
                config.plate_thickness,
                contours,
            )
        };
        push_built(
            out,
            "plate",
            plate.map(|mut plate| {
                plate.body.wall_thickness = Some(config.wall_thickness);
                plate
            }),
        );
    }

    if datums.bottom_thickness > 0.0 {
        let tray = !integrated && !sheet_bottom;
        let mut wall_height = (!integrated).then_some(nominal_wall);
        let mut radius = if tray {
            dfm::cavity_corner_radius(config, "bottom", nominal_wall)
        } else {
            None
        };
        let mut contours =
            cnc_body_contours(config, revision, ctx.frame_contours.to_vec(), radius, out);
        if raise_tray_rim {
            let rim_wall = tray_rim_wall_height(ctx, out);
            // The deeper recessed pocket needs a corner radius solved for its
            // true depth (the CNC depth-to-radius rule), not the nominal
            // shallow-wall radius, plus the matching outer CNC relief so the
            // rounded cavity stays clear of sharp PCB corners.
            let new_radius = dfm::cavity_corner_radius(config, "bottom", rim_wall);
            let old_relief = dfm::cavity_clearance(config.clearance, radius) - config.clearance;
            let new_relief = dfm::cavity_clearance(config.clearance, new_radius) - config.clearance;
            if new_relief > old_relief + 1e-9 {
                match crate::mechanical::types::expanded_outline(
                    &contours,
                    new_relief - old_relief,
                    revision,
                ) {
                    Ok(expanded) if expanded.len() == contours.len() => contours = expanded,
                    Ok(_) => push_issue(
                        out,
                        "cnc-cavity-clearance",
                        Severity::Error,
                        "CNC corner clearance merges disconnected case regions.",
                        vec![],
                    ),
                    Err(message) => push_issue(
                        out,
                        "cnc-cavity-clearance",
                        Severity::Error,
                        &message,
                        vec![],
                    ),
                }
            }
            wall_height = Some(rim_wall);
            radius = new_radius;
        }
        let bottom = bottom_shell(
            ctx,
            ShellSpec {
                id: "bottom",
                name: "bottom",
                role: BodyRole::BottomCase,
                z: datums.bottom_z,
                thickness: datums.bottom_thickness,
                wall_height: if tray {
                    wall_height.unwrap_or(0.0)
                } else {
                    0.0
                },
                wall_thickness: config.wall_thickness,
                radius,
                contours,
            },
            &mut out.diagnostics,
        )
        .map(|mut bottom| {
            bottom.body.wall_height = wall_height;
            if !integrated {
                push_opening_ops(&mut bottom, &manual, None);
            }
            bottom
        });
        push_built(out, "bottom", bottom);
    }

    for (id, z, thickness, contours) in [
        (
            "plate-foam",
            datums.plate_foam_z,
            config.plate_foam_thickness,
            ctx.plate_foam_contours,
        ),
        (
            "bottom-foam",
            datums.bottom_foam_z,
            config.bottom_foam_thickness,
            ctx.bottom_foam_contours,
        ),
    ] {
        if thickness <= 0.0 {
            continue;
        }
        let contours = cnc_body_contours(config, revision, contours.to_vec(), None, out);
        let foam =
            flat_body(ctx, id, id, BodyRole::Foam, z, thickness, contours).map(|mut foam| {
                foam.body.wall_thickness = Some(config.wall_thickness);
                foam.body.explosion_group = Some(match id {
                    "plate-foam" => crate::model::ExplosionGroup::Plate,
                    _ => crate::model::ExplosionGroup::BottomShell,
                });
                foam
            });
        push_built(out, id, foam);
    }

    if sheet_bottom && middle_frame && !integrated {
        build_middle_frame(ctx, out);
    }
}

/// Inputs for one housing body built through [`ShellBuilder`].
pub(super) struct ShellSpec<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub role: BodyRole,
    /// Nominal base: the bottom of a floor slab or of a lid's wall band.
    pub z: f64,
    /// Floor (tray) or roof (lid) slab thickness.
    pub thickness: f64,
    /// Wall band above the floor (tray) or below the roof (lid); `0.0` for a
    /// flat slab.
    pub wall_height: f64,
    pub wall_thickness: f64,
    pub radius: Option<f64>,
    pub contours: Vec<Contour>,
}

/// Push a built body, or block generation with a
/// `mechanical:shell-lowering:{id}` error when its ops could not be built.
pub(super) fn push_built(out: &mut CompiledEnclosure, id: &str, body: Result<CaseIR, String>) {
    match body {
        Ok(body) => out.bodies.push(body),
        Err(message) => push_issue(
            out,
            &format!("shell-lowering:{id}"),
            Severity::Error,
            &message,
            vec![id.into()],
        ),
    }
}

/// Flat sheet body (`plate:{i}` extrusions): plates, foams, spacers, and
/// sandwich switch-plate layers.
pub(super) fn flat_body(
    ctx: &CompileContext<'_>,
    id: &str,
    name: &str,
    role: BodyRole,
    z: f64,
    thickness: f64,
    contours: Vec<Contour>,
) -> Result<CaseIR, String> {
    Ok(ShellBuilder::flat_plate(
        ctx.document.revision,
        id,
        name,
        ctx.config.board_id.clone(),
        role,
        z,
        thickness,
        contours,
    )?
    .build())
}

/// Flat housing layer (`shell-stock:{i}` extrusions, `BodyRole::Plate`):
/// bezels without a skirt, the middle frame, and sandwich layers.
pub(super) fn flat_shell(
    ctx: &CompileContext<'_>,
    id: &str,
    name: &str,
    role: BodyRole,
    z: f64,
    thickness: f64,
    contours: Vec<Contour>,
) -> Result<CaseIR, String> {
    let mut builder = ShellBuilder::multi_band_shell(
        ctx.document.revision,
        id,
        name,
        ctx.config.board_id.clone(),
        role,
        z,
        thickness,
        None,
        None,
        contours.clone(),
    );
    builder.extrude_band("shell-stock", &contours, z, z + thickness, None)?;
    let mut body = builder.build();
    Ok(body)
}

/// Lid with its walls below the roof slab: `shell-stock:{i}` over
/// `[z, z + wall_height + thickness]`, then arc-filleted `cavity:{i}:{j}`
/// windows offset `wall_thickness` inside each exterior over the wall band.
pub(super) fn lid_shell(ctx: &CompileContext<'_>, spec: ShellSpec<'_>) -> Result<CaseIR, String> {
    let ShellSpec {
        id,
        name,
        role,
        z,
        thickness,
        wall_height,
        wall_thickness,
        radius,
        contours,
    } = spec;
    let wall_top = z + wall_height.max(0.0);
    let mut builder = ShellBuilder::multi_band_shell(
        ctx.document.revision,
        id,
        name,
        ctx.config.board_id.clone(),
        role,
        z,
        thickness,
        Some(wall_height),
        Some(wall_thickness),
        contours.clone(),
    );
    builder.extrude_band("shell-stock", &contours, z, wall_top + thickness, None)?;
    if wall_top > z {
        for (i, (outer, _)) in crate::case::group_outer_and_holes(&contours, id)?
            .into_iter()
            .enumerate()
        {
            for (j, ring) in filleted_cavity_rings(&outer, wall_thickness, radius, id)?
                .into_iter()
                .enumerate()
            {
                builder.subtract_prism(&format!("cavity:{i}:{j}"), ring, z, wall_top, None);
            }
        }
    }
    let mut body = builder.build();
    Ok(body)
}

/// Bottom housing through [`ShellBuilder::walled_tub`]: floor slab plus an
/// optional arc-filleted wall band (`wall_height == 0.0` leaves a flat floor
/// slab). With an underside tilt the stock extrudes from below the deepest
/// wedge corner of the final `contours`.
pub(super) fn bottom_shell(
    ctx: &CompileContext<'_>,
    spec: ShellSpec<'_>,
    diagnostics: &mut Vec<Finding>,
) -> Result<CaseIR, String> {
    let floor = spec.z + spec.thickness;
    let underside = bottom_underside(ctx, &spec.contours, spec.z, floor, spec.id, diagnostics);
    let mut body = ShellBuilder::walled_tub(
        ctx.document.revision,
        spec.id,
        spec.name,
        ctx.config.board_id.clone(),
        spec.z,
        floor,
        floor + spec.wall_height.max(0.0),
        spec.wall_thickness,
        spec.radius,
        underside,
        spec.contours,
    )?
    .build();
    body.body.role = spec.role;
    Ok(body)
}

/// Underside tilt resolved on a bottom shell's final exterior, or `None` when
/// the exterior profile carries no typing/tenting angle.
pub(super) fn bottom_underside(
    ctx: &CompileContext<'_>,
    contours: &[Contour],
    base: f64,
    floor: f64,
    id: &str,
    diagnostics: &mut Vec<Finding>,
) -> Option<ResolvedUnderside> {
    if !ctx.has_underside_tilt() {
        return None;
    }
    ResolvedUnderside::resolve(
        ctx.config,
        ctx.datums,
        contours,
        base,
        floor,
        None,
        id,
        diagnostics,
    )
}

/// Inner cavity windows `wall_thickness` inside `outer`, as exact rings with
/// arc fillets of `radius` when the profile accepts them.
pub(super) fn filleted_cavity_rings(
    outer: &[Vec2],
    wall_thickness: f64,
    radius: Option<f64>,
    id: &str,
) -> Result<Vec<ExactRing>, String> {
    let raw = crate::case::offset_polygon(outer, -wall_thickness, id)?;
    let filleted = radius.and_then(|radius| {
        crate::case::fillet_profile_with_arcs(outer, &raw, outer, radius, false)
    });
    Ok(match filleted {
        Some(((_, sampled), (_, exact))) => sampled
            .iter()
            .enumerate()
            .map(|(j, points)| {
                exact
                    .get(j)
                    .filter(|ring| has_arcs(ring))
                    .cloned()
                    .unwrap_or_else(|| ExactRing::from_polygon(points))
            })
            .collect(),
        None => raw
            .iter()
            .map(|points| ExactRing::from_polygon(points))
            .collect(),
    })
}

pub(super) fn has_arcs(ring: &ExactRing) -> bool {
    ring.segments
        .iter()
        .any(|segment| matches!(segment, RingSegment::Arc { .. }))
}

/// Cut manual/profile openings into `body` as `opening:{index}` prisms,
/// clipped to `band` when given.
pub(super) fn push_opening_ops(
    body: &mut CaseIR,
    openings: &[CaseOpening],
    band: Option<(f64, f64)>,
) {
    let mut index = 0;
    for opening in openings {
        let span = match band {
            Some((lo, hi)) => clip_z(opening, lo, hi),
            None => Some((opening.z, opening.z + opening.height)),
        };
        let Some((z_min, z_max)) = span else {
            continue;
        };
        let ops = &mut body.body.ops;
        ops.push(BodyOp::SubtractPrism {
            id: format!("opening:{index}:{}", ops.len()),
            ring: ExactRing::from_polygon(&opening.points),
            z_min,
            z_max,
            semantic: None,
        });
        index += 1;
    }
}

/// Pure single-pass middle-frame ring builder (outer perimeter + inward `-wall_thickness` cutout).
pub(super) fn build_middle_frame(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure) {
    let config = ctx.config;
    let revision = ctx.document.revision;
    let frame_z = ctx.datums.floor_z;
    let frame_thickness = config.plate_to_pcb - frame_z;
    let cavity_corner_radius = dfm::cavity_corner_radius(config, "middle-frame", frame_thickness);
    let outer_only_raw: Vec<Contour> = ctx
        .frame_contours
        .iter()
        .filter(|contour| !contour.hole)
        .cloned()
        .collect();
    let outer_contours =
        cnc_body_contours(config, revision, outer_only_raw, cavity_corner_radius, out);
    let mut holes = Vec::new();
    for outer in &outer_contours {
        let region_holes = match crate::case::offset_polygon(
            &outer.points,
            -config.wall_thickness,
            "middle-frame",
        ) {
            Ok(rings) => rings,
            Err(message) => {
                push_issue(
                    out,
                    "middle-frame-preparation",
                    Severity::Error,
                    &message,
                    vec!["middle-frame".into()],
                );
                return;
            }
        };
        // Sampled fillets keep the frame's legacy faceted window walls.
        let final_holes = if let Some(radius) = cavity_corner_radius
            && !region_holes.is_empty()
        {
            crate::case::fillet_profile(&outer.points, &region_holes, &outer.points, radius, false)
                .map_or(region_holes, |(_, rounded)| rounded)
        } else {
            region_holes
        };
        for points in final_holes {
            holes.push(Contour { hole: true, points });
        }
    }
    let mut rings = outer_contours;
    rings.extend(holes);

    let (manual, _) = enclosure_openings(ctx, false);
    let frame = flat_shell(
        ctx,
        "middle-frame",
        "Middle frame",
        BodyRole::MidLayer,
        frame_z,
        frame_thickness,
        rings,
    )
    .map(|mut frame| {
        frame.body.wall_thickness = Some(config.wall_thickness);
        let _ = cavity_corner_radius;
        push_opening_ops(&mut frame, &manual, None);
        frame
    });
    push_built(out, "middle-frame", frame);
    out.stack.push(MechanicalStackLayer {
        id: "middle-frame".into(),
        z: frame_z,
        thickness: frame_thickness,
    });
}

pub(super) fn push_spacer_bodies(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure) {
    for support in ctx.suspension_bosses {
        let (Some(diameter), Some(support_height)) = (support.boss_diameter, support.height) else {
            continue;
        };
        if support.kind != MountKind::Boss || support_height <= 0.0 {
            continue;
        }
        let ring = |d: f64, hole: bool| Contour {
            hole,
            points: crate::geometry2d::regular_polygon(support.at, d / 2.0, d / 2.0, 64, true),
        };
        let id = format!("spacer:{}", support.id);
        let spacer = flat_body(
            ctx,
            &id,
            &id,
            BodyRole::Spacer,
            ctx.datums.floor_z,
            support_height,
            vec![ring(diameter, false), ring(support.hole_diameter, true)],
        );
        push_built(out, &id, spacer);
        out.stack.push(MechanicalStackLayer {
            id,
            z: ctx.datums.floor_z,
            thickness: support_height,
        });
    }
}

pub(super) fn closure_joint(
    mount: &Mount,
    datums: &EnclosureDatums,
    clearance: f64,
    receiver_body_id: &str,
    pass_through_body_ids: Vec<String>,
    needs_pcb_hole: bool,
) -> JointSpec {
    let boss = mount.kind == MountKind::Boss;
    let height = if boss {
        mount.height.unwrap_or(0.0)
    } else {
        0.0
    };
    let pcb_keepout_diameter = mount
        .boss_diameter
        .map(|diameter| diameter + 2.0 * clearance);
    JointSpec {
        id: mount.id.clone(),
        kind: JointKind::ClosureScrew,
        at: mount.at,
        axis: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 1.0,
        },
        z_from: datums.floor_z,
        z_to: datums.floor_z + height,
        hole_diameter: mount.hole_diameter,
        boss_diameter: if boss { mount.boss_diameter } else { None },
        receiver_body_id: receiver_body_id.into(),
        pass_through_body_ids,
        needs_pcb_hole,
        pcb_keepout_diameter,
        hardware: None,
    }
}

pub(super) fn suspension_joint(
    mount: &Mount,
    kind: JointKind,
    datums: &EnclosureDatums,
    config: &MechanicalConfiguration,
) -> JointSpec {
    let z_to = if mount.kind == MountKind::Boss {
        match kind {
            JointKind::TrayStandoff => datums.pcb_bottom,
            _ => datums.plate_bottom,
        }
    } else {
        datums.floor_z
    };
    // Preserve the configured boss clearance on the PCB even for zero-standoff mounts
    // whose mechanical body feature downgraded to a plain hole.
    let pcb_keepout_diameter = config
        .mounts
        .iter()
        .find(|configured| configured.id == mount.id)
        .and_then(|configured| configured.boss_diameter)
        .or(mount.boss_diameter)
        .map(|diameter| diameter + 2.0 * config.clearance);
    JointSpec {
        id: mount.id.clone(),
        kind,
        at: mount.at,
        axis: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 1.0,
        },
        z_from: datums.floor_z,
        z_to,
        hole_diameter: mount.hole_diameter,
        boss_diameter: mount.boss_diameter,
        receiver_body_id: "bottom".into(),
        pass_through_body_ids: if kind == JointKind::RigidSupport {
            vec!["plate".into()]
        } else {
            Vec::new()
        },
        needs_pcb_hole: true,
        pcb_keepout_diameter,
        hardware: None,
    }
}

fn push_suspension_joints(
    ctx: &CompileContext<'_>,
    suspension_kind: JointKind,
    out: &mut CompiledEnclosure,
) {
    for mount in ctx.suspension_bosses {
        out.joints.push(suspension_joint(
            mount,
            suspension_kind,
            ctx.datums,
            ctx.config,
        ));
    }
}

pub(super) fn emit_suspension_and_closure_joints(
    ctx: &CompileContext<'_>,
    suspension_kind: JointKind,
    integrated: bool,
    has_middle_frame: bool,
    out: &mut CompiledEnclosure,
) {
    let mut pass_through = Vec::new();
    if !integrated {
        pass_through.push("plate".to_string());
        if has_middle_frame {
            pass_through.push("middle-frame".to_string());
        }
    }
    for closure in ctx.config.active_closure_mounts() {
        out.joints.push(closure_joint(
            &closure.mount,
            ctx.datums,
            ctx.config.clearance,
            "bottom",
            pass_through.clone(),
            true,
        ));
    }
    push_suspension_joints(ctx, suspension_kind, out);
    if integrated {
        for closure in ctx.config.active_closure_mounts() {
            out.joints.push(closure_joint(
                &closure.mount,
                ctx.datums,
                ctx.config.clearance,
                "plate",
                Vec::new(),
                false,
            ));
        }
    }
}

/// Monolithic tray joints: floor-post PCB standoffs only (a monolithic single-piece
/// tray has no upper shell to close, so shell closure joints are omitted).
pub(super) fn emit_tray_monolithic_joints(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure) {
    if ctx.config.active_closure_mounts().next().is_some() {
        push_issue(
            out,
            "tray-closure-mounts",
            Severity::Warning,
            "Monolithic tray cases have no upper shell; authored closure mounts are ignored in favor of PCB floor standoffs.",
            vec!["bottom".into()],
        );
    }
    push_suspension_joints(ctx, JointKind::TrayStandoff, out);
}

/// Wall height of a monolithic tray tub raised from the floor to the
/// configured rim top (not just the plate underside).
fn tray_rim_wall_height(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure) -> f64 {
    let plate_top = ctx.datums.plate_top;
    let (profile, rim_height_mm) = match &ctx.config.architecture {
        EnclosureArchitecture::Tray {
            profile,
            rim_height_mm,
        } => (*profile, *rim_height_mm),
        _ => (TrayProfile::default(), None),
    };
    let default_top = match profile {
        TrayProfile::Recessed => TRAY_RECESSED_RIM_TOP_MM,
        TrayProfile::LowProfile => plate_top - 0.5,
    };
    let min_rim_top = plate_top - 0.5;
    let mut rim_top = default_top;
    if let Some(authored) = rim_height_mm {
        if authored.is_finite() && authored >= min_rim_top - 1e-6 {
            rim_top = authored;
        } else {
            push_issue(
                out,
                "tray-rim-height",
                Severity::Error,
                &format!(
                    "The tray rim height ({authored:.2} mm) must be at least {min_rim_top:.2} mm so the rim encloses the switch plate."
                ),
                vec!["bottom".into()],
            );
        }
    }
    (rim_top - ctx.datums.floor_z).max(0.0)
}

/// Whether `body` is the separate flat switch plate (not an integrated
/// plate frame with walls).
fn is_flat_plate(body: &CaseBody) -> bool {
    body.role == BodyRole::Plate && body.wall_height.unwrap_or(0.0) <= 0.0
}

/// Cuts coaxial driver-access holes into the captive switch plate above each
/// tray floor post, so top-entry screws can be driven from above through the
/// plate into the PCB and standoffs. A hole is cut only when the full disc
/// lies inside plate material with a manufacturable web to the outline,
/// switch cutouts, and neighboring driver holes.
pub(super) fn add_tray_plate_driver_holes(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure) {
    use crate::geometry2d::{inside_outline, regular_polygon};
    let radius = TRAY_PLATE_DRIVER_HOLE_MM / 2.0;
    let web = dfm::minimum_web(ctx.config);
    let Some(index) = out
        .bodies
        .iter()
        .position(|entry| is_flat_plate(&entry.body))
    else {
        return;
    };
    let plate = &out.bodies[index];
    let mut holes: Vec<(&Mount, Vec<Vec2>)> = Vec::new();
    let mut blocked_standoffs: Vec<String> = Vec::new();
    for mount in ctx
        .suspension_bosses
        .iter()
        .filter(|mount| mount.kind == MountKind::Boss)
    {
        if !inside_outline(mount.at, &plate.contours) {
            continue;
        }
        let clear_of_plate = plate.contours.iter().all(|ring| {
            crate::mechanical::keepouts::edge_distance(&ring.points, mount.at) > radius + web
        });
        let clear_of_holes = holes.iter().all(|(_, ring)| {
            crate::mechanical::keepouts::edge_distance(ring, mount.at) > 2.0 * radius + web
        });
        if !clear_of_plate || !clear_of_holes {
            blocked_standoffs.push(mount.id.clone());
            continue;
        }
        holes.push((mount, regular_polygon(mount.at, radius, radius, 64, true)));
    }
    if !blocked_standoffs.is_empty() {
        push_issue(
            out,
            "tray-driver-access",
            Severity::Warning,
            "One or more tray standoffs sit too close to plate cutouts for a coaxial driver-access hole; fasten the PCB to the tray before snapping switches into the plate, or move the standoff.",
            blocked_standoffs,
        );
    }
    let plate = &mut out.bodies[index];
    let z_min = plate.body.z.unwrap_or(0.0);
    let z_max = z_min + plate.body.thickness;
    for (mount, points) in holes {
        // The analytic cylinder cuts the plate; the sampled ring keeps the
        // plate profile (contours, FR4/DXF export) in step with it.
        let ops = &mut plate.body.ops;
        ops.push(BodyOp::SubtractCylinder {
            id: format!("driver-access:{}", mount.id),
            at: mount.at,
            radius,
            z_min,
            z_max,
            semantic: Some(FeatureSemantic::AccessHole),
        });
        let hole = Contour { hole: true, points };
        plate.contours.push(hole.clone());
        if let Some(current) = out.plate_contours.as_mut() {
            current.push(hole.clone());
        }
        if let Some(nominal) = out.nominal_plate_contours.as_mut() {
            nominal.push(hole);
        }
    }
}

pub(super) fn apply_opening_allowance(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure) {
    let mut staging =
        crate::mechanical::profiles::empty_assembly(ctx.document.revision, ctx.plate_contours);
    staging.case.bodies = std::mem::take(&mut out.bodies);
    let nominal: Vec<Option<Vec<Contour>>> = staging
        .case
        .bodies
        .iter()
        .map(|entry| is_flat_plate(&entry.body).then(|| entry.contours.clone()))
        .collect();
    crate::mechanical_checks::apply_allowance(ctx.config, &mut staging);
    // The allowance rewrites the plate profile; re-extrude its stock to match.
    for (entry, nominal) in staging.case.bodies.iter_mut().zip(nominal) {
        if nominal.is_some_and(|nominal| nominal != entry.contours)
            && let Err(message) = ShellBuilder::rebuild_flat_extrudes(entry, entry.contours.clone())
        {
            staging.diagnostics.push(Finding {
                id: format!("mechanical:shell-lowering:{}", entry.body.id),
                severity: Severity::Error,
                scope: Scope::Case,
                message,
                target_ids: vec![entry.body.id.clone()],
            });
            staging.generation_blocked = true;
        }
    }
    out.bodies = staging.case.bodies;
    out.plate_contours = Some(staging.plate_contours);
    out.nominal_plate_contours = Some(staging.nominal_plate_contours);
    out.diagnostics.extend(staging.diagnostics);
    out.generation_blocked |= staging.generation_blocked;
}

use crate::geometry::{BooleanOverlayRule, overlay_fixed_scale};
use crate::geometry2d::{paths, shapes_ref_to_contours};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PlateMount {
    Separate,
    Top,
    Bottom,
    Integrated,
}

pub(super) fn profile_overlay(
    subject: &[Contour],
    clip: &[Contour],
    rule: BooleanOverlayRule,
) -> Result<Vec<Contour>, String> {
    let shapes = overlay_fixed_scale(&paths(subject), &paths(clip), rule)?;
    Ok(shapes_ref_to_contours(&shapes))
}

pub(super) fn intersection(subject: &[Contour], clip: &[Contour]) -> Result<Vec<Contour>, String> {
    profile_overlay(subject, clip, BooleanOverlayRule::Intersect)
}

pub(super) fn difference(subject: &[Contour], clip: &[Contour]) -> Result<Vec<Contour>, String> {
    profile_overlay(subject, clip, BooleanOverlayRule::Difference)
}

pub(super) fn clip_z(opening: &CaseOpening, lo: f64, hi: f64) -> Option<(f64, f64)> {
    let lo = opening.z.max(lo);
    let hi = (opening.z + opening.height).min(hi);
    (hi > lo).then_some((lo, hi))
}

// --- relocated from two_piece.rs ---
pub fn outer_rings(contours: &[Contour]) -> Vec<Contour> {
    contours.iter().filter(|ring| !ring.hole).cloned().collect()
}

pub fn inset_windows(
    outer: &[Contour],
    inset: f64,
    id: &str,
) -> Result<Vec<Contour>, String> {
    let mut windows = Vec::new();
    for ring in outer {
        windows.extend(
            crate::case::offset_polygon(&ring.points, -inset, id)?
                .into_iter()
                .map(solid_contour),
        );
    }
    if windows.is_empty() {
        return Err(format!("The wall inset leaves no opening in '{id}'."));
    }
    Ok(windows)
}

/// Net signed area of a contour set (solids positive, holes negative).
pub fn contours_area(contours: &[Contour]) -> f64 {
    contours
        .iter()
        .map(|ring| {
            let area = polygon_signed_area(&ring.points).abs();
            if ring.hole { -area } else { area }
        })
        .sum()
}

/// Outcome of resolving a requested bezel overhang against the cavity.
pub(super) struct OverhangInset {
    /// Window rings after the effective inset.
    pub(super) inset: Vec<Contour>,
    /// Inset actually applied; below the request when the requested inset
    /// would leave no opening at all.
    pub(super) effective: f64,
    /// Smallest overhang at which the keycap clearance already contains the
    /// whole inset, so larger values change nothing. Present only when the
    /// requested (unclamped) value reached that point.
    pub(super) saturated_at: Option<f64>,
}

/// Apply a bezel overhang, clamping it to the largest inset that still leaves
/// an opening instead of silently dropping the overhang when the requested
/// inset collapses every ring, and report where keycap clearance saturates it.
pub fn overhang_inset(
    window_base: &[Contour],
    keycap_clearance: &[Contour],
    requested: f64,
) -> Result<OverhangInset, String> {
    const TOLERANCE: f64 = 0.05;
    let try_inset = |amount: f64| inset_windows(window_base, amount, "top-bezel-overhang");
    let (inset, effective) = match try_inset(requested) {
        Ok(inset) => (inset, requested),
        Err(_) => {
            // Erosion is monotone: any smaller inset that works is a floor.
            let (mut lo, mut hi) = (0.0, requested);
            let mut best = try_inset(0.0)?;
            while hi - lo > TOLERANCE {
                let mid = (lo + hi) / 2.0;
                match try_inset(mid) {
                    Ok(candidate) => {
                        best = candidate;
                        lo = mid;
                    }
                    Err(_) => hi = mid,
                }
            }
            (best, lo)
        }
    };
    let subset = |candidate: &[Contour]| -> Result<bool, String> {
        Ok(contours_area(&difference(candidate, keycap_clearance)?) <= 0.01)
    };
    let mut saturated_at = None;
    if effective >= requested && subset(&inset)? {
        // Erosion is nested, so containment is monotone in the amount.
        let (mut lo, mut hi) = (0.0, requested);
        while hi - lo > TOLERANCE {
            let mid = (lo + hi) / 2.0;
            match try_inset(mid) {
                Ok(candidate) if subset(&candidate)? => hi = mid,
                _ => lo = mid,
            }
        }
        saturated_at = Some(hi);
    }
    Ok(OverhangInset {
        inset,
        effective,
        saturated_at,
    })
}

/// Windows are already clipped to the interior. Keep the shared exterior coordinates
/// verbatim, including when a window contains a solid blocker island.
pub fn frame_profile(outer: &[Contour], windows: &[Contour]) -> Vec<Contour> {
    let mut contours = outer.to_vec();
    contours.extend(windows.iter().cloned().map(|mut ring| {
        ring.hole = !ring.hole;
        ring
    }));
    contours
}

/// Check the whole fastener footprint against the profile without building a
/// throwaway 16-gon boolean: the disc lies inside exactly when its center is
/// inside and every ring stays at least a radius away.
pub fn profile_contains(contours: &[Contour], at: Vec2, radius: f64) -> bool {
    inside_outline(at, contours)
        && contours
            .iter()
            .all(|ring| edge_distance(&ring.points, at) >= radius)
}

pub fn cut_window(windows: &[Contour], points: Vec<Vec2>) -> Result<Vec<Contour>, String> {
    difference(windows, &[solid_contour(points)])
}

pub fn blocker_windows(
    ctx: &CompileContext<'_>,
    blocker: &BlockerSpec,
    cavity: &[Contour],
) -> Result<Vec<Contour>, String> {
    // Keycap windows on a standard pitch leave webs far thinner than the
    // top case can print (19 mm windows on a 19.05 mm pitch leave 0.05 mm).
    // Grow each window by half the minimum web, union, then shrink back, so
    // neighbours closer than that web share one opening instead of a sliver.
    let bridge = dfm::process_profile(ctx.config, "top-case").map_or(0.8, |profile| {
        dfm::DfmRuleSet::for_profile(profile).min_web.0
    });
    let mut windows: Vec<Contour> = Vec::new();
    // Running AABB of the accumulated windows. A new keycap rectangle strictly
    // outside it unions by concatenation with no overlay call; overlapping
    // rectangles fall back to the boolean union. Touching rectangles also
    // take the overlay path so shared edges merge exactly as before.
    let mut bounds: Option<(Vec2, Vec2)> = None;
    if let Some(board) = ctx
        .document
        .boards
        .iter()
        .find(|board| board.id == ctx.config.board_id)
    {
        for part in ctx
            .document
            .parts
            .iter()
            .filter(|part| board.part_ids.contains(&part.id))
        {
            let Some(definition) = ctx
                .document
                .definitions
                .iter()
                .find(|definition| definition.id == part.definition_id)
            else {
                continue;
            };
            if !is_switch_position(part, definition) {
                continue;
            }
            let size = part
                .keycap
                .or(definition.keycap)
                .unwrap_or(Vec2 { x: 18.0, y: 18.0 });
            let gap = 2.0 * blocker.gap_mm + bridge;
            let points = centered_rect(Vec2 {
                x: size.x + gap,
                y: size.y + gap,
            })
            .map(|point| part_to_world(point, &part.pose, part.side.clone()))
            .to_vec();
            let (lo, hi) = points_bounds(&points);
            let disjoint = match bounds {
                Some((blo, bhi)) => hi.x < blo.x || lo.x > bhi.x || hi.y < blo.y || lo.y > bhi.y,
                None => true,
            };
            if disjoint {
                windows.push(solid_contour(points));
            } else {
                windows = profile_overlay(
                    &windows,
                    &[solid_contour(points)],
                    BooleanOverlayRule::Union,
                )?;
            }
            bounds = Some(match bounds {
                Some((blo, bhi)) => (
                    Vec2 {
                        x: blo.x.min(lo.x),
                        y: blo.y.min(lo.y),
                    },
                    Vec2 {
                        x: bhi.x.max(hi.x),
                        y: bhi.y.max(hi.y),
                    },
                ),
                None => (lo, hi),
            });
        }
    }
    if windows.is_empty() {
        windows = cavity.to_vec();
    } else {
        windows = intersection(&erode_windows(&windows, bridge / 2.0)?, cavity)?;
    }
    for region in &blocker.blocked_regions {
        windows = cut_window(&windows, region.clone())?;
    }
    Ok(windows)
}

/// Shrink window outlines by `amount` and grow any material island inside them.
pub fn erode_windows(windows: &[Contour], amount: f64) -> Result<Vec<Contour>, String> {
    let (mut openings, mut islands) = (Vec::new(), Vec::new());
    for ring in windows {
        let mut points = ring.points.clone();
        if polygon_signed_area(&points) < 0.0 {
            points.reverse();
        }
        let delta = if ring.hole { amount } else { -amount };
        let target = if ring.hole {
            &mut islands
        } else {
            &mut openings
        };
        target.extend(
            crate::case::offset_polygon(&points, delta, "top-case-blocker")?
                .into_iter()
                .map(solid_contour),
        );
    }
    if islands.is_empty() {
        Ok(openings)
    } else {
        difference(&openings, &islands)
    }
}

/// Reserve a connected pad wherever a fastener would otherwise land in a window.
/// The pad reaches the nearest edge so a window never leaves a loose island at a
/// bolt. Bridging is only for a pad that is not solidly joined to frame material:
/// a pad overlapping the frame by at least `min_web` needs just its disc cut from
/// the window, otherwise the bridge tab stretches across the opening (further
/// still once bezel overhang moves the window edge inboard), defeating the
/// coverage the overhang asks for.
pub fn reserve_fastener_material(
    windows: &mut Vec<Contour>,
    mount: &Mount,
    min_web: f64,
) -> Result<(), String> {
    let radius = mount.boss_diameter.unwrap_or(mount.hole_diameter + 1.6) / 2.0;
    let circumscribed = radius / (std::f64::consts::PI / 16.0).cos();
    let pad = regular_polygon(mount.at, circumscribed, circumscribed, 16, true);
    // A disc centred `d` inside the window edge joins the frame along a chord of
    // 2·sqrt(r² − d²). Below the minimum web that neck is as loose as an island
    // (which is the d ≥ r case), so it gets the bridge too.
    let solid_join = (radius * radius - (min_web / 2.0).powi(2)).max(0.0).sqrt();
    let needs_bridge = inside_outline(mount.at, windows)
        && windows
            .iter()
            .all(|ring| edge_distance(&ring.points, mount.at) > solid_join);
    let pad = if needs_bridge {
        connected_pad(mount.at, radius, windows)
    } else {
        pad
    };
    *windows = cut_window(windows, pad)?;
    Ok(())
}

pub fn connected_pad(at: Vec2, radius: f64, bridge_to: &[Contour]) -> Vec<Vec2> {
    let circumscribed = radius / (std::f64::consts::PI / 16.0).cos();
    let pad = regular_polygon(at, circumscribed, circumscribed, 16, true);
    let nearest = bridge_to
        .iter()
        .flat_map(|ring| {
            ring.points
                .iter()
                .zip(ring.points.iter().cycle().skip(1))
                .filter_map(|(&a, &b)| {
                    let delta = sub(b, a);
                    let length_sq = delta.x * delta.x + delta.y * delta.y;
                    let offset = sub(at, a);
                    (length_sq > 0.0).then(|| {
                        add(
                            a,
                            scale(
                                delta,
                                ((offset.x * delta.x + offset.y * delta.y) / length_sq)
                                    .clamp(0.0, 1.0),
                            ),
                        )
                    })
                })
        })
        .min_by(|a, b| distance(*a, at).total_cmp(&distance(*b, at)));
    let Some(edge) = nearest else { return pad };
    convex_hull(
        pad.into_iter()
            .chain(regular_polygon(edge, radius, radius, 16, true))
            .collect(),
    )
}

pub fn add_blind_closure_seats(
    ctx: &CompileContext<'_>,
    top: &mut CaseIR,
    closures: &[Mount],
    seam: f64,
    seat_depth: f64,
) -> Result<(), (&'static str, String)> {
    require_land(
        closures.is_empty() || mounts::can_receive_blind_screw(ctx.config, "top-case"),
        "blind-receiver",
        || "Select a solid upper-shell process for the blind closure receivers.",
    )?;
    for mount in closures {
        let (semantic, hardware) =
            mounts::receiver_hardware(ctx.config, "top-case", mount.hole_diameter, 0.0, seat_depth);
        if seat_depth < hardware.thread_diameter * 0.75 {
            return Err((
                "blind-receiver",
                "The bezel needs more stock above the seam for blind closure screws.".into(),
            ));
        }
        let ops = &mut top.body.ops;
        ops.push(BodyOp::SubtractCylinder {
            id: format!("seat:{}:{}", mount.id, ops.len()),
            at: mount.at,
            radius: hardware.pilot_diameter / 2.0,
            z_min: seam,
            z_max: seam + seat_depth,
            semantic: Some(semantic),
        });
    }
    Ok(())
}

pub fn tabbed_plate(
    core: &[Contour],
    cavity: &[Contour],
    mounts: &[Mount],
    config: &MechanicalConfiguration,
) -> Result<Vec<Contour>, String> {
    let edges = outer_rings(core);
    let mut plate = core.to_vec();
    for mount in mounts.iter().filter(|m| !inside_outline(m.at, &edges)) {
        let points = connected_pad(mount.at, mounts::boss_diameter(config, mount) / 2.0, &edges);
        plate = profile_overlay(&plate, &[solid_contour(points)], BooleanOverlayRule::Union)?;
    }
    // A tab bridge can enter the plate core but must preserve its apertures.
    difference(&intersection(&plate, cavity)?, &cutout_windows(core))
}

pub fn cutout_windows(plate: &[Contour]) -> Vec<Contour> {
    plate
        .iter()
        .filter(|ring| ring.hole)
        .map(|ring| solid_contour(ring.points.clone()))
        .collect()
}

pub type RimCavity = (Vec<Contour>, Vec<Contour>, Vec<Contour>, Option<f64>);
pub type ClosureSet = (Vec<Mount>, Vec<Contour>);

pub fn solid_contour(points: Vec<Vec2>) -> Contour {
    Contour {
        points,
        hole: false,
    }
}

pub fn require_land<M: Into<String>>(
    ok: bool,
    id: &'static str,
    message: impl FnOnce() -> M,
) -> Result<(), (&'static str, String)> {
    if ok {
        Ok(())
    } else {
        Err((id, message().into()))
    }
}

// --- relocated shell helpers from two_piece.rs ---
/// as `{id}:{i}`; empty for an empty band.
pub fn band_extrusions(
    contours: &[Contour],
    id: &str,
    z_min: f64,
    z_max: f64,
) -> Result<Vec<BodyOp>, String> {
    if z_max <= z_min {
        return Ok(Vec::new());
    }
    Ok(crate::case::group_outer_and_holes(contours, id)?
        .into_iter()
        .enumerate()
        .map(|(i, (outer, holes))| BodyOp::Extrude {
            id: format!("{id}:{i}"),
            outer: ExactRing::from_polygon(&outer),
            holes: holes
                .iter()
                .map(|hole| ExactRing::from_polygon(hole))
                .collect(),
            z_min,
            z_max,
            semantic: None,
        })
        .collect())
}

/// A housing body built by [`ShellBuilder`] around bespoke staged `ops`.
#[allow(clippy::too_many_arguments)]
pub fn shell_body(
    ctx: &CompileContext<'_>,
    (id, name, role): (&str, &str, BodyRole),
    z: f64,
    thickness: f64,
    wall_height: Option<f64>,
    wall_thickness: f64,
    contours: Vec<Contour>,
    ops: Vec<BodyOp>,
) -> CaseIR {
    let mut body = ShellBuilder::multi_band_shell(
        ctx.document.revision,
        id,
        name,
        ctx.config.board_id.clone(),
        role,
        z,
        thickness,
        wall_height,
        Some(wall_thickness),
        contours,
    )
    .build();
    body.body.ops = ops;
    body
}

/// Bottom tub and top bezel for the plain two-piece shell (no precision
/// lands, no alignment lip): a walled tub plus a flat bezel, or a lid whose
/// lower skirt reaches up to the plate top.
pub fn simple_shells(
    ctx: &CompileContext<'_>,
    p: &ShellParams,
    outer: &[Contour],
    top_profile: Vec<Contour>,
    diagnostics: &mut Vec<Finding>,
) -> Result<(CaseIR, CaseIR), String> {
    let d = ctx.datums;
    let mut bottom = bottom_shell(
        ctx,
        ShellSpec {
            id: "bottom",
            name: "Bottom case",
            role: BodyRole::BottomCase,
            z: d.bottom_z,
            thickness: d.bottom_thickness,
            wall_height: p.wall_height,
            wall_thickness: p.wall,
            radius: p.radius,
            contours: outer.to_vec(),
        },
        diagnostics,
    )?;
    bottom.body.wall_height = Some(p.wall_height);
    let mut top = match p.skirt_height {
        Some(skirt) => lid_shell(
            ctx,
            ShellSpec {
                id: "top-case",
                name: "Top case",
                role: BodyRole::TopCase,
                z: p.seam,
                thickness: p.top_thickness,
                wall_height: skirt,
                wall_thickness: p.wall,
                radius: p.top_radius,
                contours: top_profile,
            },
        )?,
        None => flat_shell(
            ctx,
            "top-case",
            "Top case",
            BodyRole::TopCase,
            p.seam,
            p.top_thickness,
            top_profile,
        )?,
    };
    top.body.wall_thickness = Some(p.wall);
    Ok((bottom, top))
}

/// Shell dimensions shared by the staged (precision/lip) and simple
/// two-piece shell builders.
pub struct ShellParams {
    pub mode: PlateMount,
    pub seam: f64,
    pub top_z: f64,
    pub wall: f64,
    /// Bottom wall band from the floor to the seam.
    pub wall_height: f64,
    /// Bottom cavity corner radius.
    pub radius: Option<f64>,
    pub top_thickness: f64,
    /// Lower skirt below the plate top, when the bezel rises above the plate.
    pub skirt_height: Option<f64>,
    pub top_radius: Option<f64>,
}

// --- relocated helpers from two_piece.rs ---

pub fn rim_and_cavity(
    ctx: &CompileContext<'_>,
    mode: PlateMount,
    wall: f64,
    wall_height: f64,
    out: &mut CompiledEnclosure,
) -> Result<RimCavity, (&'static str, String)> {
    let config = ctx.config;
    let revision = ctx.document.revision;
    let tabbed = matches!(mode, PlateMount::Top | PlateMount::Bottom);
    let precise = precise_mode(mode);
    let frame = outer_rings(ctx.frame_contours);
    let rim = if precise {
        // Earlier generic closure proposals may have enlarged the frame. Size
        // the precision rim once from the PCB, then reserve separate fastener lands.
        expanded_outline(
            &outer_rings(ctx.contours),
            wall + config.clearance,
            revision,
        )
        .map_err(geometry_error)?
    } else if wall > config.wall_thickness {
        expanded_outline(&frame, wall - config.wall_thickness, revision).map_err(geometry_error)?
    } else {
        frame
    };
    let radius = dfm::cavity_corner_radius(config, "bottom", wall_height);
    let rim = cnc_body_contours(config, revision, rim, radius, out);
    let core = inset_windows(&rim, wall, "top-case").map_err(geometry_error)?;
    // Leave enough radial room for an entire receiver and its edge clearance
    // beyond the switch plate, without reusing the exterior as the plate outline.
    let closure_diameter = mounts::M2_CLEARANCE + 2.0 * placement::radial_wall(config);
    let plate_mount_diameter =
        mounts::default_plate_mount_diameter(config, mode, mounts::M2_CLEARANCE);
    let fastener_band =
        closure_diameter.max(plate_mount_diameter) + 2.0 * config.clearance.max(0.4);
    let extra_rim = if tabbed {
        fastener_band + config.clearance.max(0.4)
    } else if mode == PlateMount::Integrated {
        (fastener_band + config.clearance.max(0.4) - wall).max(0.0)
    } else {
        0.0
    };
    let outer = if extra_rim > 0.0 {
        expanded_outline(&rim, extra_rim, revision).map_err(geometry_error)?
    } else {
        rim
    };
    let cavity = if tabbed {
        inset_windows(&outer, wall, "top-case").map_err(geometry_error)?
    } else {
        core.clone()
    };
    // The lower skirt and every bezel boolean start on the same grid, even
    // when no closure pad was cut into the cavity.
    let cavity = difference(&cavity, &[]).map_err(geometry_error)?;
    Ok((outer, core, cavity, radius))
}

pub fn geometry_error(message: String) -> (&'static str, String) {
    ("two-piece-profile", message)
}

pub fn precise_mode(mode: PlateMount) -> bool {
    matches!(
        mode,
        PlateMount::Top | PlateMount::Bottom | PlateMount::Integrated
    )
}

pub fn closures_and_joints(
    ctx: &CompileContext<'_>,
    out: &mut CompiledEnclosure,
    mode: PlateMount,
    core: &[Contour],
    outer: &[Contour],
    cavity: &mut Vec<Contour>,
    (seam, top_z, closure_depth): (f64, f64, f64),
) -> Result<ClosureSet, (&'static str, String)> {
    let d = ctx.datums;
    let config = ctx.config;
    let wall_height = (seam - d.floor_z).max(0.0);
    let precise = precise_mode(mode);
    let authored = ctx.document.mechanical.as_ref().unwrap_or(config);
    let closure_anchors = if precise {
        authored.effective_closure_mounts_for(&config.architecture)
    } else {
        config.effective_closure_mounts()
    };
    let protected = if precise {
        profile_overlay(core, &outer_rings(ctx.contours), BooleanOverlayRule::Union)
            .map_err(geometry_error)?
    } else {
        Vec::new()
    };
    let closure_diameter = mounts::M2_CLEARANCE + 2.0 * placement::radial_wall(config);
    let mut closures = match &closure_anchors {
        Some(anchors) => anchors
            .iter()
            .map(|closure| closure.mount.clone())
            .collect(),
        None if precise => mounts::outboard_mounts(
            ctx,
            outer,
            &protected,
            placement::MOUNT_PROPOSAL_PREFIX,
            closure_diameter / 2.0,
            (d.bottom_z, top_z),
        )
        .map_err(geometry_error)?,
        None => placement::closures(config, ctx.contours, outer, ctx.keepouts, wall_height),
    };
    let bezel_margin = match &config.architecture {
        EnclosureArchitecture::TopMount { two_piece }
        | EnclosureArchitecture::BottomMount { two_piece }
        | EnclosureArchitecture::IntegratedPlate { two_piece } => {
            config.wall_thickness.max(two_piece.bezel_margin)
        }
        EnclosureArchitecture::TwoPiece { spec } => config.wall_thickness.max(spec.bezel_margin),
        _ => config.wall_thickness,
    };
    require_land(
        !precise || closure_anchors.is_some() || !closures.is_empty(),
        "closure-land",
        || {
            format!(
                "No outboard shell closure sites fit around the plate and PCB (each screw needs {:.2} mm radial land with {:.2} mm clearance; current housing margin is {:.2} mm). Increase Bezel margin / Wall thickness in Construction or Dimensions.",
                closure_diameter / 2.0,
                config.clearance,
                bezel_margin
            )
        },
    )?;
    for mount in closures.iter_mut() {
        if precise {
            let diameter = mounts::boss_diameter(config, mount);
            let envelope = diameter + 2.0 * config.clearance;
            let hits_plate = overlaps_pcb(mount.at, envelope, &protected);
            let inside_outer = profile_contains(outer, mount.at, envelope / 2.0);
            require_land(!hits_plate && inside_outer, "closure-land", || {
                let reason = match (hits_plate, inside_outer) {
                    (true, false) => {
                        "overlaps the plate/PCB and extends past the outer housing wall"
                    }
                    (true, true) => "overlaps the plate or PCB clearance zone",
                    (false, false) => "extends outside the outer housing bezel wall",
                    (false, true) => "lacks required outboard clearance",
                };
                format!(
                    "Shell closure '{}' at ({:.1}, {:.1} mm) requires an outboard land clear of the plate and PCB ({reason}; needs {:.2} mm envelope vs {:.2} mm margin). Move or remove it in Closure screws, or increase Bezel margin.",
                    mount.id, mount.at.x, mount.at.y, envelope, bezel_margin
                )
            })?;
            mount.boss_diameter = Some(diameter);
            // The closure column runs from the exterior bottom up to the blind upper receiver.
            reserve_fastener_material(cavity, mount, dfm::minimum_web(config))
                .map_err(geometry_error)?;
        }
        let mut joint = closure_joint(
            mount,
            d,
            config.clearance,
            "top-case",
            vec!["bottom".into()],
            false,
        );
        joint.z_from = d.bottom_z;
        joint.z_to = if precise { seam + closure_depth } else { top_z };
        joint.boss_diameter = None;
        out.joints.push(joint);
    }
    Ok((closures, protected))
}

pub fn resolve_plate_mounts(
    ctx: &CompileContext<'_>,
    mode: PlateMount,
    cavity: &[Contour],
    window: &mut Vec<Contour>,
    protected: &[Contour],
    top_z: f64,
) -> Result<Vec<Mount>, (&'static str, String)> {
    let d = ctx.datums;
    let config = ctx.config;
    let receiver = if mode == PlateMount::Top {
        "top-case"
    } else {
        "bottom"
    };
    require_land(
        mounts::can_receive_blind_screw(config, receiver)
            && !(mode == PlateMount::Bottom && crate::mechanical::rules::uses_sheet_bottom(config)),
        "blind-receiver",
        || format!("Select a solid process for '{receiver}' to receive blind suspension screws."),
    )?;
    let authored = ctx.document.mechanical.as_ref().unwrap_or(config);
    let plate_mount_diameter =
        mounts::default_plate_mount_diameter(config, mode, mounts::M2_CLEARANCE);
    let mut plate_mounts = if authored.mounts.is_empty() {
        mounts::outboard_mounts(
            ctx,
            cavity,
            protected,
            "plate-mount-",
            plate_mount_diameter / 2.0,
            (d.floor_z, top_z),
        )
        .map_err(geometry_error)?
    } else {
        authored.mounts.clone()
    };
    require_land(
        !plate_mounts.is_empty(),
        "plate-mount-land",
        || "No outboard suspension sites fit next to the plate.",
    )?;
    for mount in &mut plate_mounts {
        let diameter = mount.boss_diameter.unwrap_or_else(|| {
            mounts::default_plate_mount_diameter(config, mode, mount.hole_diameter)
        });
        require_land(
            profile_contains(cavity, mount.at, diameter / 2.0),
            "plate-mount-land",
            || {
                format!(
                    "Suspension mount '{}' needs clearance from the walls and shell closures.",
                    mount.id
                )
            },
        )?;
        mount.boss_diameter = Some(diameter);
        let mut pad = mount.clone();
        if mode == PlateMount::Bottom {
            // Preserve solid bezel stock around the head pocket even when an
            // authored lower receiver is narrower than the screw head.
            let cover = mounts::head_pocket_diameter(mount.hole_diameter) + 2.0;
            pad.boss_diameter = Some(diameter.max(cover));
        }
        reserve_fastener_material(window, &pad, dfm::minimum_web(config))
            .map_err(geometry_error)?;
    }
    Ok(plate_mounts)
}
