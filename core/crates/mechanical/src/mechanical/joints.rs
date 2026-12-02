//! Unified typed fastener/joint specification and compiler.
use crate::model::*;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum JointKind {
    ClosureScrew,
    TrayStandoff,
    RigidSupport,
    TopMountScrew,
    BottomMountScrew,
    SandwichThroughBolt,
    WeightFastener,
    DaughterboardMount,
}

/// Minimum solid material between a blind receiver bore end (heat-set insert,
/// tapped hole) and the exterior face it must not break through.
pub(super) const MIN_BLIND_ROOF_MM: f64 = 1.5;

/// Seat semantics whose bores terminate blind inside the receiver stock.
pub(super) fn is_blind_receiver_semantic(semantic: FeatureSemantic) -> bool {
    matches!(
        semantic,
        FeatureSemantic::HeatSetInsert
            | FeatureSemantic::HeatSetInsertLead
            | FeatureSemantic::TappedHole
    )
}

/// XY centers of blind-receiver seat features, used to suppress the matching
/// full-height mount drills during exact-shell and layered lowering.
pub(super) fn blind_seat_points(
    features: &[CaseFeature],
    semantics: &BTreeMap<String, FeatureSemantic>,
) -> Vec<Vec2> {
    features
        .iter()
        .filter_map(|feature| {
            let (id, at) = match feature {
                CaseFeature::RoundSeat { id, at, .. } | CaseFeature::ConicalSeat { id, at, .. } => {
                    (id, at)
                }
                CaseFeature::SupportPrism { .. } => return None,
            };
            semantics
                .get(id)
                .copied()
                .filter(|semantic| is_blind_receiver_semantic(*semantic))
                .map(|_| *at)
        })
        .collect()
}

pub(super) fn near_blind_seat(at: Vec2, seats: &[Vec2]) -> bool {
    seats
        .iter()
        .any(|seat| (seat.x - at.x).abs() < 1e-9 && (seat.y - at.y).abs() < 1e-9)
}

/// Bounded blind-receiver bore: entry plane, seat interval, and the solid roof
/// left to the exterior face on the blind side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct BlindReceiver {
    /// World Z where the fastener enters the receiver along its axis.
    pub(super) entry_z: f64,
    /// World Z where the seat bore starts.
    pub(super) seat_z: f64,
    /// Bore depth from the entry plane toward the blind side.
    pub(super) seat_depth: f64,
    /// Exterior face on the blind side of the receiver stock.
    pub(super) roof_face_z: f64,
    /// Solid material between the bore end and `roof_face_z`.
    pub(super) roof_mm: f64,
}

impl BlindReceiver {
    /// Solve a bounded bore from the entry plane into `[stock_lo, stock_hi]`,
    /// clamping `requested_depth` so at least [`MIN_BLIND_ROOF_MM`] of solid
    /// roof remains. Errors when the stock cannot host any bore.
    fn solve(
        joint_id: &str,
        entry_z: f64,
        enters_from_below: bool,
        stock_lo: f64,
        stock_hi: f64,
        requested_depth: f64,
    ) -> Result<Self, String> {
        let available = if enters_from_below {
            stock_hi - entry_z - MIN_BLIND_ROOF_MM
        } else {
            entry_z - stock_lo - MIN_BLIND_ROOF_MM
        };
        if available <= 0.0 {
            return Err(format!(
                "Joint '{joint_id}' leaves no room for a blind receiver: the entry plane \
                 (+{entry_z:.2} mm) needs {MIN_BLIND_ROOF_MM:.2} mm of solid roof inside \
                 the receiver stock ({stock_lo:.2}..{stock_hi:.2} mm). Add receiver stock \
                 (taller bezel, thicker floor, or a local blind boss)."
            ));
        }
        let seat_depth = requested_depth.min(available);
        let (seat_z, roof_face_z) = if enters_from_below {
            (entry_z, stock_hi)
        } else {
            (entry_z - seat_depth, stock_lo)
        };
        let roof_mm = if enters_from_below {
            roof_face_z - (seat_z + seat_depth)
        } else {
            seat_z - roof_face_z
        };
        Ok(Self {
            entry_z,
            seat_z,
            seat_depth,
            roof_face_z,
            roof_mm,
        })
    }
}

/// Exterior Z stock band of a receiver body.
fn receiver_stock(body: &CaseIR) -> (f64, f64) {
    let base = body.body.z.unwrap_or(0.0);
    let wall = if body.body.kind == CaseKind::Plate {
        0.0
    } else {
        body.body.wall_height.unwrap_or(0.0)
    };
    (base, base + body.body.thickness + wall)
}

/// Top-entry screws (downward axis, tray standoffs, daughterboard standoffs)
/// seat at the top of the receiver span; upward screws seat at the bottom.
fn seat_enters_from_top(joint: &JointSpec) -> bool {
    joint.axis.z < 0.0
        || matches!(
            joint.kind,
            JointKind::TrayStandoff | JointKind::DaughterboardMount
        )
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct JointHardwareSpec {
    pub(super) designation: String,
    pub(super) thread: String,
    pub(super) thread_diameter: f64,
    pub(super) pilot_diameter: f64,
    pub(super) seat_depth: f64,
    pub(super) head_diameter: f64,
    pub(super) head_height: f64,
    pub(super) head_profile: ScrewHeadProfile,
    pub(super) screw_length: f64,
}

impl JointHardwareSpec {
    fn default_for_hole(hole_diameter: f64, span: f64, semantic: Option<FeatureSemantic>) -> Self {
        let thread_diameter: f64 = if hole_diameter <= 2.4 {
            2.0
        } else if hole_diameter <= 2.8 {
            2.5
        } else {
            3.0
        };
        let thread = if (thread_diameter - 2.0).abs() < 1e-6 {
            "M2 × 0.4"
        } else if (thread_diameter - 2.5).abs() < 1e-6 {
            "M2.5 × 0.45"
        } else {
            "M3 × 0.5"
        };
        let pilot_diameter = match semantic {
            Some(FeatureSemantic::HeatSetInsert) => {
                (thread_diameter + 1.2).min(hole_diameter + 1.2)
            }
            Some(FeatureSemantic::TappedHole) => (thread_diameter * 0.85).max(1.0),
            _ => hole_diameter,
        };
        let seat_depth = span.clamp(0.5, 3.5);
        Self {
            designation: format!("{thread} socket head screw"),
            thread: thread.into(),
            thread_diameter,
            pilot_diameter,
            seat_depth,
            head_diameter: hole_diameter * 1.8,
            head_height: 1.5,
            head_profile: ScrewHeadProfile::Flat,
            screw_length: (span + 2.0).ceil().max(4.0),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct JointSpec {
    pub(super) id: String,
    pub(super) kind: JointKind,
    pub(super) at: Vec2,
    /// Unit direction of fastener travel from entry body toward receiver body.
    /// `axis.z >= 0.0` enters from the underside moving `+Z`; `axis.z < 0.0` enters
    /// from above moving `-Z`.
    pub(super) axis: Vec3,
    /// Absolute world Z (`pcb_top = 0.0`) of the mating start.
    pub(super) z_from: f64,
    /// Absolute world Z (`pcb_top = 0.0`) of the mating end.
    pub(super) z_to: f64,
    pub(super) hole_diameter: f64,
    pub(super) boss_diameter: Option<f64>,
    /// Empty string for PCB-only requirements whose mechanical bodies are emitted separately
    /// (e.g., internal gasket closure mounts).
    pub(super) receiver_body_id: String,
    pub(super) pass_through_body_ids: Vec<String>,
    pub(super) needs_pcb_hole: bool,
    /// Explicit PCB keepout diameter override (e.g., when a zero-standoff tray mount or
    /// hole-kind closure retains a larger boss clearance envelope on the PCB).
    pub(super) pcb_keepout_diameter: Option<f64>,
    /// Optional explicit fastener hardware specification for seat sizing, counterbore vs
    /// countersink selection, and BOM hardware specification emission.
    pub(super) hardware: Option<JointHardwareSpec>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct CompiledPcbRequirement {
    pub(super) requirement: PcbMountRequirement,
    pub(super) is_suspension: bool,
    pub(super) is_boss_or_suspension: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct CompiledJoints {
    pub(super) mounts_by_body: BTreeMap<String, Vec<Mount>>,
    pub(super) features_by_body: BTreeMap<String, Vec<CaseFeature>>,
    pub(super) semantics_by_body: BTreeMap<String, BTreeMap<String, FeatureSemantic>>,
    pub(super) pcb_requirements: Vec<CompiledPcbRequirement>,
    pub(super) hardware: Vec<MechanicalHardwareSpecification>,
    /// Blind-receiver errors/warnings. Callers must merge these into the
    /// assembly diagnostics and block generation on errors.
    pub(super) diagnostics: Vec<Finding>,
}

fn body_accepts_boss(body: Option<&CaseIR>, config: &MechanicalConfiguration) -> bool {
    let Some(body) = body else {
        return false;
    };
    let role = body.body.effective_role();
    if role == BodyRole::BottomCase && super::rules::uses_sheet_bottom(config) {
        return false;
    }
    if matches!(
        role,
        BodyRole::MidLayer | BodyRole::Foam | BodyRole::Spacer | BodyRole::GasketElement
    ) {
        return false;
    }
    if role == BodyRole::Plate && body.body.kind == CaseKind::Plate {
        return false;
    }
    true
}

fn seat_semantic_for_body(
    config: &MechanicalConfiguration,
    body_id: &str,
) -> Option<FeatureSemantic> {
    let method = super::rules::body_process_method(config, body_id);
    let profile = super::dfm::process_profile(config, body_id);
    match method {
        PlateMethod::Cnc => Some(FeatureSemantic::TappedHole),
        PlateMethod::Printed if profile == Some(ManufacturingProcessProfile::Jlc3dpSla) => {
            Some(FeatureSemantic::TappedHole)
        }
        PlateMethod::Printed => Some(FeatureSemantic::HeatSetInsert),
        PlateMethod::CutSheet | PlateMethod::PcbFr4 => None,
    }
}

fn emits_seat_features(kind: JointKind) -> bool {
    matches!(
        kind,
        JointKind::TopMountScrew
            | JointKind::BottomMountScrew
            | JointKind::TrayStandoff
            | JointKind::SandwichThroughBolt
            | JointKind::WeightFastener
            | JointKind::DaughterboardMount
    )
}

fn emits_counterbore(kind: JointKind) -> bool {
    matches!(
        kind,
        JointKind::TopMountScrew
            | JointKind::BottomMountScrew
            | JointKind::SandwichThroughBolt
            | JointKind::WeightFastener
    )
}

fn hole_mount(joint: &JointSpec) -> Mount {
    Mount {
        id: joint.id.clone(),
        at: joint.at,
        kind: MountKind::Hole,
        hole_diameter: joint.hole_diameter,
        boss_diameter: None,
        height: None,
    }
}

fn pcb_drill_diameter(joint: &JointSpec, clearance: f64) -> f64 {
    match joint.kind {
        // Tray standoffs seat against the PCB underside; only the fastener passes through.
        JointKind::TrayStandoff => joint.hole_diameter,
        JointKind::RigidSupport
        | JointKind::ClosureScrew
        | JointKind::BottomMountScrew
        | JointKind::SandwichThroughBolt => joint
            .boss_diameter
            .map_or(joint.hole_diameter, |boss| boss + 2.0 * clearance),
        _ => joint.hole_diameter,
    }
}

/// Compiles typed [`JointSpec`] relationships into per-body mounts, features,
/// feature semantics, and derived PCB mounting-hole requirements.
pub(super) fn compile_joints(
    joints: &[JointSpec],
    bodies: &[CaseIR],
    config: &MechanicalConfiguration,
) -> CompiledJoints {
    let mut compiled = CompiledJoints::default();
    let bodies_by_id: BTreeMap<&str, &CaseIR> = bodies
        .iter()
        .map(|body| (body.body.id.as_str(), body))
        .collect();

    for joint in joints {
        let span = (joint.z_to - joint.z_from).abs();
        let has_receiver = !joint.receiver_body_id.is_empty();
        let receiver = has_receiver
            .then(|| bodies_by_id.get(joint.receiver_body_id.as_str()).copied())
            .flatten();
        let receiver_accepts_boss = body_accepts_boss(receiver, config);
        let is_boss = receiver_accepts_boss && joint.boss_diameter.is_some() && span > 0.0;

        if has_receiver {
            let receiver_mount = if is_boss {
                Mount {
                    id: joint.id.clone(),
                    at: joint.at,
                    kind: MountKind::Boss,
                    hole_diameter: joint.hole_diameter,
                    boss_diameter: joint.boss_diameter,
                    height: Some(span),
                }
            } else {
                hole_mount(joint)
            };
            compiled
                .mounts_by_body
                .entry(joint.receiver_body_id.clone())
                .or_default()
                .push(receiver_mount);
        }

        for pass_id in &joint.pass_through_body_ids {
            compiled
                .mounts_by_body
                .entry(pass_id.clone())
                .or_default()
                .push(hole_mount(joint));
        }

        if emits_seat_features(joint.kind) {
            let semantic = has_receiver
                .then(|| seat_semantic_for_body(config, &joint.receiver_body_id))
                .flatten();
            let hw = joint.hardware.clone().unwrap_or_else(|| {
                JointHardwareSpec::default_for_hole(joint.hole_diameter, span, semantic)
            });
            let upward = joint.axis.z >= 0.0;

            if has_receiver
                && receiver_accepts_boss
                && span > 0.0
                && let Some(semantic) = semantic
            {
                let seat_id = format!("seat:{}", joint.id);
                let z_lo = joint.z_from.min(joint.z_to);
                let z_hi = joint.z_from.max(joint.z_to);
                let enters_from_top = seat_enters_from_top(joint);
                // Anchor the pilot/insert seat at the mating face of the receiver:
                // upward screws enter from `z_lo`, top-entry screws from `z_hi`.
                let entry_z = if enters_from_top { z_hi } else { z_lo };
                let requested = hw.seat_depth.min(span).max(0.0);
                let solved = if is_blind_receiver_semantic(semantic) {
                    let (stock_lo, stock_hi) = receiver.map_or((z_lo, z_hi), receiver_stock);
                    Some(BlindReceiver::solve(
                        &joint.id,
                        entry_z,
                        !enters_from_top,
                        stock_lo,
                        stock_hi,
                        requested,
                    ))
                } else {
                    None
                };
                let solved_seat = match solved {
                    Some(Ok(bore)) => {
                        if bore.seat_depth < requested {
                            compiled.diagnostics.push(Finding {
                                id: "mechanical:blind-receiver".into(),
                                severity: Severity::Warning,
                                scope: Scope::Case,
                                message: format!(
                                    "Joint '{}' seat depth reduced from {requested:.2} mm to \
                                     {:.2} mm to preserve {MIN_BLIND_ROOF_MM:.2} mm of solid \
                                     blind roof.",
                                    joint.id, bore.seat_depth
                                ),
                                target_ids: vec![joint.receiver_body_id.clone(), joint.id.clone()],
                            });
                        }
                        Some((bore.seat_z, bore.seat_depth))
                    }
                    Some(Err(message)) => {
                        compiled.diagnostics.push(Finding {
                            id: "mechanical:blind-receiver".into(),
                            severity: Severity::Error,
                            scope: Scope::Case,
                            message,
                            target_ids: vec![joint.receiver_body_id.clone(), joint.id.clone()],
                        });
                        None
                    }
                    None => {
                        let seat_height = requested;
                        let seat_z = if enters_from_top {
                            z_hi - seat_height
                        } else {
                            z_lo
                        };
                        Some((seat_z, seat_height))
                    }
                };
                if let Some((seat_z, seat_height)) = solved_seat {
                    compiled
                        .features_by_body
                        .entry(joint.receiver_body_id.clone())
                        .or_default()
                        .push(CaseFeature::RoundSeat {
                            id: seat_id.clone(),
                            at: joint.at,
                            z: seat_z,
                            height: seat_height,
                            diameter: hw.pilot_diameter,
                        });
                    compiled
                        .semantics_by_body
                        .entry(joint.receiver_body_id.clone())
                        .or_default()
                        .insert(seat_id, semantic);
                }
            }
            if emits_counterbore(joint.kind)
                && let Some(entry_id) = joint.pass_through_body_ids.first()
                && let Some(entry_body) = bodies_by_id.get(entry_id.as_str()).copied()
                && entry_body.body.thickness >= 2.0
            {
                let head_semantic = match hw.head_profile {
                    ScrewHeadProfile::Countersunk => FeatureSemantic::Countersink,
                    ScrewHeadProfile::Flat => FeatureSemantic::Counterbore,
                };
                let prefix = match head_semantic {
                    FeatureSemantic::Countersink => "countersink",
                    _ => "counterbore",
                };
                let cb_id = format!("{prefix}:{}", joint.id);
                let cb_height = hw.head_height.min(entry_body.body.thickness * 0.6).min(1.5);
                let entry_z = entry_body.body.z.unwrap_or(0.0);
                // Upward screw enters the lower face (`entry_z`); downward screw enters the
                // upper face (`entry_z + thickness - cb_height`).
                let cb_z = if upward {
                    entry_z
                } else {
                    entry_z + entry_body.body.thickness - cb_height
                };
                compiled
                    .features_by_body
                    .entry(entry_id.clone())
                    .or_default()
                    .push(CaseFeature::RoundSeat {
                        id: cb_id.clone(),
                        at: joint.at,
                        z: cb_z,
                        height: cb_height,
                        diameter: hw.head_diameter,
                    });
                compiled
                    .semantics_by_body
                    .entry(entry_id.clone())
                    .or_default()
                    .insert(cb_id, head_semantic);
            }
            if joint.hardware.is_some() && has_receiver {
                compiled.hardware.push(MechanicalHardwareSpecification {
                    id: format!("joint:{}", joint.id),
                    part_id: joint.receiver_body_id.clone(),
                    feature_id: joint.id.clone(),
                    designation: hw.designation,
                    thread: hw.thread,
                    length: hw.screw_length,
                    quantity: 1,
                    notes: None,
                    tolerance: None,
                });
            }
        }

        if joint.needs_pcb_hole {
            let keepout_diameter = joint.pcb_keepout_diameter.unwrap_or_else(|| {
                joint.boss_diameter.unwrap_or(joint.hole_diameter) + 2.0 * config.clearance
            });
            let drill_diameter = pcb_drill_diameter(joint, config.clearance);
            let is_suspension = matches!(
                joint.kind,
                JointKind::TrayStandoff | JointKind::RigidSupport
            );
            let is_boss_or_suspension =
                is_suspension || is_boss || (!has_receiver && joint.boss_diameter.is_some());
            compiled.pcb_requirements.push(CompiledPcbRequirement {
                requirement: PcbMountRequirement {
                    id: joint.id.clone(),
                    at: joint.at,
                    drill_diameter,
                    keepout_diameter,
                },
                is_suspension,
                is_boss_or_suspension,
            });
        }
    }

    compiled
}

/// Applies compiled mounts, features, and semantic tags onto resolved case bodies.
///
/// For bodies already lowered to `BodyOp` ops (such as `TwoPiece` shells with
/// `StepRabbet` lips or `IntegratedPlate` top cases), mounts and round seats are
/// appended as `UnionCylinder` / `SubtractCylinder` ops so kernel validation never
/// sees mixed legacy and `ops` fields.
pub(super) fn apply_compiled_joints(bodies: &mut [CaseIR], compiled: &CompiledJoints) {
    for body in bodies {
        let id = body.body.id.clone();
        if !body.body.ops.is_empty() {
            if let Some(mounts) = compiled.mounts_by_body.get(&id) {
                let empty_semantics = BTreeMap::new();
                let semantics = compiled
                    .semantics_by_body
                    .get(&id)
                    .unwrap_or(&empty_semantics);
                let no_features = Vec::new();
                let features = compiled.features_by_body.get(&id).unwrap_or(&no_features);
                let span = super::compilers::exact_lowering::MountShellSpan::from_body(&body.body);
                super::compilers::exact_lowering::lower_mounts_to_ops(
                    span,
                    mounts,
                    features,
                    semantics,
                    &mut body.body.ops,
                );
            }
            if let Some(features) = compiled.features_by_body.get(&id) {
                let semantics = compiled.semantics_by_body.get(&id);
                for feature in features {
                    if let CaseFeature::RoundSeat {
                        id: seat_id,
                        at,
                        z,
                        height,
                        diameter,
                    } = feature
                    {
                        body.body.ops.push(BodyOp::SubtractCylinder {
                            id: format!("{seat_id}:{}", body.body.ops.len()),
                            at: *at,
                            radius: *diameter / 2.0,
                            z_min: *z,
                            z_max: *z + *height,
                            semantic: semantics.and_then(|s| s.get(seat_id).copied()),
                        });
                    }
                }
            }
            continue;
        }
        if let Some(mounts) = compiled.mounts_by_body.get(&id) {
            body.body
                .mounts
                .get_or_insert_with(Vec::new)
                .extend(mounts.iter().cloned());
        }
        if let Some(features) = compiled.features_by_body.get(&id) {
            body.body
                .features
                .get_or_insert_with(Vec::new)
                .extend(features.iter().cloned());
        }
        if let Some(semantics) = compiled.semantics_by_body.get(&id) {
            body.body
                .feature_semantics
                .extend(semantics.iter().map(|(key, value)| (key.clone(), *value)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mechanical::plate_case_ir;
    use crate::test_support::*;

    fn body_with_role(id: &str, role: BodyRole, kind: CaseKind, z: f64, thickness: f64) -> CaseIR {
        let mut ir = plate_case_ir(
            0,
            id,
            id,
            "board",
            Some(z),
            thickness,
            vec![rectangle(0.0, 0.0, 60.0, 40.0)],
        );
        ir.body.role = Some(role);
        ir.body.kind = kind.clone();
        ir.body.mounts = Some(Vec::new());
        if kind != CaseKind::Plate {
            ir.body.wall_height = Some(6.0);
            ir.body.wall_thickness = Some(2.0);
        }
        ir
    }

    fn base_joint(kind: JointKind, id: &str, receiver: &str, pass_through: Vec<&str>) -> JointSpec {
        JointSpec {
            id: id.into(),
            kind,
            at: Vec2 { x: 20.0, y: 20.0 },
            axis: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            },
            z_from: -4.0,
            z_to: 0.0,
            hole_diameter: 2.2,
            boss_diameter: Some(6.0),
            receiver_body_id: receiver.into(),
            pass_through_body_ids: pass_through.into_iter().map(String::from).collect(),
            needs_pcb_hole: true,
            pcb_keepout_diameter: None,
            hardware: None,
        }
    }

    #[test]
    fn closure_screw_creates_boss_on_walled_bottom_hole_on_plate_and_pcb_requirement() {
        let cfg = config();
        let mut bodies = vec![
            body_with_role("plate", BodyRole::Plate, CaseKind::Plate, 3.5, 1.5),
            body_with_role("bottom", BodyRole::BottomCase, CaseKind::Tray, -6.0, 2.0),
        ];
        let joints = vec![base_joint(
            JointKind::ClosureScrew,
            "closure-1",
            "bottom",
            vec!["plate"],
        )];

        let compiled = compile_joints(&joints, &bodies, &cfg);
        apply_compiled_joints(&mut bodies, &compiled);

        let bottom_mount = &bodies[1].body.mounts.as_ref().unwrap()[0];
        assert_eq!(bottom_mount.kind, MountKind::Boss);
        assert_eq!(bottom_mount.boss_diameter, Some(6.0));
        assert_eq!(bottom_mount.height, Some(4.0));

        let plate_mount = &bodies[0].body.mounts.as_ref().unwrap()[0];
        assert_eq!(plate_mount.kind, MountKind::Hole);
        assert_eq!(plate_mount.boss_diameter, None);
        assert_eq!(plate_mount.height, None);

        assert_eq!(compiled.pcb_requirements.len(), 1);
        assert!((compiled.pcb_requirements[0].requirement.drill_diameter - 6.4).abs() < 1e-9);
        assert!((compiled.pcb_requirements[0].requirement.keepout_diameter - 6.4).abs() < 1e-9);
    }

    #[test]
    fn tray_standoff_and_rigid_support_derive_distinct_pcb_drill_diameters() {
        let mut tray_cfg = config();
        tray_cfg.mount = MechanicalMount::Tray;
        let bodies = vec![
            body_with_role("plate", BodyRole::Plate, CaseKind::Plate, 3.5, 1.5),
            body_with_role("bottom", BodyRole::BottomCase, CaseKind::Tray, -6.0, 2.0),
        ];

        let tray_compiled = compile_joints(
            &[base_joint(
                JointKind::TrayStandoff,
                "standoff-1",
                "bottom",
                vec![],
            )],
            &bodies,
            &tray_cfg,
        );
        assert_eq!(
            tray_compiled.mounts_by_body["bottom"][0].kind,
            MountKind::Boss
        );
        assert!(!tray_compiled.mounts_by_body.contains_key("plate"));
        assert!((tray_compiled.pcb_requirements[0].requirement.drill_diameter - 2.2).abs() < 1e-9);
        assert!(
            (tray_compiled.pcb_requirements[0]
                .requirement
                .keepout_diameter
                - 6.4)
                .abs()
                < 1e-9
        );

        let rigid_cfg = config();
        let rigid_compiled = compile_joints(
            &[base_joint(
                JointKind::RigidSupport,
                "rigid-1",
                "bottom",
                vec!["plate"],
            )],
            &bodies,
            &rigid_cfg,
        );
        assert_eq!(
            rigid_compiled.mounts_by_body["bottom"][0].kind,
            MountKind::Boss
        );
        assert_eq!(
            rigid_compiled.mounts_by_body["plate"][0].kind,
            MountKind::Hole
        );
        assert!(
            (rigid_compiled.pcb_requirements[0]
                .requirement
                .drill_diameter
                - 6.4)
                .abs()
                < 1e-9
        );
    }

    #[test]
    fn top_mount_screw_emits_insert_or_tap_and_counterbore_semantics() {
        let mut cfg = config();
        cfg.method = PlateMethod::Printed;
        let mut bodies = vec![
            body_with_role("plate", BodyRole::Plate, CaseKind::Plate, 3.5, 2.5),
            body_with_role("top-case", BodyRole::TopCase, CaseKind::Lid, 5.0, 3.0),
        ];
        let mut joint = base_joint(JointKind::TopMountScrew, "top-1", "top-case", vec!["plate"]);
        joint.needs_pcb_hole = false;
        joint.z_from = 5.0;
        joint.z_to = 8.0;

        let compiled = compile_joints(std::slice::from_ref(&joint), &bodies, &cfg);
        apply_compiled_joints(&mut bodies, &compiled);

        assert_eq!(
            bodies[1].body.feature_semantics.get("seat:top-1"),
            Some(&FeatureSemantic::HeatSetInsert)
        );
        assert_eq!(
            bodies[0].body.feature_semantics.get("counterbore:top-1"),
            Some(&FeatureSemantic::Counterbore)
        );
        // Pilot diameter for heat-set M2 insert is 3.2 mm (not clearance 2.2 mm).
        let CaseFeature::RoundSeat { diameter, z, .. } =
            &bodies[1].body.features.as_ref().unwrap()[0]
        else {
            panic!("expected round seat");
        };
        assert!((*diameter - 3.2).abs() < 1e-9);
        assert!((*z - 5.0).abs() < 1e-9);
        assert!(compiled.pcb_requirements.is_empty());

        cfg.method = PlateMethod::Cnc;
        let cnc_compiled = compile_joints(&[joint], &bodies, &cfg);
        assert_eq!(
            cnc_compiled.semantics_by_body["top-case"].get("seat:top-1"),
            Some(&FeatureSemantic::TappedHole)
        );
        let CaseFeature::RoundSeat { diameter, .. } = &cnc_compiled.features_by_body["top-case"][0]
        else {
            panic!("expected round seat");
        };
        assert!((*diameter - 1.7).abs() < 1e-9);
    }

    #[test]
    fn downward_axis_and_flat_head_emit_upper_face_countersink_and_hardware() {
        let cfg = config();
        let bodies = vec![
            body_with_role("plate", BodyRole::Plate, CaseKind::Plate, 3.5, 2.5),
            body_with_role("bottom", BodyRole::BottomCase, CaseKind::Tray, -6.0, 2.0),
        ];
        let mut joint = base_joint(JointKind::BottomMountScrew, "bm-1", "bottom", vec!["plate"]);
        joint.axis = Vec3 {
            x: 0.0,
            y: 0.0,
            z: -1.0,
        };
        joint.z_from = 3.5;
        joint.z_to = -4.0;
        joint.hardware = Some(JointHardwareSpec {
            designation: "M2 × 6 flat head".into(),
            thread: "M2 × 0.4".into(),
            thread_diameter: 2.0,
            pilot_diameter: 1.6,
            seat_depth: 3.0,
            head_diameter: 4.0,
            head_height: 1.2,
            head_profile: ScrewHeadProfile::Countersunk,
            screw_length: 6.0,
        });
        let compiled = compile_joints(&[joint], &bodies, &cfg);
        assert_eq!(
            compiled.semantics_by_body["plate"].get("countersink:bm-1"),
            Some(&FeatureSemantic::Countersink)
        );
        let CaseFeature::RoundSeat { z, height, .. } = &compiled.features_by_body["plate"][0]
        else {
            panic!("expected countersink seat");
        };
        // Entry body is plate [3.5, 6.0]; downward screw enters from top face (6.0 - 1.2 = 4.8).
        assert!((*z - 4.8).abs() < 1e-9);
        assert!((*height - 1.2).abs() < 1e-9);
        // Receiver seat sits at top end of bottom boss [3.5 - 3.0 = 0.5, 3.5].
        let CaseFeature::RoundSeat {
            z: seat_z,
            diameter,
            ..
        } = &compiled.features_by_body["bottom"][0]
        else {
            panic!("expected receiver seat");
        };
        assert!((*seat_z - 0.5).abs() < 1e-9);
        assert!((*diameter - 1.6).abs() < 1e-9);
        assert_eq!(compiled.hardware.len(), 1);
        assert_eq!(compiled.hardware[0].thread, "M2 × 0.4");
    }

    #[test]
    fn tray_standoff_emits_bounded_blind_seat_with_solid_roof() {
        let mut cfg = config();
        cfg.method = PlateMethod::Printed;
        // Bottom Tray stock [-6, 2]; post spans floor top (-4) to PCB underside (0).
        let bodies = vec![body_with_role(
            "bottom",
            BodyRole::BottomCase,
            CaseKind::Tray,
            -6.0,
            2.0,
        )];
        let mut joint = base_joint(JointKind::TrayStandoff, "post-1", "bottom", vec![]);
        joint.z_from = -4.0;
        joint.z_to = 0.0;
        joint.needs_pcb_hole = true;

        let compiled = compile_joints(std::slice::from_ref(&joint), &bodies, &cfg);
        assert!(
            compiled.diagnostics.is_empty(),
            "{:?}",
            compiled.diagnostics
        );
        // Top-entry screw seats at the post top, leaving the floor slab solid.
        let CaseFeature::RoundSeat {
            z,
            height,
            diameter,
            ..
        } = &compiled.features_by_body["bottom"][0]
        else {
            panic!("expected blind post seat");
        };
        assert!((*z - -3.5).abs() < 1e-9, "seat z = {z}");
        assert!((*height - 3.5).abs() < 1e-9, "seat height = {height}");
        assert!((*diameter - 3.2).abs() < 1e-9, "insert pilot = {diameter}");
        assert_eq!(
            compiled.semantics_by_body["bottom"].get("seat:post-1"),
            Some(&FeatureSemantic::HeatSetInsert)
        );
        // Roof below the bore end to the exterior bottom face.
        let roof = z - -6.0;
        assert!(roof >= MIN_BLIND_ROOF_MM, "roof = {roof}");
        // Boss union stays so the post itself is still emitted.
        assert_eq!(compiled.mounts_by_body["bottom"][0].kind, MountKind::Boss);
    }

    #[test]
    fn shallow_top_receiver_clamps_seat_to_preserve_blind_roof() {
        let mut cfg = config();
        cfg.method = PlateMethod::Printed;
        // Top-case slab [5, 7]: only 2.0 mm of stock above the plate-top entry.
        let bodies = vec![body_with_role(
            "top-case",
            BodyRole::TopCase,
            CaseKind::Plate,
            5.0,
            2.0,
        )];
        let mut joint = base_joint(JointKind::TopMountScrew, "top-1", "top-case", vec![]);
        joint.z_from = 5.0;
        joint.z_to = 7.0;
        joint.needs_pcb_hole = false;

        let compiled = compile_joints(std::slice::from_ref(&joint), &bodies, &cfg);
        let CaseFeature::RoundSeat {
            z,
            height,
            diameter,
            ..
        } = &compiled.features_by_body["top-case"][0]
        else {
            panic!("expected clamped blind seat");
        };
        assert!(
            (*z - 5.0).abs() < 1e-9,
            "seat stays anchored at entry, z = {z}"
        );
        assert!(
            (*height - 0.5).abs() < 1e-9,
            "seat clamped to 0.5 mm, height = {height}"
        );
        assert!((*diameter - 3.2).abs() < 1e-9, "insert pilot = {diameter}");
        let roof = 7.0 - (z + height);
        assert!(roof >= MIN_BLIND_ROOF_MM - 1e-9, "roof = {roof}");
        assert_eq!(compiled.diagnostics.len(), 1);
        assert_eq!(
            compiled.diagnostics[0].severity,
            Severity::Warning,
            "{:?}",
            compiled.diagnostics
        );
        assert!(
            compiled.diagnostics[0].message.contains("1.50 mm"),
            "{}",
            compiled.diagnostics[0].message
        );
    }

    #[test]
    fn receiver_without_blind_stock_reports_an_error() {
        let mut cfg = config();
        cfg.method = PlateMethod::Cnc;
        // Top-case slab [5, 6]: entry at 5 leaves 1.0 mm, below the 1.5 mm roof.
        let bodies = vec![body_with_role(
            "top-case",
            BodyRole::TopCase,
            CaseKind::Plate,
            5.0,
            1.0,
        )];
        let mut joint = base_joint(JointKind::TopMountScrew, "top-1", "top-case", vec![]);
        joint.z_from = 5.0;
        joint.z_to = 6.0;
        joint.needs_pcb_hole = false;

        let compiled = compile_joints(std::slice::from_ref(&joint), &bodies, &cfg);
        assert!(
            !compiled.features_by_body.contains_key("top-case"),
            "no seat without roof stock"
        );
        assert_eq!(compiled.diagnostics.len(), 1);
        assert_eq!(compiled.diagnostics[0].id, "mechanical:blind-receiver");
        assert_eq!(compiled.diagnostics[0].severity, Severity::Error);
        assert!(
            compiled.diagnostics[0].message.contains("solid roof"),
            "{}",
            compiled.diagnostics[0].message
        );
    }

    #[test]
    fn ops_bodies_skip_drills_for_blind_seats_but_keep_bosses() {
        let mut cfg = config();
        cfg.method = PlateMethod::Printed;
        let mut bottom = body_with_role("bottom", BodyRole::BottomCase, CaseKind::Tray, -6.0, 2.0);
        bottom.body.ops = vec![BodyOp::Extrude {
            id: "stock".into(),
            outer: ExactRing::from_polygon(&rectangle(0.0, 0.0, 60.0, 40.0).points),
            holes: Vec::new(),
            z_min: -6.0,
            z_max: 2.0,
            semantic: None,
        }];
        let mut bodies = vec![bottom];
        let mut post = base_joint(JointKind::TrayStandoff, "post", "bottom", vec![]);
        post.z_from = -4.0;
        post.z_to = 0.0;
        let mut closure = base_joint(JointKind::ClosureScrew, "cl", "bottom", vec![]);
        closure.at = Vec2 { x: 40.0, y: 20.0 };

        let compiled = compile_joints(&[post, closure], &bodies, &cfg);
        apply_compiled_joints(&mut bodies, &compiled);
        let ops = &bodies[0].body.ops;
        // Both mounts keep their boss unions.
        for id in ["boss:post", "boss:cl"] {
            assert!(
                ops.iter().any(|op| matches!(op, BodyOp::UnionCylinder { id: op_id, .. } if op_id.starts_with(id))),
                "missing {id} in {ops:?}"
            );
        }
        // The blind post drill is replaced by its bounded seat bore; the
        // through closure drill stays.
        assert!(
            !ops.iter().any(|op| matches!(op, BodyOp::SubtractCylinder { id, .. } if id.starts_with("hole:post"))),
            "blind drill must be suppressed: {ops:?}"
        );
        assert!(
            ops.iter().any(
                |op| matches!(op, BodyOp::SubtractCylinder { id, .. } if id.starts_with("hole:cl"))
            ),
            "through drill must stay: {ops:?}"
        );
        assert!(
            ops.iter().any(|op| matches!(op, BodyOp::SubtractCylinder { id, semantic, .. } if id.starts_with("seat:post") && *semantic == Some(FeatureSemantic::HeatSetInsert))),
            "bounded seat bore must stay: {ops:?}"
        );
    }

    #[test]
    fn sandwich_through_bolt_and_sheet_bottom_downgrade_bosses_to_holes() {
        let mut cfg = config();
        cfg.bottom_style = Some(MechanicalBottomStyle::Sheet);
        let mut bodies = vec![
            body_with_role("plate", BodyRole::Plate, CaseKind::Plate, 3.5, 2.0),
            body_with_role(
                "middle-frame",
                BodyRole::MidLayer,
                CaseKind::Plate,
                -2.0,
                5.5,
            ),
            body_with_role("bottom", BodyRole::BottomCase, CaseKind::Plate, -4.0, 2.0),
        ];
        let bolt = base_joint(
            JointKind::SandwichThroughBolt,
            "bolt-1",
            "bottom",
            vec!["plate", "middle-frame"],
        );
        let compiled = compile_joints(&[bolt], &bodies, &cfg);
        apply_compiled_joints(&mut bodies, &compiled);

        for body in &bodies {
            let mount = &body.body.mounts.as_ref().unwrap()[0];
            assert_eq!(mount.kind, MountKind::Hole, "{}", body.body.id);
            assert_eq!(mount.boss_diameter, None);
            assert_eq!(mount.height, None);
        }
        assert_eq!(
            bodies[0].body.feature_semantics.get("counterbore:bolt-1"),
            Some(&FeatureSemantic::Counterbore)
        );
        assert_eq!(compiled.pcb_requirements.len(), 1);
    }

    #[test]
    fn daughterboard_mount_enters_from_standoff_top_not_sealed_inside() {
        let cfg = config();
        let bodies = vec![body_with_role(
            "bottom",
            BodyRole::BottomCase,
            CaseKind::Tray,
            -4.6,
            3.0,
        )];
        let mut joint = base_joint(JointKind::DaughterboardMount, "db-0", "bottom", vec![]);
        joint.z_from = -1.6;
        joint.z_to = 3.4; // 5.0 mm standoff above floor
        let compiled = compile_joints(&[joint], &bodies, &cfg);
        assert!(
            compiled
                .diagnostics
                .iter()
                .all(|d| d.severity != Severity::Error),
            "{:?}",
            compiled.diagnostics
        );
        let seat = compiled
            .features_by_body
            .get("bottom")
            .into_iter()
            .flatten()
            .find_map(|f| match f {
                CaseFeature::RoundSeat { id, z, height, .. } if id == "seat:db-0" => {
                    Some((*z, *z + *height))
                }
                _ => None,
            })
            .expect("daughterboard blind seat");
        assert!(
            (seat.1 - 3.4).abs() < 1e-6,
            "daughterboard seat must open at standoff top 3.4, got {seat:?}"
        );
        assert!(seat.0 > -4.6 + MIN_BLIND_ROOF_MM - 1e-6);
    }

    #[test]
    fn ops_lid_boss_hangs_from_roof_not_base_plus_thickness() {
        let mut cfg = config();
        cfg.method = PlateMethod::Printed;
        // Lid walls span [2, 8] (`wall_z_max = 8`), roof slab spans [8, 10].
        let mut top = body_with_role("top-case", BodyRole::TopCase, CaseKind::Lid, 2.0, 2.0);
        top.body.ops = vec![BodyOp::Extrude {
            id: "stock".into(),
            outer: ExactRing::from_polygon(&rectangle(0.0, 0.0, 60.0, 40.0).points),
            holes: Vec::new(),
            z_min: 2.0,
            z_max: 10.0,
            semantic: None,
        }];
        let mut bodies = vec![top];
        let mut joint = base_joint(JointKind::TopMountScrew, "top-boss", "top-case", vec![]);
        joint.z_from = 5.0;
        joint.z_to = 8.0;
        joint.needs_pcb_hole = false;

        let compiled = compile_joints(&[joint], &bodies, &cfg);
        apply_compiled_joints(&mut bodies, &compiled);

        let boss = bodies[0]
            .body
            .ops
            .iter()
            .find_map(|op| match op {
                BodyOp::UnionCylinder {
                    id, z_min, z_max, ..
                } if id.starts_with("boss:top-boss") => Some((*z_min, *z_max)),
                _ => None,
            })
            .expect("lid boss UnionCylinder op");
        assert_eq!(boss, (5.0, 8.0));
    }

    #[test]
    fn ops_mounts_sharing_joint_id_emit_unique_op_ids() {
        let cfg = config();
        let mut bottom = body_with_role("bottom", BodyRole::BottomCase, CaseKind::Tray, -6.0, 2.0);
        bottom.body.ops = vec![BodyOp::Extrude {
            id: "stock".into(),
            outer: ExactRing::from_polygon(&rectangle(0.0, 0.0, 60.0, 40.0).points),
            holes: Vec::new(),
            z_min: -6.0,
            z_max: 2.0,
            semantic: None,
        }];
        let mut bodies = vec![bottom];
        let first = base_joint(JointKind::ClosureScrew, "shared", "bottom", vec![]);
        let mut second = base_joint(JointKind::ClosureScrew, "shared", "bottom", vec![]);
        second.at = Vec2 { x: 40.0, y: 20.0 };

        let compiled = compile_joints(&[first, second], &bodies, &cfg);
        apply_compiled_joints(&mut bodies, &compiled);

        let ids: Vec<&str> = bodies[0]
            .body
            .ops
            .iter()
            .map(crate::mechanical::compilers::exact_lowering::op_id)
            .collect();
        let unique: std::collections::BTreeSet<&str> = ids.iter().copied().collect();
        assert_eq!(ids.len(), 5, "stock + 2*(boss+hole): {ids:?}");
        assert_eq!(unique.len(), ids.len(), "duplicate op IDs: {ids:?}");
    }
}
