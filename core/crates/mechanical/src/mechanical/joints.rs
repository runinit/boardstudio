//! Unified typed fastener/joint specification and compiler.
use crate::model::*;
use std::collections::BTreeMap;

#[allow(dead_code)]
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
    SidePanelFastener,
}

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq)]
pub(super) struct JointSpec {
    pub(super) id: String,
    pub(super) kind: JointKind,
    pub(super) at: Vec2,
    pub(super) axis: Vec3,
    pub(super) z_from: f64,
    pub(super) z_to: f64,
    pub(super) hole_diameter: f64,
    pub(super) boss_diameter: Option<f64>,
    pub(super) receiver_body_id: String,
    pub(super) pass_through_body_ids: Vec<String>,
    pub(super) needs_pcb_hole: bool,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct CompiledJoints {
    pub(super) mounts_by_body: BTreeMap<String, Vec<Mount>>,
    pub(super) features_by_body: BTreeMap<String, Vec<CaseFeature>>,
    pub(super) semantics_by_body: BTreeMap<String, BTreeMap<String, FeatureSemantic>>,
    pub(super) pcb_requirements: Vec<PcbMountRequirement>,
    pub(super) hardware: Vec<MechanicalHardwareSpecification>,
}
