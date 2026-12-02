//! Pure Enclosure Architecture Compiler trait, dispatch, and shared stage helpers.
use super::datums::EnclosureDatums;
use super::dfm;
use super::joints::{JointKind, JointSpec};
use super::keepouts::KeepoutMap;
use super::plate_case_ir;
use super::ports::AutoPort;
use super::stack::build_stack;
use crate::model::*;
use std::collections::BTreeMap;

pub(super) mod attachments;
pub(super) mod exact_lowering;
mod gasket;
mod mounts;
mod rigid;
mod sandwich;
pub(super) mod sculpting;
pub(super) mod top_windows;
mod tray;
pub(super) mod two_piece;

pub(super) struct CompileContext<'a> {
    pub(super) document: &'a ProjectDoc,
    pub(super) config: &'a MechanicalConfiguration,
    pub(super) contours: &'a [Contour],
    pub(super) plate_contours: &'a [Contour],
    pub(super) frame_contours: &'a [Contour],
    pub(super) plate_foam_contours: &'a [Contour],
    pub(super) bottom_foam_contours: &'a [Contour],
    pub(super) profile_openings: &'a [CaseOpening],
    pub(super) auto_openings: &'a [AutoPort],
    pub(super) component_volumes: &'a [(String, CaseOpening)],
    pub(super) keepouts: &'a KeepoutMap,
    pub(super) datums: &'a EnclosureDatums,
    pub(super) suspension_bosses: &'a [Mount],
    pub(super) prior_blocked: bool,
}

#[derive(Default)]
pub(super) struct CompiledEnclosure {
    pub(super) bodies: Vec<CaseIR>,
    pub(super) stack: Vec<MechanicalStackLayer>,
    pub(super) joints: Vec<JointSpec>,
    pub(super) diagnostics: Vec<Finding>,
    pub(super) generated_hardware: Vec<MechanicalHardwareSpecification>,
    pub(super) generated_materials: Vec<MechanicalMaterialSpecification>,
    pub(super) gasket_supports: Vec<MechanicalGasketSupport>,
    pub(super) gasket_tracks: Vec<MechanicalGasketTrack>,
    pub(super) suggested_mounts: Option<Vec<Mount>>,
    pub(super) plate_contours: Option<Vec<Contour>>,
    pub(super) nominal_plate_contours: Option<Vec<Contour>>,
    pub(super) extra_ports: Vec<AutoPort>,
    pub(super) pending_exact_shells: Vec<(String, Vec<BodyOp>)>,
    pub(super) generation_blocked: bool,
}

pub(super) trait ArchitectureCompiler {
    /// Compiler-selection test seam (the only consumer is the
    /// `select_compiler` test); not part of the production surface.
    #[cfg(test)]
    fn name(&self) -> &'static str;
    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure;
}

pub(super) fn select_compiler(config: &MechanicalConfiguration) -> Box<dyn ArchitectureCompiler> {
    match &config.architecture {
        Some(EnclosureArchitecture::Tray) => Box::new(tray::TrayCompiler),
        Some(EnclosureArchitecture::Rigid { .. }) => Box::new(rigid::RigidCompiler {}),
        Some(EnclosureArchitecture::Gasket {
            style,
            carrier,
            plate_mode,
            compression,
            closure,
            two_piece,
        }) => Box::new(gasket::GasketCompiler {
            style: *style,
            carrier: *carrier,
            plate_mode: *plate_mode,
            compression: compression.clone(),
            closure: closure.clone(),
            two_piece: two_piece.clone(),
        }),
        Some(EnclosureArchitecture::TopMount { two_piece }) => Box::new(mounts::TopMountCompiler {
            two_piece: two_piece.clone(),
        }),
        Some(EnclosureArchitecture::BottomMount { two_piece }) => {
            Box::new(mounts::BottomMountCompiler {
                two_piece: two_piece.clone(),
            })
        }
        Some(EnclosureArchitecture::IntegratedPlate { two_piece }) => {
            Box::new(mounts::IntegratedPlateCompiler {
                two_piece: two_piece.clone(),
            })
        }
        Some(EnclosureArchitecture::Sandwich { layers }) => Box::new(sandwich::SandwichCompiler {
            layers: layers.clone(),
        }),
        Some(EnclosureArchitecture::TwoPiece { spec }) => {
            Box::new(two_piece::TwoPieceCompiler { spec: spec.clone() })
        }
        None => match config.mount {
            MechanicalMount::Tray => Box::new(tray::TrayCompiler),
            MechanicalMount::Rigid => Box::new(rigid::RigidCompiler {}),
            MechanicalMount::Gasket => Box::new(gasket::GasketCompiler {
                style: GasketStyle::PoronStrip,
                carrier: GasketCarrier::Plate,
                plate_mode: PlateMode::Plated,
                compression: None,
                closure: None,
                two_piece: None,
            }),
        },
    }
}

pub(super) fn is_gasket_architecture(config: &MechanicalConfiguration) -> bool {
    matches!(
        config.architecture,
        Some(EnclosureArchitecture::Gasket { .. })
    ) || (config.architecture.is_none() && config.mount == MechanicalMount::Gasket)
}

pub(super) fn is_tray_architecture(config: &MechanicalConfiguration) -> bool {
    matches!(config.architecture, Some(EnclosureArchitecture::Tray))
        || (config.architecture.is_none() && config.mount == MechanicalMount::Tray)
}

/// Default rim-top Z (above `pcb_top`) of a recessed tray, framing the switch
/// plate (`+5.0`) and keycap skirts with a `+3.0 mm` bezel.
pub(super) const TRAY_RECESSED_RIM_TOP_MM: f64 = 8.0;

/// Coaxial driver-access diameter cut into the switch plate above each tray
/// standoff so top-entry M2 screws clear an `Ø4.2` head.
pub(super) const TRAY_PLATE_DRIVER_HOLE_MM: f64 = 4.4;

/// A monolithic printed/CNC tray tub: the plate drops inside the cavity and no
/// shell-to-shell closure exists. Stacked (sheet + middle-frame) and integrated
/// trays keep their legacy shared-silhouette stack behavior.
pub(crate) fn is_monolithic_tray(config: &MechanicalConfiguration) -> bool {
    is_tray_architecture(config)
        && !config.integrated_plate_frame
        && !(super::rules::uses_sheet_bottom(config) && config.middle_frame.unwrap_or(false))
}

pub(super) fn tray_profile(config: &MechanicalConfiguration) -> TrayProfile {
    config.tray_profile.unwrap_or_default()
}

pub(super) fn effective_rigid_flags(config: &MechanicalConfiguration) -> (bool, bool, bool) {
    match &config.architecture {
        Some(EnclosureArchitecture::Rigid {
            integrated_plate_frame,
            bottom_style,
            middle_frame,
        }) => {
            let sheet = bottom_style
                .as_ref()
                .map(|style| {
                    *style == MechanicalBottomStyle::Sheet
                        || config.part_processes.iter().flatten().any(|process| {
                            process.part_id == "bottom"
                                && matches!(
                                    process.method,
                                    PlateMethod::PcbFr4 | PlateMethod::CutSheet
                                )
                        })
                })
                .unwrap_or_else(|| super::rules::uses_sheet_bottom(config));
            (*integrated_plate_frame, sheet, *middle_frame)
        }
        Some(EnclosureArchitecture::IntegratedPlate { .. }) => (
            true,
            super::rules::uses_sheet_bottom(config),
            config.middle_frame.unwrap_or(false),
        ),
        _ => (
            config.integrated_plate_frame,
            super::rules::uses_sheet_bottom(config),
            config.middle_frame.unwrap_or(false),
        ),
    }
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

/// Legacy-opening policy for [`push_prism_cut`] when the target body carries
/// no exact-shell ops yet.
pub(super) enum LegacyCutDedup<'a> {
    /// Append the opening unconditionally (top-window cuts, attachment pockets).
    Append,
    /// Skip the append when an equal opening is already present
    /// (seam-straddled ports, module access openings).
    SkipIfPresent,
    /// Replace an existing opening equal to the pre-fit original, else append
    /// (fitted ports keep a single entry per wall).
    ReplaceOriginal(&'a CaseOpening),
}

/// Record one prism cut on a body: a [`BodyOp::SubtractPrism`] op when the
/// body already carries ops, else a legacy [`CaseOpening`] tagged in
/// `feature_semantics`. Op ids suffix the running op count (`{hint}:{n}`) so
/// repeated cuts stay unique within the body. Shared by top-window cuts,
/// attachment pockets, port cuts, and module access openings. A `None`
/// semantic leaves legacy openings untagged (module access openings carry no
/// `feature_semantics` entry).
pub(super) fn push_prism_cut(
    body: &mut CaseBody,
    id_hint: &str,
    ring: ExactRing,
    opening: CaseOpening,
    // Ops-path `SubtractPrism` semantic and legacy-path `feature_semantics`
    // tag are separate: module access openings tag only the ops path.
    // Callers validate opening geometry upstream (ports via
    // `straddled_bodies`, attachments via spec checks); no guard here.
    semantic: Option<FeatureSemantic>,
    legacy_semantic: Option<FeatureSemantic>,
    dedup: LegacyCutDedup<'_>,
) {
    if !body.ops.is_empty() {
        let id = format!("{id_hint}:{}", body.ops.len());
        body.ops.push(BodyOp::SubtractPrism {
            id,
            ring,
            z_min: opening.z,
            z_max: opening.z + opening.height,
            semantic,
        });
        return;
    }
    let tag = |body: &mut CaseBody, position: usize| {
        if let Some(semantic) = legacy_semantic {
            body.feature_semantics
                .insert(format!("opening:{position}"), semantic);
        }
    };
    let openings = body.openings.get_or_insert_with(Vec::new);
    match dedup {
        LegacyCutDedup::Append => {
            let position = openings.len();
            openings.push(opening);
            tag(body, position);
        }
        LegacyCutDedup::SkipIfPresent => {
            if !openings.contains(&opening) {
                let position = openings.len();
                openings.push(opening);
                tag(body, position);
            }
        }
        LegacyCutDedup::ReplaceOriginal(original) => {
            if let Some(position) = openings.iter().position(|existing| existing == original) {
                openings[position] = opening;
                tag(body, position);
            } else {
                let position = openings.len();
                openings.push(opening);
                tag(body, position);
            }
        }
    }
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
    match super::expanded_outline(&contours, relief, revision) {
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
    let config = ctx.config;
    let datums = ctx.datums;
    let revision = ctx.document.revision;
    let board_id = config.board_id.clone();

    out.stack.extend(build_stack(
        config,
        datums.pcb_bottom,
        datums.bottom_foam_z,
        datums.battery_z,
        datums.battery_height,
        datums.bottom_z,
    ));

    validate_sheet_and_middle_frame(integrated, sheet_bottom, middle_frame, out);

    for (id, role, kind, z, thickness, body_contours) in [
        (
            "plate",
            BodyRole::Plate,
            if integrated {
                CaseKind::Lid
            } else {
                CaseKind::Plate
            },
            if integrated {
                datums.bottom_z + datums.bottom_thickness
            } else {
                config.plate_to_pcb
            },
            config.plate_thickness,
            ctx.plate_contours.to_vec(),
        ),
        (
            "bottom",
            BodyRole::BottomCase,
            if integrated || sheet_bottom {
                CaseKind::Plate
            } else {
                CaseKind::Tray
            },
            datums.bottom_z,
            datums.bottom_thickness,
            ctx.frame_contours.to_vec(),
        ),
        (
            "plate-foam",
            BodyRole::Foam,
            CaseKind::Plate,
            datums.plate_foam_z,
            config.plate_foam_thickness,
            ctx.plate_foam_contours.to_vec(),
        ),
        (
            "bottom-foam",
            BodyRole::Foam,
            CaseKind::Plate,
            datums.bottom_foam_z,
            config.bottom_foam_thickness,
            ctx.bottom_foam_contours.to_vec(),
        ),
    ] {
        if thickness <= 0.0 {
            continue;
        }
        let wall_height = (kind != CaseKind::Plate || (id == "bottom" && !integrated)).then(|| {
            config.plate_to_pcb
                - datums.floor_z
                - if is_gasket {
                    config.gasket_travel.unwrap_or(0.0)
                } else {
                    0.0
                }
        });
        let cavity_corner_radius = wall_height
            .filter(|_| kind != CaseKind::Plate)
            .and_then(|height| dfm::cavity_corner_radius(config, id, height));
        let body_contours =
            cnc_body_contours(config, revision, body_contours, cavity_corner_radius, out);
        let (openings, feature_semantics) =
            if (id == "bottom" && !integrated) || (id == "plate" && integrated) {
                // Skip raw auto-port openings when an upstream error already
                // blocked generation: Stage 3 port fitting and gasket shell
                // generation will not run, so un-fitted port corridors would
                // only emit spurious cascade DFM web errors on placeholder walls.
                let (openings, semantics) =
                    enclosure_openings(ctx, (!sheet_bottom || integrated) && !ctx.prior_blocked);
                (Some(openings), semantics)
            } else {
                (None, BTreeMap::new())
            };

        out.bodies.push(CaseIR {
            revision,
            contours: body_contours,
            body: CaseBody {
                role: Some(role),
                feature_semantics,
                features: None,
                openings,
                id: id.into(),
                name: id.into(),
                board_id: board_id.clone(),
                kind,
                thickness,
                clearance: 0.0,
                material_id: None,
                z: Some(z),
                wall_height,
                wall_thickness: Some(config.wall_thickness),
                mounts: Some(Vec::new()),
                cavity_corner_radius,
                pcb_source: None,
                gasket: None,
                ..CaseBody::default()
            },
        });
    }

    if sheet_bottom && middle_frame && !integrated {
        build_middle_frame(ctx, out);
    }
}

/// Pure single-pass middle-frame ring builder (outer perimeter + inward `-wall_thickness` cutout),
/// replacing the former clone-bottom / CaseKind::Tray / case::prepare / mutate-to-Plate hack.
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

    let (openings, feature_semantics) = enclosure_openings(ctx, true);
    out.bodies.push(CaseIR {
        revision,
        contours: rings,
        body: CaseBody {
            role: Some(BodyRole::MidLayer),
            feature_semantics,
            features: None,
            openings: Some(openings),
            id: "middle-frame".into(),
            name: "Middle frame".into(),
            board_id: config.board_id.clone(),
            kind: CaseKind::Plate,
            thickness: frame_thickness,
            clearance: 0.0,
            material_id: None,
            z: Some(frame_z),
            wall_height: None,
            wall_thickness: Some(config.wall_thickness),
            mounts: Some(Vec::new()),
            cavity_corner_radius,
            pcb_source: None,
            gasket: None,
            ..CaseBody::default()
        },
    });
    out.stack.push(MechanicalStackLayer {
        id: "middle-frame".into(),
        z: frame_z,
        thickness: frame_thickness,
    });
}

fn push_spacer_bodies(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure) {
    let revision = ctx.document.revision;
    let config = ctx.config;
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
        let mut spacer = plate_case_ir(
            revision,
            &id,
            &id,
            &config.board_id,
            Some(ctx.datums.floor_z),
            support_height,
            vec![ring(diameter, false), ring(support.hole_diameter, true)],
        );
        spacer.body.role = Some(BodyRole::Spacer);
        out.bodies.push(spacer);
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

fn suspension_joint(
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

pub(super) fn emit_suspension_and_closure_joints(
    ctx: &CompileContext<'_>,
    suspension_kind: JointKind,
    integrated: bool,
    has_middle_frame: bool,
    out: &mut CompiledEnclosure,
) {
    let closures = ctx.config.closure_mounts.iter().flatten();
    if integrated {
        for mount in closures.clone() {
            out.joints.push(closure_joint(
                mount,
                ctx.datums,
                ctx.config.clearance,
                "bottom",
                Vec::new(),
                true,
            ));
        }
        for mount in ctx.suspension_bosses {
            out.joints.push(suspension_joint(
                mount,
                suspension_kind,
                ctx.datums,
                ctx.config,
            ));
        }
        for mount in closures {
            out.joints.push(closure_joint(
                mount,
                ctx.datums,
                ctx.config.clearance,
                "plate",
                Vec::new(),
                false,
            ));
        }
    } else {
        let mut pass_through = vec!["plate".to_string()];
        if has_middle_frame {
            pass_through.push("middle-frame".to_string());
        }
        for mount in closures {
            out.joints.push(closure_joint(
                mount,
                ctx.datums,
                ctx.config.clearance,
                "bottom",
                pass_through.clone(),
                true,
            ));
        }
        for mount in ctx.suspension_bosses {
            out.joints.push(suspension_joint(
                mount,
                suspension_kind,
                ctx.datums,
                ctx.config,
            ));
        }
    }
}

/// Monolithic tray joints: floor-post PCB standoffs only (a monolithic single-piece
/// tray has no upper shell to close, so shell closure joints are omitted).
pub(super) fn emit_tray_monolithic_joints(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure) {
    if ctx
        .config
        .closure_mounts
        .as_ref()
        .is_some_and(|mounts| !mounts.is_empty())
    {
        push_issue(
            out,
            "tray-closure-mounts",
            Severity::Warning,
            "Monolithic tray cases have no upper shell; authored closure mounts are ignored in favor of PCB floor standoffs.",
            vec!["bottom".into()],
        );
    }
    for mount in ctx.suspension_bosses {
        out.joints.push(suspension_joint(
            mount,
            JointKind::TrayStandoff,
            ctx.datums,
            ctx.config,
        ));
    }
}

/// Stacked-tray (sheet + middle-frame) joints: fastens the plate, middle frame,
/// and sheet bottom together.
pub(super) fn emit_tray_stack_joints(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure) {
    for mount in ctx.config.closure_mounts.iter().flatten() {
        out.joints.push(closure_joint(
            mount,
            ctx.datums,
            ctx.config.clearance,
            "bottom",
            vec!["plate".to_string(), "middle-frame".to_string()],
            true,
        ));
    }
    for mount in ctx.suspension_bosses {
        out.joints.push(suspension_joint(
            mount,
            JointKind::TrayStandoff,
            ctx.datums,
            ctx.config,
        ));
    }
}

/// Raises the monolithic tray perimeter wall from the plate underside to the
/// configured rim top.
pub(super) fn raise_tray_rim(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure) {
    let plate_top = ctx.datums.plate_top;
    let default_top = match tray_profile(ctx.config) {
        TrayProfile::Recessed => TRAY_RECESSED_RIM_TOP_MM,
        TrayProfile::LowProfile => plate_top - 0.5,
    };
    let min_rim_top = plate_top - 0.5;
    let mut rim_top = default_top;
    if let Some(authored) = ctx.config.tray_rim_height {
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
    let Some(bottom) = out
        .bodies
        .iter_mut()
        .find(|entry| entry.body.id == "bottom")
    else {
        return;
    };
    let wall_height = (rim_top - ctx.datums.floor_z).max(0.0);
    bottom.body.wall_height = Some(wall_height);
    // The deeper recessed pocket needs a corner radius solved for its true
    // depth (the CNC depth-to-radius rule), not the nominal shallow-wall
    // radius, plus the matching outer CNC relief so the rounded cavity stays
    // clear of sharp PCB corners.
    let old_radius = bottom.body.cavity_corner_radius;
    let new_radius = dfm::cavity_corner_radius(ctx.config, "bottom", wall_height);
    bottom.body.cavity_corner_radius = new_radius;
    let old_relief = dfm::cavity_clearance(ctx.config.clearance, old_radius) - ctx.config.clearance;
    let new_relief = dfm::cavity_clearance(ctx.config.clearance, new_radius) - ctx.config.clearance;
    let mut relief_error = None;
    if new_relief > old_relief + 1e-9 {
        match super::expanded_outline(
            &bottom.contours,
            new_relief - old_relief,
            ctx.document.revision,
        ) {
            Ok(expanded) if expanded.len() == bottom.contours.len() => {
                bottom.contours = expanded;
            }
            Ok(_) => {
                relief_error =
                    Some("CNC corner clearance merges disconnected case regions.".to_string());
            }
            Err(message) => {
                relief_error = Some(message);
            }
        }
    }
    if let Some(message) = relief_error {
        push_issue(
            out,
            "cnc-cavity-clearance",
            Severity::Error,
            &message,
            vec![],
        );
    }
}

/// Cuts coaxial driver-access holes into the captive switch plate above each
/// tray floor post, so top-entry screws can be driven from above through the
/// plate into the PCB and standoffs. A hole is cut only when the full disc
/// lies inside plate material with a manufacturable web to the outline,
/// switch cutouts, and neighboring driver holes.
pub(super) fn add_tray_plate_driver_holes(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure) {
    use crate::geometry2d::{inside_outline, regular_polygon};
    let radius = TRAY_PLATE_DRIVER_HOLE_MM / 2.0;
    let web = crate::mechanical_checks::minimum_web(ctx.config);
    let Some(plate) = out
        .bodies
        .iter()
        .find(|entry| entry.body.id == "plate" && entry.body.kind == CaseKind::Plate)
    else {
        return;
    };
    let mut holes: Vec<Vec<Vec2>> = Vec::new();
    let mut blocked_standoffs: Vec<String> = Vec::new();
    for mount in ctx
        .suspension_bosses
        .iter()
        .filter(|mount| mount.kind == MountKind::Boss)
    {
        if !inside_outline(mount.at, &plate.contours) {
            continue;
        }
        let clear_of_plate = plate
            .contours
            .iter()
            .all(|ring| super::keepouts::edge_distance(&ring.points, mount.at) > radius + web);
        let clear_of_holes = holes
            .iter()
            .all(|ring| super::keepouts::edge_distance(ring, mount.at) > 2.0 * radius + web);
        if !clear_of_plate || !clear_of_holes {
            blocked_standoffs.push(mount.id.clone());
            continue;
        }
        holes.push(regular_polygon(mount.at, radius, radius, 64, true));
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
    let Some(plate) = out
        .bodies
        .iter_mut()
        .find(|entry| entry.body.id == "plate" && entry.body.kind == CaseKind::Plate)
    else {
        return;
    };
    for points in holes {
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
    let mut staging = super::empty_assembly(ctx.document.revision, ctx.plate_contours);
    staging.case.bodies = std::mem::take(&mut out.bodies);
    crate::mechanical_checks::apply_allowance(ctx.config, &mut staging);
    out.bodies = staging.case.bodies;
    out.plate_contours = Some(staging.plate_contours);
    out.nominal_plate_contours = Some(staging.nominal_plate_contours);
    out.diagnostics.extend(staging.diagnostics);
    out.generation_blocked |= staging.generation_blocked;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;

    #[test]
    fn select_compiler_prefers_architecture_over_legacy_mount_and_falls_back_when_none() {
        let mut cfg = config();
        cfg.mount = MechanicalMount::Rigid;
        cfg.architecture = None;
        assert_eq!(select_compiler(&cfg).name(), "rigid");

        cfg.mount = MechanicalMount::Tray;
        assert_eq!(select_compiler(&cfg).name(), "tray");

        cfg.mount = MechanicalMount::Gasket;
        assert_eq!(select_compiler(&cfg).name(), "gasket");

        // Explicit architecture overrides legacy mount.
        cfg.mount = MechanicalMount::Rigid;
        cfg.architecture = Some(EnclosureArchitecture::Tray);
        assert_eq!(select_compiler(&cfg).name(), "tray");

        cfg.architecture = Some(EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: None,
            closure: None,
            two_piece: None,
        });
        assert_eq!(select_compiler(&cfg).name(), "gasket");

        cfg.mount = MechanicalMount::Tray;
        cfg.architecture = Some(EnclosureArchitecture::Rigid {
            integrated_plate_frame: false,
            bottom_style: None,
            middle_frame: false,
        });
        assert_eq!(select_compiler(&cfg).name(), "rigid");

        cfg.architecture = Some(EnclosureArchitecture::TopMount {
            two_piece: TwoPieceSpec {
                bezel_top_height: 5.0,
                bezel_margin: 2.0,
                parting_seam_z: None,
                lip: None,
                blocker: None,
            },
        });
        assert_eq!(select_compiler(&cfg).name(), "top-mount");
    }
}
