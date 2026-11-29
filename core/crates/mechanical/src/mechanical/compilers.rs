//! Pure Enclosure Architecture Compiler trait and stage contract.
use super::datums::EnclosureDatums;
use super::joints::JointSpec;
use super::keepouts::KeepoutMap;
use super::ports::AutoPort;
use crate::model::*;

#[allow(dead_code)]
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
}

#[allow(dead_code)]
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
}

#[allow(dead_code)]
pub(super) trait ArchitectureCompiler {
    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure;
}
