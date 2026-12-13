//! Unified typed fastener/joint specification and compiler.
use super::shell_builder::unique_op_id_in_ops;
use crate::model::*;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JointKind {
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
pub const MIN_BLIND_ROOF_MM: f64 = 1.5;

/// Bounded blind-receiver bore: entry plane, seat interval, and the solid roof
/// left to the exterior face on the blind side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlindReceiver {
    /// World Z where the fastener enters the receiver along its axis.
    pub entry_z: f64,
    /// World Z where the seat bore starts.
    pub seat_z: f64,
    /// Bore depth from the entry plane toward the blind side.
    pub seat_depth: f64,
    /// Exterior face on the blind side of the receiver stock.
    pub roof_face_z: f64,
    /// Solid material between the bore end and `roof_face_z`.
    pub roof_mm: f64,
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
pub struct JointHardwareSpec {
    pub designation: String,
    pub thread: String,
    pub thread_diameter: f64,
    pub pilot_diameter: f64,
    pub seat_depth: f64,
    pub head_diameter: f64,
    pub head_height: f64,
    pub head_profile: ScrewHeadProfile,
    pub screw_length: f64,
    /// Optional `(lead_diameter, lead_depth)` conical entry lead-in on the receiver seat.
    pub seat_lead: Option<(f64, f64)>,
    /// Optional explicit world-Z plane where the receiver seat begins (overrides `z_from`/`z_to`
    /// entry-face derivation for gasket closure screws whose receiver seat starts at `parting - boss_depth`).
    pub seat_entry_z: Option<f64>,
    /// Optional explicit receiver seat semantic (overrides process-inferred `HeatSetInsert` vs
    /// `TappedHole` when hardware explicitly selects installation mode).
    pub seat_semantic: Option<FeatureSemantic>,
    /// Optional heat-set insert length for emitting an accompanying insert BOM item.
    pub insert_length: Option<f64>,
    /// Optional notes propagated onto generated hardware BOM entries.
    pub hardware_notes: Option<String>,
}

impl JointHardwareSpec {
    fn default_for_hole(hole_diameter: f64, span: f64, semantic: Option<FeatureSemantic>) -> Self {
        let thread_diameter = screw_thread_diameter(hole_diameter);
        let thread = if (thread_diameter - 2.0).abs() < 1e-6 {
            "M2 × 0.4"
        } else if (thread_diameter - 2.5).abs() < 1e-6 {
            "M2.5 × 0.45"
        } else {
            "M3 × 0.5"
        };
        let pilot_diameter = pilot_diameter(hole_diameter, thread_diameter, semantic);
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
            seat_lead: None,
            seat_entry_z: None,
            seat_semantic: None,
            insert_length: None,
            hardware_notes: None,
        }
    }
}

/// Canonical receiver insert/tap selection and fastener hardware sizing for a
/// given `body_id` and hole diameter.
pub fn receiver_hardware(
    config: &MechanicalConfiguration,
    body_id: &str,
    hole_diameter: f64,
    pass_thickness: f64,
    seat_depth: f64,
) -> (FeatureSemantic, JointHardwareSpec) {
    const INSERT_SEAT_DEPTH: f64 = 3.5;
    const HEAD_HEIGHT: f64 = 1.5;
    const HEAD_DIAMETER_FACTOR: f64 = 1.8;

    let insert = &super::rules::CLOSURE_INSERT_PRESETS[if hole_diameter <= 2.4 {
        0
    } else if hole_diameter <= 2.8 {
        2
    } else {
        5
    }];
    let thread = format!("M{} × {}", insert.thread_diameter, insert.pitch);
    let heat_set = seat_depth >= INSERT_SEAT_DEPTH
        && *super::rules::body_process_method(config, body_id) == PlateMethod::Printed
        && super::dfm::process_profile(config, body_id)
            != Some(ManufacturingProcessProfile::Jlc3dpSla);
    let (semantic, pilot_diameter) = if heat_set {
        (FeatureSemantic::HeatSetInsert, insert.insert_diameter)
    } else {
        (FeatureSemantic::TappedHole, insert.thread_diameter * 0.85)
    };
    (
        semantic,
        JointHardwareSpec {
            designation: format!("{thread} socket head screw"),
            thread,
            thread_diameter: insert.thread_diameter,
            pilot_diameter,
            seat_depth,
            head_diameter: hole_diameter * HEAD_DIAMETER_FACTOR,
            head_height: HEAD_HEIGHT,
            head_profile: ScrewHeadProfile::Flat,
            screw_length: (pass_thickness + seat_depth - 0.5).floor(),
            seat_lead: None,
            seat_entry_z: None,
            seat_semantic: None,
            insert_length: None,
            hardware_notes: None,
        },
    )
}

#[derive(Clone, Debug, PartialEq)]
pub struct JointSpec {
    pub id: String,
    pub kind: JointKind,
    pub at: Vec2,
    /// Unit direction of fastener travel from entry body toward receiver body.
    /// `axis.z >= 0.0` enters from the underside moving `+Z`; `axis.z < 0.0` enters
    /// from above moving `-Z`.
    pub axis: Vec3,
    /// Absolute world Z (`pcb_top = 0.0`) of the mating start.
    pub z_from: f64,
    /// Absolute world Z (`pcb_top = 0.0`) of the mating end.
    pub z_to: f64,
    pub hole_diameter: f64,
    pub boss_diameter: Option<f64>,
    /// Empty string for PCB-only requirements whose mechanical bodies are emitted separately
    /// (e.g., internal gasket closure mounts).
    pub receiver_body_id: String,
    pub pass_through_body_ids: Vec<String>,
    pub needs_pcb_hole: bool,
    /// Explicit PCB keepout diameter override (e.g., when a zero-standoff tray mount or
    /// hole-kind closure retains a larger boss clearance envelope on the PCB).
    pub pcb_keepout_diameter: Option<f64>,
    /// Optional explicit fastener hardware specification for seat sizing, counterbore vs
    /// countersink selection, and BOM hardware specification emission.
    pub hardware: Option<JointHardwareSpec>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CompiledPcbRequirement {
    pub requirement: PcbMountRequirement,
    pub is_suspension: bool,
    pub is_boss_or_suspension: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompiledJoints {
    /// Lowered joint ops per body id: `boss:` unions, `hole:` through-drills,
    /// `seat:`/`counterbore:` bores, and `countersink:` cones. Every joint
    /// kind lowers here, so [`apply_compiled_joints`] only appends.
    pub ops_by_body: BTreeMap<String, Vec<BodyOp>>,
    pub pcb_requirements: Vec<CompiledPcbRequirement>,
    pub hardware: Vec<MechanicalHardwareSpecification>,
    /// Blind-receiver errors/warnings. Callers must merge these into the
    /// assembly diagnostics and block generation on errors.
    pub diagnostics: Vec<Finding>,
}

/// Per-body mounts and staged seat/support ops accumulated during
/// [`compile_joints`], validated and extended to final [`BodyOp`]s once the
/// body's full joint set is known (blind-seat drill suppression needs every
/// seat center up front).
#[derive(Default)]
struct BodyJoints {
    mounts: Vec<Mount>,
    features: Vec<BodyOp>,
}

fn body_accepts_boss(body: Option<&CaseIR>, config: &MechanicalConfiguration) -> bool {
    let Some(body) = body else {
        return false;
    };
    let role = body.body.role;
    if role == BodyRole::BottomCase && super::rules::uses_sheet_bottom(config) {
        return false;
    }
    if matches!(
        role,
        BodyRole::MidLayer | BodyRole::Foam | BodyRole::Spacer | BodyRole::GasketElement
    ) {
        return false;
    }
    if body.body.is_flat_plate() {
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

fn screw_thread_diameter(hole_diameter: f64) -> f64 {
    if hole_diameter <= 2.4 {
        2.0
    } else if hole_diameter <= 2.8 {
        2.5
    } else {
        3.0
    }
}

fn pilot_diameter(
    hole_diameter: f64,
    thread_diameter: f64,
    semantic: Option<FeatureSemantic>,
) -> f64 {
    match semantic {
        Some(FeatureSemantic::HeatSetInsert) => (thread_diameter + 1.2).min(hole_diameter + 1.2),
        Some(FeatureSemantic::TappedHole) => (thread_diameter * 0.85).max(1.0),
        _ => hole_diameter,
    }
}

pub fn bottom_receiver_diameter(config: &MechanicalConfiguration, hole_diameter: f64) -> f64 {
    pilot_diameter(
        hole_diameter,
        screw_thread_diameter(hole_diameter),
        seat_semantic_for_body(config, "bottom"),
    )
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

/// Compiles typed [`JointSpec`] relationships into per-body [`BodyOp`]s
/// ([`CompiledJoints::ops_by_body`]) plus derived PCB mounting-hole
/// requirements, hardware specifications, and blind-receiver diagnostics.
pub fn compile_joints(
    joints: &[JointSpec],
    bodies: &[CaseIR],
    config: &MechanicalConfiguration,
) -> CompiledJoints {
    let mut compiled = CompiledJoints::default();
    let mut per_body: BTreeMap<String, BodyJoints> = BTreeMap::new();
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

        let is_hardware_closure = joint.kind == JointKind::ClosureScrew && joint.hardware.is_some();
        // Exposed underside weights bolt upward through the thin floor web between the
        // weight pocket and interior cavity; on boss-accepting shells emit a scoped
        // through-bore (`semantic: None`) instead of a blind insert or full-height drill.
        let weight_through_bore = joint.kind == JointKind::WeightFastener
            && joint.axis.z > 0.0
            && receiver_accepts_boss
            && span > 0.0;

        if !is_hardware_closure {
            if has_receiver && !weight_through_bore {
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
                per_body
                    .entry(joint.receiver_body_id.clone())
                    .or_default()
                    .mounts
                    .push(receiver_mount);
            }
            for pass_id in &joint.pass_through_body_ids {
                per_body
                    .entry(pass_id.clone())
                    .or_default()
                    .mounts
                    .push(hole_mount(joint));
            }
        }

        if emits_seat_features(joint.kind) || is_hardware_closure {
            let semantic = joint
                .hardware
                .as_ref()
                .and_then(|hw| hw.seat_semantic)
                .or_else(|| {
                    has_receiver
                        .then(|| seat_semantic_for_body(config, &joint.receiver_body_id))
                        .flatten()
                });
            let hw = joint.hardware.clone().unwrap_or_else(|| {
                JointHardwareSpec::default_for_hole(joint.hole_diameter, span, semantic)
            });

            if is_hardware_closure
                && let Some(entry_id) = joint.pass_through_body_ids.first()
                && span > 0.0
            {
                let z_lo = joint.z_from.min(joint.z_to);
                let z_hi = joint.z_from.max(joint.z_to);
                per_body.entry(entry_id.clone()).or_default().features.push(
                    BodyOp::SubtractCylinder {
                        id: format!("bore:{}", joint.id),
                        at: joint.at,
                        radius: joint.hole_diameter / 2.0,
                        z_min: z_lo,
                        z_max: z_hi,
                        semantic: None,
                    },
                );
            }

            if weight_through_bore && has_receiver {
                per_body
                    .entry(joint.receiver_body_id.clone())
                    .or_default()
                    .features
                    .push(BodyOp::SubtractCylinder {
                        id: format!("seat:{}", joint.id),
                        at: joint.at,
                        radius: joint.hole_diameter / 2.0,
                        z_min: joint.z_from.min(joint.z_to),
                        z_max: joint.z_from.max(joint.z_to),
                        semantic: None,
                    });
            } else if has_receiver
                && (receiver_accepts_boss || is_hardware_closure)
                && (span > 0.0 || hw.seat_entry_z.is_some())
                && let Some(semantic) = semantic
            {
                emit_receiver_seat(
                    &mut compiled,
                    &mut per_body,
                    joint,
                    receiver,
                    &hw,
                    span,
                    semantic,
                );
            }
            let upward = joint.axis.z >= 0.0;
            if (emits_counterbore(joint.kind) || is_hardware_closure)
                && let Some(entry_id) = joint.pass_through_body_ids.first()
                && let Some(entry_body) = bodies_by_id.get(entry_id.as_str()).copied()
                && (is_hardware_closure || entry_body.body.thickness >= 2.0)
            {
                let head_semantic = match hw.head_profile {
                    ScrewHeadProfile::Countersunk => FeatureSemantic::Countersink,
                    ScrewHeadProfile::Flat => FeatureSemantic::Counterbore,
                };
                let cb_id = if is_hardware_closure {
                    format!("head:{}", joint.id)
                } else if head_semantic == FeatureSemantic::Countersink {
                    format!("countersink:{}", joint.id)
                } else {
                    format!("counterbore:{}", joint.id)
                };
                let cb_height = if is_hardware_closure {
                    hw.head_height
                } else {
                    hw.head_height.min(entry_body.body.thickness * 0.6).min(1.5)
                };
                let entry_z = if is_hardware_closure {
                    joint.z_from
                } else {
                    entry_body.body.z.unwrap_or(0.0)
                };
                // Upward screw enters the lower face (`entry_z`); downward screw enters the
                // upper face (`entry_z + thickness - cb_height`).
                let cb_z = if upward {
                    entry_z
                } else {
                    entry_z + entry_body.body.thickness - cb_height
                };
                // Flat heads sink a straight counterbore; countersunk heads sink a
                // true cone flaring toward the entry face around the shaft drill.
                let feature = if head_semantic == FeatureSemantic::Countersink {
                    let (diameter, end_diameter) = if upward {
                        (hw.head_diameter, joint.hole_diameter)
                    } else {
                        (joint.hole_diameter, hw.head_diameter)
                    };
                    BodyOp::SubtractCone {
                        id: cb_id,
                        at: joint.at,
                        r_bottom: diameter / 2.0,
                        r_top: end_diameter / 2.0,
                        z_min: cb_z,
                        z_max: cb_z + cb_height,
                        semantic: Some(head_semantic),
                    }
                } else {
                    BodyOp::SubtractCylinder {
                        id: cb_id,
                        at: joint.at,
                        radius: hw.head_diameter / 2.0,
                        z_min: cb_z,
                        z_max: cb_z + cb_height,
                        semantic: Some(head_semantic),
                    }
                };
                per_body
                    .entry(entry_id.clone())
                    .or_default()
                    .features
                    .push(feature);
            }
            if joint.hardware.is_some() && has_receiver {
                let notes = hw.hardware_notes.clone();
                let (hw_id, hw_part_id) = if is_hardware_closure {
                    (
                        format!("screw:{}", joint.id),
                        joint
                            .pass_through_body_ids
                            .first()
                            .cloned()
                            .unwrap_or_else(|| joint.receiver_body_id.clone()),
                    )
                } else {
                    (
                        format!("joint:{}", joint.id),
                        joint.receiver_body_id.clone(),
                    )
                };
                compiled.hardware.push(MechanicalHardwareSpecification {
                    id: hw_id,
                    part_id: hw_part_id,
                    feature_id: joint.id.clone(),
                    designation: hw.designation,
                    thread: hw.thread.clone(),
                    length: hw.screw_length,
                    quantity: 1,
                    notes: notes.clone(),
                    tolerance: None,
                });
                if semantic == Some(FeatureSemantic::HeatSetInsert)
                    && let Some(insert_length) = hw.insert_length
                {
                    let insert_designation = if is_hardware_closure {
                        "Custom insert"
                    } else {
                        "Heat-set insert"
                    };
                    compiled.hardware.push(MechanicalHardwareSpecification {
                        id: format!("insert:{}", joint.id),
                        part_id: joint.receiver_body_id.clone(),
                        feature_id: joint.id.clone(),
                        designation: insert_designation.into(),
                        thread: hw.thread,
                        length: insert_length,
                        quantity: 1,
                        notes,
                        tolerance: None,
                    });
                }
            }
        }

        if joint.needs_pcb_hole {
            let keepout_diameter = joint.pcb_keepout_diameter.unwrap_or_else(|| {
                joint.boss_diameter.unwrap_or(joint.hole_diameter) + 2.0 * config.clearance
            });
            let is_suspension = matches!(
                joint.kind,
                JointKind::TrayStandoff | JointKind::RigidSupport
            );
            compiled.pcb_requirements.push(CompiledPcbRequirement {
                requirement: PcbMountRequirement {
                    id: joint.id.clone(),
                    at: joint.at,
                    drill_diameter: pcb_drill_diameter(joint, config.clearance),
                    keepout_diameter,
                },
                is_suspension,
                is_boss_or_suspension: is_suspension
                    || is_boss
                    || (!has_receiver && joint.boss_diameter.is_some()),
            });
        }
    }

    for (body_id, body_joints) in &per_body {
        let body = bodies_by_id.get(body_id.as_str()).copied();
        compiled.ops_by_body.insert(
            body_id.clone(),
            lower_body_joints(
                body,
                &body_joints.mounts,
                &body_joints.features,
                &mut compiled.diagnostics,
            ),
        );
    }

    compiled
}

fn emit_receiver_seat(
    compiled: &mut CompiledJoints,
    per_body: &mut BTreeMap<String, BodyJoints>,
    joint: &JointSpec,
    receiver: Option<&CaseIR>,
    hw: &JointHardwareSpec,
    span: f64,
    semantic: FeatureSemantic,
) {
    let z_lo = joint.z_from.min(joint.z_to);
    let z_hi = joint.z_from.max(joint.z_to);
    let enters_from_top = seat_enters_from_top(joint);
    // Anchor the pilot/insert seat at the mating face of the receiver:
    // upward screws enter from `z_lo`, top-entry screws from `z_hi`, unless an
    // explicit `seat_entry_z` (e.g. gasket `parting - boss_depth`) overrides it.
    let entry_z = hw
        .seat_entry_z
        .unwrap_or(if enters_from_top { z_hi } else { z_lo });
    let requested = if hw.seat_entry_z.is_some() {
        hw.seat_depth.max(0.0)
    } else {
        hw.seat_depth.min(span).max(0.0)
    };
    let is_hardware_closure = joint.kind == JointKind::ClosureScrew && joint.hardware.is_some();
    let solved = if is_blind_receiver_semantic(semantic) && !is_hardware_closure {
        let (stock_lo, stock_hi) =
            receiver.map_or((z_lo, z_hi), super::datums::body_z_span_or_zero);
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
            let seat_z = if enters_from_top {
                entry_z - requested
            } else {
                entry_z
            };
            Some((seat_z, requested))
        }
    };
    if let Some((seat_z, seat_height)) = solved_seat {
        let seat_prefix = if is_hardware_closure {
            if semantic == FeatureSemantic::TappedHole {
                "tap"
            } else {
                "insert"
            }
        } else {
            "seat"
        };
        let seat_id = format!("{seat_prefix}:{}", joint.id);
        let entry = per_body.entry(joint.receiver_body_id.clone()).or_default();
        entry.features.push(BodyOp::SubtractCylinder {
            id: seat_id,
            at: joint.at,
            radius: hw.pilot_diameter / 2.0,
            z_min: seat_z,
            z_max: seat_z + seat_height,
            semantic: Some(semantic),
        });
        if let Some((lead_diameter, lead_depth)) = hw.seat_lead
            && lead_depth > 0.0
            && seat_height > 0.0
        {
            let depth = lead_depth.min(seat_height);
            let lead_semantic = if semantic == FeatureSemantic::HeatSetInsert {
                FeatureSemantic::HeatSetInsertLead
            } else {
                semantic
            };
            let (z_min, z_max, r_bottom, r_top) = if enters_from_top {
                (
                    seat_z + seat_height - depth,
                    seat_z + seat_height,
                    hw.pilot_diameter / 2.0,
                    lead_diameter / 2.0,
                )
            } else {
                (
                    seat_z,
                    seat_z + depth,
                    lead_diameter / 2.0,
                    hw.pilot_diameter / 2.0,
                )
            };
            entry.features.push(BodyOp::SubtractCone {
                id: format!("{seat_prefix}-lead:{}", joint.id),
                at: joint.at,
                r_bottom,
                r_top,
                z_min,
                z_max,
                semantic: Some(lead_semantic),
            });
        }
    }
}

/// Seat semantics whose bores terminate blind inside the receiver stock.
fn is_blind_receiver_semantic(semantic: FeatureSemantic) -> bool {
    matches!(
        semantic,
        FeatureSemantic::HeatSetInsert
            | FeatureSemantic::HeatSetInsertLead
            | FeatureSemantic::TappedHole
    )
}

/// XY centers of blind-receiver seat bores, used to suppress the matching
/// full-height mount drills so bores never punch through the far exterior face.
fn blind_seat_points(features: &[BodyOp]) -> Vec<Vec2> {
    features
        .iter()
        .filter_map(|op| {
            let (at, semantic) = match op {
                BodyOp::SubtractCylinder { at, semantic, .. }
                | BodyOp::SubtractCone { at, semantic, .. } => (at, semantic),
                _ => return None,
            };
            (*semantic)
                .filter(|semantic| is_blind_receiver_semantic(*semantic))
                .map(|_| *at)
        })
        .collect()
}

/// Shell Z-band parameters needed to place mount bosses and through-drills.
#[derive(Clone, Copy)]
struct JointShellSpan {
    is_lid: bool,
    base: f64,
    thickness: f64,
    wall_height: f64,
}

impl JointShellSpan {
    fn from_body(body: &CaseBody) -> Self {
        // Flat plates ignore nominal wall values; lids (including integrated
        // plate frames) hang bosses from the roof slab while trays rise them
        // from the floor slab.
        let wall_height = if body.is_flat_plate() {
            0.0
        } else {
            body.wall_height
                .filter(|h| h.is_finite() && *h > 0.0)
                .unwrap_or(0.0)
        };
        Self {
            is_lid: body.is_lid_shell(),
            base: body.z.unwrap_or(0.0),
            thickness: body.thickness,
            wall_height,
        }
    }
}

/// Stock Z span a body's joint holes drill through: the existing `Extrude`
/// bounds when the body already carries stock ops, else the nominal scalar
/// span. Pre-extended tilted shells (stock from `z_deepest - 1.0`) therefore
/// drill bottom-entry holes all the way down with no wedge-time fixup.
fn joint_stock_span(body: Option<&CaseIR>, span: JointShellSpan) -> (f64, f64) {
    let scalar = (span.base, span.base + span.thickness + span.wall_height);
    let Some(body) = body else {
        return scalar;
    };
    let mut z_min = f64::INFINITY;
    let mut z_max = f64::NEG_INFINITY;
    for op in &body.body.ops {
        if let BodyOp::Extrude {
            z_min: lo,
            z_max: hi,
            ..
        } = op
            && lo.is_finite()
            && hi.is_finite()
        {
            z_min = z_min.min(*lo);
            z_max = z_max.max(*hi);
        }
    }
    // An alignment tongue (`StepRabbet` with positive inset) rises above the
    // seam, but through-drills stop at the seam as they did on legacy shells.
    for op in &body.body.ops {
        if let BodyOp::StepRabbet {
            z_min: seam, inset, ..
        } = op
            && *inset > 0.0
            && seam.is_finite()
        {
            z_max = z_max.min(*seam);
        }
    }
    if z_max > z_min {
        (z_min, z_max)
    } else {
        scalar
    }
}

/// Lower one body's mounts and staged seat/support ops to final [`BodyOp`]s.
///
/// Mounts become `boss:` `UnionCylinder` unions plus `hole:` `SubtractCylinder`
/// through-drills spanning the body's stock; blind-receiver seats suppress
/// their mount drill. Staged seat/support ops are validated and extended to
/// the stock floor. On pre-extended stock (a tilted shell extruded from
/// `stock_z_min = z_deepest - 1.0`), cuts starting at the nominal base extend
/// down to the stock floor, and bottom-entry countersink cones gain a downward
/// clearance cylinder so the wedge clip cannot bury them.
fn lower_body_joints(
    body: Option<&CaseIR>,
    mounts: &[Mount],
    features: &[BodyOp],
    diagnostics: &mut Vec<Finding>,
) -> Vec<BodyOp> {
    let span = body.map_or(
        JointShellSpan {
            is_lid: false,
            base: 0.0,
            thickness: 0.0,
            wall_height: 0.0,
        },
        |body| JointShellSpan::from_body(&body.body),
    );
    let (stock_lo, stock_hi) = joint_stock_span(body, span);
    let mut ops = Vec::new();
    lower_mounts_to_ops(span, stock_lo, stock_hi, mounts, features, &mut ops);
    lower_features_to_ops(span.base, stock_lo, features, diagnostics, &mut ops);
    ops
}

/// Lower resolved mounts (`UnionCylinder` bosses + `SubtractCylinder`
/// through-drills) onto `ops`, suppressing full-height drills at
/// blind-receiver seat centers.
///
/// Lid bosses hang from the roof slab underside (`base + wall_height - height`),
/// matching the slab orientation; tray/plate bosses rise from the floor slab.
fn lower_mounts_to_ops(
    span: JointShellSpan,
    stock_lo: f64,
    stock_hi: f64,
    mounts: &[Mount],
    features: &[BodyOp],
    ops: &mut Vec<BodyOp>,
) {
    // Blind receivers terminate in bounded seat bores; skip their mount drills
    // so bores never punch through the far exterior face. Boss unions stay.
    let blind_seats = blind_seat_points(features);
    for mount in mounts {
        let mut hole_low = stock_lo;
        let mut hole_high = stock_hi;
        if mount.kind == MountKind::Boss
            && let (Some(diameter), Some(height)) = (mount.boss_diameter, mount.height)
        {
            let boss_base = if span.is_lid {
                span.base + span.wall_height - height
            } else {
                span.base + span.thickness
            };
            hole_low = hole_low.min(boss_base);
            hole_high = hole_high.max(boss_base + height);
            let id = unique_op_id_in_ops(ops, &format!("boss:{}", mount.id));
            ops.push(BodyOp::UnionCylinder {
                id,
                at: mount.at,
                radius: diameter / 2.0,
                z_min: boss_base,
                z_max: boss_base + height,
                semantic: None,
            });
        }
        if blind_seats
            .iter()
            .any(|seat| (seat.x - mount.at.x).abs() < 1e-9 && (seat.y - mount.at.y).abs() < 1e-9)
        {
            continue;
        }
        let id = unique_op_id_in_ops(ops, &format!("hole:{}", mount.id));
        ops.push(BodyOp::SubtractCylinder {
            id,
            at: mount.at,
            radius: mount.hole_diameter / 2.0,
            z_min: hole_low,
            z_max: hole_high,
            semantic: None,
        });
    }
}

/// Validate staged seat/support ops and extend them to the stock floor.
///
/// Supports lower before seats so a later support cannot fill a bore where
/// the two overlap. Invalid geometry reports a `mechanical:joint-geometry`
/// error and skips that op instead of silently dropping it. Equal-diameter
/// cones lower to cylinders.
fn lower_features_to_ops(
    nominal_base: f64,
    stock_lo: f64,
    features: &[BodyOp],
    diagnostics: &mut Vec<Finding>,
    ops: &mut Vec<BodyOp>,
) {
    let (supports, seats) = features.iter().partition::<Vec<_>, _>(|op| {
        matches!(
            op,
            BodyOp::UnionPrism {
                allow_exterior: false,
                ..
            }
        )
    });
    for staged in supports.into_iter().chain(seats) {
        let id = staged.id().to_string();
        let invalid = |what: &str| Finding {
            id: "mechanical:joint-geometry".into(),
            severity: Severity::Error,
            scope: Scope::Case,
            message: format!("Joint feature '{id}' ({what}) has invalid geometry; it was skipped."),
            target_ids: vec![id.clone()],
        };
        let valid_span =
            |z_min: f64, z_max: f64| z_min.is_finite() && z_max.is_finite() && z_max > z_min;
        match staged {
            BodyOp::SubtractCylinder {
                at,
                radius,
                z_min,
                z_max,
                semantic,
                ..
            } => {
                if !valid_span(*z_min, *z_max) {
                    diagnostics.push(invalid("round-seat"));
                    continue;
                }
                if !radius.is_finite() || *radius <= 0.0 {
                    diagnostics.push(invalid("round-seat"));
                    continue;
                }
                let op_id = unique_op_id_in_ops(ops, &id);
                ops.push(BodyOp::SubtractCylinder {
                    id: op_id,
                    at: *at,
                    radius: *radius,
                    z_min: extend_to_stock_floor(*z_min, nominal_base, stock_lo),
                    z_max: *z_max,
                    semantic: *semantic,
                });
            }
            BodyOp::SubtractCone {
                at,
                r_bottom,
                r_top,
                z_min,
                z_max,
                semantic,
                ..
            } => {
                if !valid_span(*z_min, *z_max) {
                    diagnostics.push(invalid("conical-seat"));
                    continue;
                }
                if !r_bottom.is_finite() || !r_top.is_finite() || *r_bottom <= 0.0 || *r_top <= 0.0
                {
                    diagnostics.push(invalid("conical-seat"));
                    continue;
                }
                let op_id = unique_op_id_in_ops(ops, &id);
                if r_bottom == r_top {
                    ops.push(BodyOp::SubtractCylinder {
                        id: op_id,
                        at: *at,
                        radius: *r_bottom,
                        z_min: extend_to_stock_floor(*z_min, nominal_base, stock_lo),
                        z_max: *z_max,
                        semantic: *semantic,
                    });
                } else {
                    ops.push(BodyOp::SubtractCone {
                        id: op_id.clone(),
                        at: *at,
                        r_bottom: *r_bottom,
                        r_top: *r_top,
                        z_min: *z_min,
                        z_max: *z_max,
                        semantic: *semantic,
                    });
                    // Keep the countersink cone angle intact and add a straight
                    // clearance extension underneath on pre-extended stock so
                    // the wedge clip cannot bury a tilted bottom countersink.
                    if *z_min <= nominal_base + 1e-6 && *z_min > stock_lo + 1e-6 {
                        let ext_id = unique_op_id_in_ops(ops, &format!("{op_id}:wedge-ext"));
                        ops.push(BodyOp::SubtractCylinder {
                            id: ext_id,
                            at: *at,
                            radius: *r_bottom,
                            z_min: stock_lo,
                            z_max: *z_min,
                            semantic: *semantic,
                        });
                    }
                }
            }
            BodyOp::UnionPrism {
                ring,
                z_min,
                z_max,
                semantic,
                ..
            } => {
                if ring.validate().is_err() {
                    diagnostics.push(invalid("support-prism"));
                    continue;
                }
                if !valid_span(*z_min, *z_max) {
                    diagnostics.push(invalid("support-prism"));
                    continue;
                }
                let op_id = unique_op_id_in_ops(ops, &id);
                ops.push(BodyOp::UnionPrism {
                    id: op_id,
                    ring: ring.clone(),
                    z_min: extend_to_stock_floor(*z_min, nominal_base, stock_lo),
                    z_max: *z_max,
                    allow_exterior: false,
                    semantic: *semantic,
                });
            }
            BodyOp::SubtractPrism {
                ring,
                z_min,
                z_max,
                semantic,
                ..
            } => {
                if ring.validate().is_err() {
                    diagnostics.push(invalid("prism-pocket"));
                    continue;
                }
                if !valid_span(*z_min, *z_max) {
                    diagnostics.push(invalid("prism-pocket"));
                    continue;
                }
                let op_id = unique_op_id_in_ops(ops, &id);
                ops.push(BodyOp::SubtractPrism {
                    id: op_id,
                    ring: ring.clone(),
                    z_min: extend_to_stock_floor(*z_min, nominal_base, stock_lo),
                    z_max: *z_max,
                    semantic: *semantic,
                });
            }
            // Joint accumulation only stages seat/support ops.
            _ => {}
        }
    }
}

/// Extend a cut starting at the nominal base down to the stock floor on
/// pre-extended stock (a tilted shell extruded from `z_deepest - 1.0`);
/// otherwise return `z_min` unchanged.
fn extend_to_stock_floor(z_min: f64, nominal_base: f64, stock_lo: f64) -> f64 {
    if z_min <= nominal_base + 1e-6 && z_min > stock_lo + 1e-6 {
        stock_lo
    } else {
        z_min
    }
}

/// Appends compiled joint ops onto resolved case bodies, uniquifying op ids
/// against each body's existing ops. Bodies always carry stock `Extrude` ops
/// by Stage 3, so no legacy `mounts`/`features` fallback exists here.
pub fn apply_compiled_joints(bodies: &mut [CaseIR], compiled: &CompiledJoints) {
    for body in bodies {
        let Some(ops) = compiled.ops_by_body.get(&body.body.id) else {
            continue;
        };
        for op in ops {
            let mut op = op.clone();
            *op.id_mut() = unique_op_id_in_ops(&body.body.ops, op.id());
            body.body.ops.push(op);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mechanical::shell_builder::ShellBuilder;
    use crate::mechanical::tilt::{ResolvedUnderside, SlopedUnderside};
    use crate::test_support::*;

    fn ops_plate(id: &str, z: f64, thickness: f64) -> CaseIR {
        ShellBuilder::flat_plate(
            0,
            id,
            id,
            "board",
            if id == "plate" {
                BodyRole::Plate
            } else {
                BodyRole::MidLayer
            },
            z,
            thickness,
            vec![rectangle(0.0, 0.0, 60.0, 40.0)],
        )
        .unwrap()
        .build()
    }

    fn ops_bottom(z_bottom: f64, floor_z: f64, wall_top: f64) -> CaseIR {
        ShellBuilder::walled_tub(
            0,
            "bottom",
            "bottom",
            "board",
            z_bottom,
            floor_z,
            wall_top,
            2.0,
            None,
            None,
            vec![rectangle(0.0, 0.0, 60.0, 40.0)],
        )
        .unwrap()
        .build()
    }

    fn ops_lid(id: &str, z_base: f64, thickness: f64, wall_height: f64, stock_top: f64) -> CaseIR {
        let mut shell = ShellBuilder::multi_band_shell(
            0,
            id,
            id,
            "board",
            BodyRole::TopCase,
            z_base,
            thickness,
            Some(wall_height),
            Some(2.0),
            vec![rectangle(0.0, 0.0, 60.0, 40.0)],
        );
        shell
            .extrude_band(
                "shell-stock",
                &[rectangle(0.0, 0.0, 60.0, 40.0)],
                z_base,
                stock_top,
            )
            .unwrap();
        shell.build()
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

    fn find_op<'a>(ops: &'a [BodyOp], prefix: &str) -> &'a BodyOp {
        ops.iter()
            .find(|op| op.id().starts_with(prefix))
            .unwrap_or_else(|| panic!("missing {prefix} in {ops:?}"))
    }

    fn cylinder_span(op: &BodyOp) -> (f64, f64, f64) {
        match op {
            BodyOp::UnionCylinder {
                radius,
                z_min,
                z_max,
                ..
            }
            | BodyOp::SubtractCylinder {
                radius,
                z_min,
                z_max,
                ..
            } => (*radius, *z_min, *z_max),
            other => panic!("expected cylinder, got {other:?}"),
        }
    }

    #[test]
    fn closure_screw_creates_boss_on_walled_bottom_hole_on_plate_and_pcb_requirement() {
        let cfg = config();
        let mut bodies = vec![ops_plate("plate", 3.5, 1.5), ops_bottom(-6.0, -4.0, 2.0)];
        let joints = vec![base_joint(
            JointKind::ClosureScrew,
            "closure-1",
            "bottom",
            vec!["plate"],
        )];

        let compiled = compile_joints(&joints, &bodies, &cfg);
        let bottom_ops = &compiled.ops_by_body["bottom"];
        let (radius, z_min, z_max) = cylinder_span(find_op(bottom_ops, "boss:closure-1"));
        assert!((radius - 3.0).abs() < 1e-9);
        assert!((z_min - -4.0).abs() < 1e-9);
        assert!((z_max - 0.0).abs() < 1e-9);
        let (radius, z_min, z_max) = cylinder_span(find_op(bottom_ops, "hole:closure-1"));
        assert!((radius - 1.1).abs() < 1e-9);
        assert!((z_min - -6.0).abs() < 1e-9);
        assert!((z_max - 2.0).abs() < 1e-9);

        let plate_ops = &compiled.ops_by_body["plate"];
        assert_eq!(plate_ops.len(), 1);
        let (radius, z_min, z_max) = cylinder_span(find_op(plate_ops, "hole:closure-1"));
        assert!((radius - 1.1).abs() < 1e-9);
        assert!((z_min - 3.5).abs() < 1e-9);
        assert!((z_max - 5.0).abs() < 1e-9);

        assert_eq!(compiled.pcb_requirements.len(), 1);
        apply_compiled_joints(&mut bodies, &compiled);
        assert!(
            bodies[1]
                .body
                .ops
                .iter()
                .any(|op| op.id().starts_with("boss:closure-1"))
        );

        assert!((compiled.pcb_requirements[0].requirement.drill_diameter - 6.4).abs() < 1e-9);
        assert!((compiled.pcb_requirements[0].requirement.keepout_diameter - 6.4).abs() < 1e-9);
    }

    #[test]
    fn tray_standoff_and_rigid_support_derive_distinct_pcb_drill_diameters() {
        let tray_cfg = config();
        let bodies = vec![ops_plate("plate", 3.5, 1.5), ops_bottom(-6.0, -4.0, 2.0)];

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
        assert!(matches!(
            find_op(&tray_compiled.ops_by_body["bottom"], "boss:standoff-1"),
            BodyOp::UnionCylinder { .. }
        ));
        assert!(!tray_compiled.ops_by_body.contains_key("plate"));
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
        assert!(matches!(
            find_op(&rigid_compiled.ops_by_body["bottom"], "boss:rigid-1"),
            BodyOp::UnionCylinder { .. }
        ));
        assert!(matches!(
            find_op(&rigid_compiled.ops_by_body["plate"], "hole:rigid-1"),
            BodyOp::SubtractCylinder { .. }
        ));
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
        let bodies = vec![
            ops_plate("plate", 3.5, 2.5),
            ops_lid("top-case", 5.0, 3.0, 6.0, 14.0),
        ];
        let mut joint = base_joint(JointKind::TopMountScrew, "top-1", "top-case", vec!["plate"]);
        joint.needs_pcb_hole = false;
        joint.z_from = 5.0;
        joint.z_to = 8.0;

        let compiled = compile_joints(std::slice::from_ref(&joint), &bodies, &cfg);
        let seat = find_op(&compiled.ops_by_body["top-case"], "seat:top-1");
        let BodyOp::SubtractCylinder {
            z_min,
            z_max,
            radius,
            semantic,
            ..
        } = seat
        else {
            panic!("expected seat bore, got {seat:?}");
        };
        assert_eq!(*semantic, Some(FeatureSemantic::HeatSetInsert));
        // Pilot diameter for heat-set M2 insert is 3.2 mm (not clearance 2.2 mm).
        assert!((radius * 2.0 - 3.2).abs() < 1e-9);
        assert!((*z_min - 5.0).abs() < 1e-9);
        assert!(*z_max > *z_min);
        let bore = find_op(&compiled.ops_by_body["plate"], "counterbore:top-1");
        assert!(
            matches!(
                bore,
                BodyOp::SubtractCylinder {
                    semantic: Some(FeatureSemantic::Counterbore),
                    ..
                }
            ),
            "expected counterbore, got {bore:?}"
        );
        assert!(compiled.pcb_requirements.is_empty());

        cfg.method = PlateMethod::Cnc;
        let cnc_compiled = compile_joints(&[joint], &bodies, &cfg);
        let seat = find_op(&cnc_compiled.ops_by_body["top-case"], "seat:top-1");
        let BodyOp::SubtractCylinder {
            radius, semantic, ..
        } = seat
        else {
            panic!("expected seat bore, got {seat:?}");
        };
        assert_eq!(*semantic, Some(FeatureSemantic::TappedHole));
        assert!((radius * 2.0 - 1.7).abs() < 1e-9);
    }

    #[test]
    fn downward_axis_and_flat_head_emit_upper_face_countersink_cone_and_hardware() {
        let cfg = config();
        let bodies = vec![ops_plate("plate", 3.5, 2.5), ops_bottom(-6.0, -4.0, 2.0)];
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
            seat_lead: None,
            seat_entry_z: None,
            seat_semantic: None,
            insert_length: None,
            hardware_notes: None,
        });
        let compiled = compile_joints(&[joint], &bodies, &cfg);
        let cone = find_op(&compiled.ops_by_body["plate"], "countersink:bm-1");
        let BodyOp::SubtractCone {
            z_min,
            z_max,
            r_bottom,
            r_top,
            semantic,
            ..
        } = cone
        else {
            panic!("expected countersink cone, got {cone:?}");
        };
        assert_eq!(*semantic, Some(FeatureSemantic::Countersink));
        // Entry body is plate [3.5, 6.0]; downward screw enters from top face (6.0 - 1.2 = 4.8),
        // flaring from the 2.2 mm shaft at the cone base to the 4.0 mm head at the top face.
        assert!((*z_min - 4.8).abs() < 1e-9);
        assert!((*z_max - 6.0).abs() < 1e-9);
        assert!((r_bottom * 2.0 - 2.2).abs() < 1e-9);
        assert!((r_top * 2.0 - 4.0).abs() < 1e-9);
        // Receiver seat sits at top end of bottom boss [3.5 - 3.0 = 0.5, 3.5].
        let seat = find_op(&compiled.ops_by_body["bottom"], "seat:bm-1");
        let BodyOp::SubtractCylinder { z_min, radius, .. } = seat else {
            panic!("expected receiver seat, got {seat:?}");
        };
        assert!((*z_min - 0.5).abs() < 1e-9);
        assert!((radius * 2.0 - 1.6).abs() < 1e-9);
        assert_eq!(compiled.hardware.len(), 1);
        assert_eq!(compiled.hardware[0].thread, "M2 × 0.4");
    }

    #[test]
    fn upward_countersink_cone_flares_toward_the_lower_entry_face() {
        let cfg = config();
        let bodies = vec![ops_plate("plate", 3.5, 2.5), ops_bottom(-6.0, -4.0, 2.0)];
        let mut joint = base_joint(JointKind::BottomMountScrew, "up-1", "bottom", vec!["plate"]);
        joint.z_from = -4.0;
        joint.z_to = 3.5;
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
            seat_lead: None,
            seat_entry_z: None,
            seat_semantic: None,
            insert_length: None,
            hardware_notes: None,
        });
        let compiled = compile_joints(&[joint], &bodies, &cfg);
        let cone = find_op(&compiled.ops_by_body["plate"], "countersink:up-1");
        let BodyOp::SubtractCone {
            z_min,
            z_max,
            r_bottom,
            r_top,
            ..
        } = cone
        else {
            panic!("expected countersink cone, got {cone:?}");
        };
        // Upward screw enters the lower face: wide head at the cone base.
        assert!((*z_min - 3.5).abs() < 1e-9);
        assert!((*z_max - 4.7).abs() < 1e-9);
        assert!((r_bottom * 2.0 - 4.0).abs() < 1e-9);
        assert!((r_top * 2.0 - 2.2).abs() < 1e-9);
    }

    #[test]
    fn tray_standoff_emits_bounded_blind_seat_with_solid_roof() {
        let mut cfg = config();
        cfg.method = PlateMethod::Printed;
        // Bottom Tray stock [-6, 2]; post spans floor top (-4) to PCB underside (0).
        let bodies = vec![ops_bottom(-6.0, -4.0, 2.0)];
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
        let seat = find_op(&compiled.ops_by_body["bottom"], "seat:post-1");
        let BodyOp::SubtractCylinder {
            z_min,
            z_max,
            radius,
            semantic,
            ..
        } = seat
        else {
            panic!("expected blind post seat, got {seat:?}");
        };
        assert!((*z_min - -3.5).abs() < 1e-9, "seat z = {z_min}");
        assert!((*z_max - 0.0).abs() < 1e-9, "seat top = {z_max}");
        assert!((radius * 2.0 - 3.2).abs() < 1e-9, "insert pilot");
        assert_eq!(*semantic, Some(FeatureSemantic::HeatSetInsert));
        // Roof below the bore end to the exterior bottom face.
        let roof = z_min - -6.0;
        assert!(roof >= MIN_BLIND_ROOF_MM, "roof = {roof}");
        // Boss union stays so the post itself is still emitted, and the blind
        // drill is replaced by its bounded seat bore.
        assert!(matches!(
            find_op(&compiled.ops_by_body["bottom"], "boss:post-1"),
            BodyOp::UnionCylinder { .. }
        ));
        assert!(
            !compiled.ops_by_body["bottom"]
                .iter()
                .any(|op| op.id().starts_with("hole:post-1")),
            "blind drill must be suppressed: {:?}",
            compiled.ops_by_body["bottom"]
        );
    }

    #[test]
    fn shallow_top_receiver_clamps_seat_to_preserve_blind_roof() {
        let mut cfg = config();
        cfg.method = PlateMethod::Printed;
        // Top-case slab [5, 7]: only 2.0 mm of stock above the plate-top entry.
        let mut slab = ops_plate("top-case", 5.0, 2.0);
        slab.body.role = BodyRole::TopCase;
        let bodies = vec![slab];
        let mut joint = base_joint(JointKind::TopMountScrew, "top-1", "top-case", vec![]);
        joint.z_from = 5.0;
        joint.z_to = 7.0;
        joint.needs_pcb_hole = false;

        let compiled = compile_joints(std::slice::from_ref(&joint), &bodies, &cfg);
        let seat = find_op(&compiled.ops_by_body["top-case"], "seat:top-1");
        let BodyOp::SubtractCylinder {
            z_min,
            z_max,
            radius,
            ..
        } = seat
        else {
            panic!("expected clamped blind seat, got {seat:?}");
        };
        assert!(
            (*z_min - 5.0).abs() < 1e-9,
            "seat stays anchored at entry, z = {z_min}"
        );
        assert!(
            (*z_max - 5.5).abs() < 1e-9,
            "seat clamped to 0.5 mm, top = {z_max}"
        );
        assert!((radius * 2.0 - 3.2).abs() < 1e-9, "insert pilot");
        let roof = 7.0 - z_max;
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
        let mut slab = ops_plate("top-case", 5.0, 1.0);
        slab.body.role = BodyRole::TopCase;
        let bodies = vec![slab];
        let mut joint = base_joint(JointKind::TopMountScrew, "top-1", "top-case", vec![]);
        joint.z_from = 5.0;
        joint.z_to = 6.0;
        joint.needs_pcb_hole = false;

        let compiled = compile_joints(std::slice::from_ref(&joint), &bodies, &cfg);
        assert!(
            !compiled.ops_by_body["top-case"]
                .iter()
                .any(|op| op.id().starts_with("seat:")),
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
    fn through_closure_drill_stays_while_blind_post_drill_is_suppressed() {
        let cfg = config();
        let bodies = vec![ops_bottom(-6.0, -4.0, 2.0)];
        let mut post = base_joint(JointKind::TrayStandoff, "post", "bottom", vec![]);
        post.z_from = -4.0;
        post.z_to = 0.0;
        let mut closure = base_joint(JointKind::ClosureScrew, "cl", "bottom", vec![]);
        closure.at = Vec2 { x: 40.0, y: 20.0 };

        let compiled = compile_joints(&[post, closure], &bodies, &cfg);
        let ops = &compiled.ops_by_body["bottom"];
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
        cfg.architecture = EnclosureArchitecture::Rigid {
            integrated_plate_frame: false,
            bottom_style: MechanicalBottomStyle::Sheet,
            middle_frame: false,
        };
        let bodies = vec![
            ops_plate("plate", 3.5, 2.0),
            ops_plate("middle-frame", -2.0, 5.5),
            ops_plate("bottom", -4.0, 2.0),
        ];
        let bolt = base_joint(
            JointKind::SandwichThroughBolt,
            "bolt-1",
            "bottom",
            vec!["plate", "middle-frame"],
        );
        let compiled = compile_joints(&[bolt], &bodies, &cfg);

        for body_id in ["plate", "middle-frame", "bottom"] {
            let ops = &compiled.ops_by_body[body_id];
            assert!(
                ops.iter()
                    .any(|op| matches!(op, BodyOp::SubtractCylinder { id, .. } if id.starts_with("hole:bolt-1"))),
                "{body_id} keeps a through hole: {ops:?}"
            );
            assert!(
                !ops.iter()
                    .any(|op| matches!(op, BodyOp::UnionCylinder { .. })),
                "{body_id} downgrades bosses: {ops:?}"
            );
        }
        let bore = find_op(&compiled.ops_by_body["plate"], "counterbore:bolt-1");
        assert!(
            matches!(
                bore,
                BodyOp::SubtractCylinder {
                    semantic: Some(FeatureSemantic::Counterbore),
                    ..
                }
            ),
            "expected counterbore, got {bore:?}"
        );
        assert_eq!(compiled.pcb_requirements.len(), 1);
    }

    #[test]
    fn daughterboard_mount_enters_from_standoff_top_not_sealed_inside() {
        let cfg = config();
        let bodies = vec![ops_bottom(-4.6, -1.6, 4.4)];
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
        let seat = find_op(&compiled.ops_by_body["bottom"], "seat:db-0");
        let BodyOp::SubtractCylinder { z_min, z_max, .. } = seat else {
            panic!("expected daughterboard blind seat, got {seat:?}");
        };
        assert!(
            (z_max - 3.4).abs() < 1e-6,
            "daughterboard seat must open at standoff top 3.4, got [{z_min}, {z_max}]"
        );
        assert!(*z_min > -4.6 + MIN_BLIND_ROOF_MM - 1e-6);
    }

    #[test]
    fn ops_lid_boss_hangs_from_roof_not_base_plus_thickness() {
        let mut cfg = config();
        cfg.method = PlateMethod::Printed;
        // Lid walls span [2, 8] (`wall_z_max = 8`), roof slab spans [8, 10].
        let bodies = vec![ops_lid("top-case", 2.0, 2.0, 6.0, 10.0)];
        let mut joint = base_joint(JointKind::TopMountScrew, "top-boss", "top-case", vec![]);
        joint.z_from = 5.0;
        joint.z_to = 8.0;
        joint.needs_pcb_hole = false;

        let compiled = compile_joints(&[joint], &bodies, &cfg);

        let boss = find_op(&compiled.ops_by_body["top-case"], "boss:top-boss");
        let (_, z_min, z_max) = cylinder_span(boss);
        assert_eq!((z_min, z_max), (5.0, 8.0));
    }

    #[test]
    fn ops_mounts_sharing_joint_id_emit_unique_op_ids() {
        let cfg = config();
        let mut bodies = vec![ops_bottom(-6.0, -4.0, 2.0)];
        let first = base_joint(JointKind::ClosureScrew, "shared", "bottom", vec![]);
        let mut second = base_joint(JointKind::ClosureScrew, "shared", "bottom", vec![]);
        second.at = Vec2 { x: 40.0, y: 20.0 };

        let compiled = compile_joints(&[first, second], &bodies, &cfg);
        apply_compiled_joints(&mut bodies, &compiled);

        let ids: Vec<&str> = bodies[0].body.ops.iter().map(BodyOp::id).collect();
        let unique: std::collections::BTreeSet<&str> = ids.iter().copied().collect();
        assert_eq!(unique.len(), ids.len(), "duplicate op IDs: {ids:?}");
        assert_eq!(
            bodies[0]
                .body
                .ops
                .iter()
                .filter(|op| matches!(
                    op,
                    BodyOp::UnionCylinder { id, .. } | BodyOp::SubtractCylinder { id, .. }
                    if id.starts_with("boss:shared") || id.starts_with("hole:shared")
                ))
                .count(),
            4,
            "2*(boss+hole): {ids:?}"
        );
    }

    #[test]
    fn tilted_bottom_extends_holes_and_seats_to_stock_z_min() {
        let cfg = config();
        // 6° typing wedge over y = [0, 40]: plane anchored at the flat base
        // (-6.0) drops to z_deepest at the rear; stock pre-extends 1 mm below.
        let plane =
            SlopedUnderside::from_typing_angle(6.0, Vec2 { x: 30.0, y: 0.0 }, -6.0).unwrap();
        let lo = Vec2 { x: 0.0, y: 0.0 };
        let hi = Vec2 { x: 60.0, y: 40.0 };
        let z_deepest = plane.min_height_over_bounds(lo, hi);
        let stock_z_min = z_deepest - 1.0;
        let resolved = ResolvedUnderside {
            plane,
            lo,
            hi,
            z_front: -6.0,
            z_deepest,
            stock_z_min,
        };
        let bottom = ShellBuilder::walled_tub(
            0,
            "bottom",
            "bottom",
            "board",
            -6.0,
            -4.0,
            2.0,
            2.0,
            None,
            Some(resolved),
            vec![rectangle(0.0, 0.0, 60.0, 40.0)],
        )
        .unwrap()
        .build();
        assert_eq!(bottom.body.z, Some(z_deepest));
        let bodies = vec![bottom];

        // Through closure drill spans the pre-extended stock.
        let mut closure = base_joint(JointKind::ClosureScrew, "cl", "bottom", vec![]);
        closure.at = Vec2 { x: 40.0, y: 20.0 };
        closure.z_from = z_deepest;
        closure.z_to = 0.0;
        // Bottom-entry blind seat starting at the nominal base extends down.
        let mut seat_joint = base_joint(JointKind::BottomMountScrew, "bm", "bottom", vec![]);
        seat_joint.z_from = z_deepest;
        seat_joint.z_to = 0.0;
        seat_joint.needs_pcb_hole = false;
        let compiled = compile_joints(&[closure, seat_joint], &bodies, &cfg);
        let ops = &compiled.ops_by_body["bottom"];
        let hole = find_op(ops, "hole:cl");
        let (_, z_min, _) = cylinder_span(hole);
        assert!(
            (z_min - stock_z_min).abs() < 1e-9,
            "through hole must reach stock_z_min {stock_z_min}, got {z_min}"
        );
        let seat = find_op(ops, "seat:bm");
        let BodyOp::SubtractCylinder { z_min, .. } = seat else {
            panic!("expected blind seat bore, got {seat:?}");
        };
        assert!(
            (*z_min - stock_z_min).abs() < 1e-9,
            "seat must extend to stock_z_min {stock_z_min}, got {z_min}"
        );
    }

    #[test]
    fn tilted_bottom_countersink_gains_downward_clearance_cylinder() {
        let cfg = config();
        let plane =
            SlopedUnderside::from_typing_angle(6.0, Vec2 { x: 30.0, y: 0.0 }, -6.0).unwrap();
        let lo = Vec2 { x: 0.0, y: 0.0 };
        let hi = Vec2 { x: 60.0, y: 40.0 };
        let z_deepest = plane.min_height_over_bounds(lo, hi);
        let stock_z_min = z_deepest - 1.0;
        let resolved = ResolvedUnderside {
            plane,
            lo,
            hi,
            z_front: -6.0,
            z_deepest,
            stock_z_min,
        };
        let bottom = ShellBuilder::walled_tub(
            0,
            "bottom",
            "bottom",
            "board",
            -6.0,
            -4.0,
            2.0,
            2.0,
            None,
            Some(resolved),
            vec![rectangle(0.0, 0.0, 60.0, 40.0)],
        )
        .unwrap()
        .build();
        let bodies = vec![bottom];

        // Bottom-entry countersunk screw through the tilted bottom shell.
        let mut joint = base_joint(JointKind::BottomMountScrew, "cs", "bottom", vec!["bottom"]);
        joint.z_from = z_deepest;
        joint.z_to = 0.0;
        joint.needs_pcb_hole = false;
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
            seat_lead: None,
            seat_entry_z: None,
            seat_semantic: None,
            insert_length: None,
            hardware_notes: None,
        });
        let compiled = compile_joints(&[joint], &bodies, &cfg);
        let ops = &compiled.ops_by_body["bottom"];
        let cone = find_op(ops, "countersink:cs");
        let BodyOp::SubtractCone {
            z_min, r_bottom, ..
        } = cone
        else {
            panic!("expected countersink cone, got {cone:?}");
        };
        assert!((*z_min - z_deepest).abs() < 1e-9);
        let ext = find_op(ops, "countersink:cs:wedge-ext");
        let BodyOp::SubtractCylinder {
            z_min: ext_lo,
            z_max: ext_hi,
            radius,
            ..
        } = ext
        else {
            panic!("expected clearance extension, got {ext:?}");
        };
        assert!((*ext_lo - stock_z_min).abs() < 1e-9);
        assert!((*ext_hi - z_deepest).abs() < 1e-9);
        assert!((radius - r_bottom).abs() < 1e-9);
    }

    #[test]
    fn feature_lowering_covers_every_variant_and_reports_invalid_geometry() {
        let ring = ExactRing::from_polygon(&rectangle(0.0, 0.0, 4.0, 4.0).points);
        let features = vec![
            BodyOp::SubtractCylinder {
                id: "round".into(),
                at: Vec2 { x: 1.0, y: 1.0 },
                radius: 1.0,
                z_min: 0.0,
                z_max: 1.0,
                semantic: Some(FeatureSemantic::Counterbore),
            },
            BodyOp::SubtractCone {
                id: "cone".into(),
                at: Vec2 { x: 2.0, y: 2.0 },
                r_bottom: 2.0,
                r_top: 1.0,
                z_min: 0.0,
                z_max: 1.0,
                semantic: Some(FeatureSemantic::Countersink),
            },
            BodyOp::SubtractCone {
                id: "straight".into(),
                at: Vec2 { x: 3.0, y: 3.0 },
                r_bottom: 1.0,
                r_top: 1.0,
                z_min: 0.0,
                z_max: 1.0,
                semantic: None,
            },
            BodyOp::UnionPrism {
                id: "rib".into(),
                ring: ExactRing::from_polygon(&rectangle(10.0, 10.0, 14.0, 14.0).points),
                z_min: 0.0,
                z_max: 1.0,
                allow_exterior: false,
                semantic: None,
            },
            BodyOp::SubtractPrism {
                id: "pocket".into(),
                ring,
                z_min: 0.0,
                z_max: 1.0,
                semantic: Some(FeatureSemantic::MagnetPocket),
            },
            BodyOp::SubtractCylinder {
                id: "broken".into(),
                at: Vec2 { x: 4.0, y: 4.0 },
                radius: -0.5,
                z_min: 0.0,
                z_max: 1.0,
                semantic: None,
            },
        ];
        let mut diagnostics = Vec::new();
        let mut ops = Vec::new();
        lower_features_to_ops(0.0, 0.0, &features, &mut diagnostics, &mut ops);
        assert!(matches!(
            find_op(&ops, "round"),
            BodyOp::SubtractCylinder {
                semantic: Some(FeatureSemantic::Counterbore),
                ..
            }
        ));
        assert!(matches!(
            find_op(&ops, "cone"),
            BodyOp::SubtractCone {
                semantic: Some(FeatureSemantic::Countersink),
                ..
            }
        ));
        assert!(
            matches!(find_op(&ops, "straight"), BodyOp::SubtractCylinder { .. }),
            "equal-diameter cone lowers to a cylinder"
        );
        assert!(matches!(
            find_op(&ops, "rib"),
            BodyOp::UnionPrism {
                allow_exterior: false,
                ..
            }
        ));
        assert!(matches!(
            find_op(&ops, "pocket"),
            BodyOp::SubtractPrism {
                semantic: Some(FeatureSemantic::MagnetPocket),
                ..
            }
        ));
        // Supports lower before seats so a later support cannot fill a bore.
        let rib_pos = ops.iter().position(|op| op.id() == "rib").unwrap();
        let round_pos = ops.iter().position(|op| op.id() == "round").unwrap();
        assert!(rib_pos < round_pos);
        assert!(!ops.iter().any(|op| op.id() == "broken"));
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].id, "mechanical:joint-geometry");
        assert_eq!(diagnostics[0].severity, Severity::Error);
    }

    #[test]
    fn integrated_lid_plate_hangs_closure_boss_from_roof_and_drills_full_stock() {
        let cfg = config();
        let mut lid_plate = ops_lid("plate", -4.6, 1.5, 8.1, 5.0);
        lid_plate.body.role = BodyRole::Plate;
        let bodies = vec![lid_plate];
        let mut joint = base_joint(JointKind::ClosureScrew, "closure-1", "plate", vec![]);
        joint.z_from = -7.6;
        joint.z_to = -3.6;
        let compiled = compile_joints(&[joint], &bodies, &cfg);
        let ops = &compiled.ops_by_body["plate"];
        let (radius, z_min, z_max) = cylinder_span(find_op(ops, "boss:closure-1"));
        assert!((radius - 3.0).abs() < 1e-9);
        assert!((z_min - -0.5).abs() < 1e-9);
        assert!((z_max - 3.5).abs() < 1e-9);
        let (radius, z_min, z_max) = cylinder_span(find_op(ops, "hole:closure-1"));
        assert!((radius - 1.1).abs() < 1e-9);
        assert!((z_min - -4.6).abs() < 1e-9);
        assert!((z_max - 5.0).abs() < 1e-9);
    }
}
