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

const HEAD_HEIGHT_MM: f64 = 1.5;
const HEAD_DIAMETER_FACTOR: f64 = 1.8;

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

fn closure_insert_preset_for_hole(
    hole_diameter: f64,
) -> &'static super::rules::ClosureInsertPreset {
    let index = if hole_diameter <= 2.4 {
        0
    } else if hole_diameter <= 2.8 {
        2
    } else {
        5
    };
    &super::rules::CLOSURE_INSERT_PRESETS[index]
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
    fn socket_head(
        preset: &super::rules::ClosureInsertPreset,
        hole_diameter: f64,
        pilot_diameter: f64,
        seat_depth: f64,
        screw_length: f64,
    ) -> Self {
        let thread = format!("M{} × {}", preset.thread_diameter, preset.pitch);
        Self {
            designation: format!("{thread} socket head screw"),
            thread,
            thread_diameter: preset.thread_diameter,
            pilot_diameter,
            seat_depth,
            head_diameter: hole_diameter * HEAD_DIAMETER_FACTOR,
            head_height: HEAD_HEIGHT_MM,
            head_profile: ScrewHeadProfile::Flat,
            screw_length,
            seat_lead: None,
            seat_entry_z: None,
            seat_semantic: None,
            insert_length: None,
            hardware_notes: None,
        }
    }

    fn default_for_hole(hole_diameter: f64, span: f64, semantic: Option<FeatureSemantic>) -> Self {
        let preset = closure_insert_preset_for_hole(hole_diameter);
        Self::socket_head(
            preset,
            hole_diameter,
            pilot_diameter(hole_diameter, preset.thread_diameter, semantic),
            span.clamp(0.5, 3.5),
            (span + 2.0).ceil().max(4.0),
        )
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

    let preset = closure_insert_preset_for_hole(hole_diameter);
    let heat_set = seat_depth >= INSERT_SEAT_DEPTH
        && super::rules::body_insert_installation(config, body_id)
            == Some(InsertInstallation::HeatSet);
    let (semantic, pilot_diameter) = if heat_set {
        (FeatureSemantic::HeatSetInsert, preset.insert_diameter)
    } else {
        (FeatureSemantic::TappedHole, preset.thread_diameter * 0.85)
    };
    (
        semantic,
        JointHardwareSpec::socket_head(
            preset,
            hole_diameter,
            pilot_diameter,
            seat_depth,
            (pass_thickness + seat_depth - 0.5).floor(),
        ),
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

/// Per-body mounts and staged seat ops accumulated during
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
    super::rules::body_insert_installation(config, body_id).map(|inst| match inst {
        InsertInstallation::HeatSet => FeatureSemantic::HeatSetInsert,
        InsertInstallation::Tapped => FeatureSemantic::TappedHole,
    })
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
    let preset = closure_insert_preset_for_hole(hole_diameter);
    pilot_diameter(
        hole_diameter,
        preset.thread_diameter,
        seat_semantic_for_body(config, "bottom"),
    )
}

/// Driver bit radius for a bottom-up closure screw: the bit (~half the thread
/// diameter, conservative for hex bits) plus 1.0 mm of tilt/wobble/tool-wall
/// allowance inside a descending overlap shroud.
pub fn bottom_driver_radius(thread_diameter: f64) -> f64 {
    thread_diameter * 0.5 + 1.0
}

/// Verify a bottom-up closure screw's driver clears the descending overlap
/// skirt: the screw center must sit inside the shroud inner ring with at least
/// driver radius + clearance to spare. Returns the spare margin on success.
pub fn check_bottom_driver_clearance(
    joint_id: &str,
    at: Vec2,
    shroud_inner_ring: &[Vec2],
    thread_diameter: f64,
    clearance: f64,
) -> Result<f64, String> {
    if shroud_inner_ring.len() < 3 {
        return Err(format!(
            "Closure {joint_id} cannot verify driver clearance against a degenerate shroud ring."
        ));
    }
    if !boardstudio_contracts::polygon_contains(shroud_inner_ring, at) {
        return Err(format!(
            "Closure {joint_id} lies outside the overlap skirt inner wall; move it inboard of the sliding gap."
        ));
    }
    let required = bottom_driver_radius(thread_diameter) + clearance;
    let distance = crate::geometry2d::point_ring_distance(at, shroud_inner_ring);
    if distance < required {
        return Err(format!(
            "Closure {joint_id} leaves {distance:.2} mm to the overlap skirt inner wall but the bottom-entry driver needs {required:.2} mm; move the closure inboard, slim the hardware, or add radial clearance."
        ));
    }
    Ok(distance - required)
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

fn emit_entry_head_seat(
    per_body: &mut BTreeMap<String, BodyJoints>,
    bodies_by_id: &BTreeMap<&str, &CaseIR>,
    joint: &JointSpec,
    hw: &JointHardwareSpec,
    is_hardware_closure: bool,
) {
    let upward = joint.axis.z >= 0.0;
    if !(emits_counterbore(joint.kind) || is_hardware_closure) {
        return;
    }
    let Some(entry_id) = joint.pass_through_body_ids.first() else {
        return;
    };
    let Some(entry_body) = bodies_by_id.get(entry_id.as_str()).copied() else {
        return;
    };
    if !(is_hardware_closure || entry_body.body.thickness >= 2.0) {
        return;
    }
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

fn emit_joint_hardware_bom(
    compiled: &mut CompiledJoints,
    joint: &JointSpec,
    hw: JointHardwareSpec,
    semantic: Option<FeatureSemantic>,
    is_hardware_closure: bool,
) {
    if joint.hardware.is_none() || joint.receiver_body_id.is_empty() {
        return;
    }
    let notes = hw.hardware_notes;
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
            emit_entry_head_seat(
                &mut per_body,
                &bodies_by_id,
                joint,
                &hw,
                is_hardware_closure,
            );
            emit_joint_hardware_bom(&mut compiled, joint, hw, semantic, is_hardware_closure);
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
                compiled.diagnostics.push(super::types::case_finding(
                    "mechanical:blind-receiver",
                    Severity::Warning,
                    format!(
                        "Joint '{}' seat depth reduced from {requested:.2} mm to \
                         {:.2} mm to preserve {MIN_BLIND_ROOF_MM:.2} mm of solid \
                         blind roof.",
                        joint.id, bore.seat_depth
                    ),
                    vec![joint.receiver_body_id.clone(), joint.id.clone()],
                ));
            }
            Some((bore.seat_z, bore.seat_depth))
        }
        Some(Err(message)) => {
            compiled.diagnostics.push(super::types::case_finding(
                "mechanical:blind-receiver",
                Severity::Error,
                message,
                vec![joint.receiver_body_id.clone(), joint.id.clone()],
            ));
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
        Self {
            is_lid: body.is_lid_shell(),
            base: body.z.unwrap_or(0.0),
            thickness: body.thickness,
            wall_height: body.wall_height_from_ops(),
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
    let Some((z_min, mut z_max)) = body.body.extrude_z_span() else {
        return scalar;
    };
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

/// Lower one body's mounts and staged seat ops to final [`BodyOp`]s.
///
/// Mounts become `boss:` `UnionCylinder` unions plus `hole:` `SubtractCylinder`
/// through-drills spanning the body's stock; blind-receiver seats suppress
/// their mount drill. Staged seat ops are validated and extended to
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

/// Validate staged cylindrical/conical seat ops and extend them to the stock floor.
///
/// Invalid geometry reports a `mechanical:joint-geometry` error and skips that op
/// instead of silently dropping it. Equal-diameter cones lower to cylinders.
fn lower_features_to_ops(
    nominal_base: f64,
    stock_lo: f64,
    features: &[BodyOp],
    diagnostics: &mut Vec<Finding>,
    ops: &mut Vec<BodyOp>,
) {
    for staged in features {
        let id = staged.id().to_string();
        let invalid = |what: &str| {
            super::types::case_finding(
                "mechanical:joint-geometry",
                Severity::Error,
                format!("Joint feature '{id}' ({what}) has invalid geometry; it was skipped."),
                vec![id.clone()],
            )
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
                if !valid_span(*z_min, *z_max) || !radius.is_finite() || *radius <= 0.0 {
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
                if !valid_span(*z_min, *z_max)
                    || !r_bottom.is_finite()
                    || !r_top.is_finite()
                    || *r_bottom <= 0.0
                    || *r_top <= 0.0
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
                    if needs_stock_floor_extension(*z_min, nominal_base, stock_lo) {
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
            // Joint accumulation only stages cylindrical/conical seat ops.
            _ => {}
        }
    }
}

fn needs_stock_floor_extension(z_min: f64, nominal_base: f64, stock_lo: f64) -> bool {
    z_min <= nominal_base + 1e-6 && z_min > stock_lo + 1e-6
}

/// Extend a cut starting at the nominal base down to the stock floor on
/// pre-extended stock (a tilted shell extruded from `z_deepest - 1.0`);
/// otherwise return `z_min` unchanged.
fn extend_to_stock_floor(z_min: f64, nominal_base: f64, stock_lo: f64) -> f64 {
    if needs_stock_floor_extension(z_min, nominal_base, stock_lo) {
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
mod tests;
