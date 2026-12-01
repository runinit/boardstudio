//! Wire/RPC protocol structs for worker requests, replies, and job payloads.
use super::*;


#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoardContours {
    #[serde(rename = "boardId")]
    pub board_id: String,
    pub contours: Vec<Contour>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoardReadiness {
    #[serde(rename = "boardId")]
    pub board_id: String,
    pub outline: bool,
    pub pcb: bool,
    #[serde(rename = "case")]
    pub case_ready: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneDelta {
    #[serde(
        rename = "moduleScenes",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub module_scenes: Vec<ResolvedModule>,
    pub revision: u64,
    #[serde(rename = "transactionId")]
    pub transaction_id: String,
    #[serde(rename = "changedIds")]
    pub changed_ids: Vec<String>,
    pub transforms: Vec<Transform>,
    #[serde(rename = "matrixScenes")]
    pub matrix_scenes: Vec<MatrixScene>,
    pub contours: Vec<Contour>,
    #[serde(rename = "boardContours")]
    pub board_contours: Vec<BoardContours>,
    #[serde(rename = "boardReadiness")]
    pub board_readiness: Vec<BoardReadiness>,
    #[serde(
        rename = "boardOutlineScenes",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub board_outline_scenes: Vec<BoardOutlineScene>,
    #[serde(
        rename = "findingMarkers",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub finding_markers: Vec<FindingMarker>,
    pub findings: Vec<Finding>,
    pub readiness: Readiness,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MatrixScene {
    #[serde(rename = "matrixId")]
    pub matrix_id: String,
    pub cells: Vec<MatrixSceneCell>,
    pub columns: Vec<MatrixColumnBasis>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub companions: Vec<MatrixCompanionPlacement>,
}

/// How Core places a generated companion relative to its matrix key. The mode is
/// derived from the same rules the placement solver uses, so presentation never
/// re-derives precedence. `Constrained` names the explicit constraint that wins.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MatrixCompanionMode {
    Follows,
    Authored,
    Constrained {
        #[serde(rename = "constraintId")]
        constraint_id: String,
        #[serde(rename = "sourcePartId")]
        source_part_id: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MatrixCompanionPlacement {
    #[serde(rename = "partId")]
    pub part_id: String,
    #[serde(rename = "keyId")]
    pub key_id: String,
    pub mode: MatrixCompanionMode,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MatrixSceneCell {
    pub row: u32,
    pub column: u32,
    pub enabled: bool,
    #[serde(rename = "memberId", skip_serializing_if = "Option::is_none")]
    pub member_id: Option<String>,
    pub pose: Pose2,
    #[serde(rename = "shiftFrame")]
    pub shift_frame: crate::matrix::kernel::ComposedFrame,
    #[serde(rename = "offsetFrame")]
    pub offset_frame: crate::matrix::kernel::ComposedFrame,
    /// Carried row/key contributions from the layout kernel, in stored axes.
    /// Relations reads these instead of recomputing layout maths.
    #[serde(
        rename = "rowShift",
        default,
        skip_serializing_if = "crate::model::components::is_zero_vec2"
    )]
    pub row_shift: Vec2,
    #[serde(
        rename = "keyShift",
        default,
        skip_serializing_if = "crate::model::components::is_zero_vec2"
    )]
    pub key_shift: Vec2,
    #[serde(
        rename = "rowBend",
        default,
        skip_serializing_if = "crate::model::components::is_zero_f64"
    )]
    pub row_bend: f64,
    #[serde(
        rename = "keyBend",
        default,
        skip_serializing_if = "crate::model::components::is_zero_f64"
    )]
    pub key_bend: f64,
    /// Accumulated carried translation in unreflected matrix axes: each shift
    /// transported through the running carried heading, not a raw sum.
    #[serde(
        rename = "cumulativeShift",
        default,
        skip_serializing_if = "crate::model::components::is_zero_vec2"
    )]
    pub cumulative_shift: Vec2,
    /// Accumulated carried row/key bend in degrees; excludes Splay, Column
    /// rotation, Key rotation and matrix/anchor rotation.
    #[serde(
        rename = "cumulativeBend",
        default,
        skip_serializing_if = "crate::model::components::is_zero_f64"
    )]
    pub cumulative_bend: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MatrixColumnBasis {
    pub column: u32,
    pub base: Vec2,
    pub rotation: f64,
    #[serde(rename = "relativeOrigin")]
    pub relative_origin: Vec2,
    #[serde(rename = "spreadAxis", skip_serializing_if = "Option::is_none")]
    pub spread_axis: Option<Vec2>,
    #[serde(rename = "splayOrigin")]
    pub splay_origin: Vec2,
    #[serde(rename = "splayAngle")]
    pub splay_angle: f64,
    #[serde(rename = "customOrigin")]
    pub custom_origin: bool,
    #[serde(rename = "axisX")]
    pub axis_x: Vec2,
    #[serde(rename = "axisY")]
    pub axis_y: Vec2,
    /// World direction this column's keys move per +1 mm of its column stagger.
    #[serde(rename = "staggerAxis")]
    pub stagger_axis: Vec2,
}
#[cfg(feature = "wire-json")]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum CoreRequest {
    #[serde(rename = "resolve-modules")]
    ResolveModules {
        id: String,
        document: ProjectDoc,
        #[serde(rename = "boardId")]
        board_id: String,
        #[serde(
            default,
            rename = "previewTopZ",
            skip_serializing_if = "Option::is_none"
        )]
        preview_top_z: Option<f64>,
    },
    #[serde(rename = "resolve-keycaps")]
    ResolveKeycaps {
        id: String,
        document: ProjectDoc,
        #[serde(rename = "boardId")]
        board_id: String,
        #[serde(default)]
        cases: Option<PreparedCaseAssemblyIR>,
    },
    #[serde(rename = "generate-firmware")]
    GenerateFirmware {
        id: String,
        request: crate::firmware::FirmwareRequest,
    },
    #[serde(rename = "resolve-electrical")]
    ResolveElectrical {
        id: String,
        request: crate::electrical::ElectricalPlanRequest,
    },
    #[serde(rename = "apply-electrical")]
    ApplyElectrical {
        id: String,
        #[serde(rename = "baseRevision")]
        base_revision: u64,
        plan: crate::electrical::ElectricalPlan,
        #[serde(default)]
        draft: bool,
    },
    #[serde(rename = "review-electrical-remap")]
    ReviewElectricalRemap {
        id: String,
        #[serde(rename = "baseRevision")]
        base_revision: u64,
        #[serde(rename = "boardId")]
        board_id: String,
        #[serde(rename = "expectedFingerprint")]
        expected_fingerprint: String,
    },
    #[serde(rename = "protect-electrical-handoff")]
    ProtectElectricalHandoff {
        id: String,
        #[serde(rename = "baseRevision")]
        base_revision: u64,
        #[serde(rename = "boardId")]
        board_id: String,
        plan: crate::electrical::ElectricalPlan,
    },
    #[serde(rename = "mechanical-profile")]
    MechanicalProfile {
        id: String,
        #[serde(rename = "definitionId")]
        definition_id: String,
        source: MechanicalBuiltinProfile,
        #[serde(rename = "plateToPcb")]
        plate_to_pcb: f64,
    },
    #[serde(rename = "resolve-mechanical")]
    ResolveMechanical {
        id: String,
        document: ProjectDoc,
        contours: Vec<Contour>,
    },
    Open {
        id: String,
        document: ProjectDoc,
    },
    Edit {
        id: String,
        command: EditCommand,
    },
    Undo {
        id: String,
    },
    Redo {
        id: String,
    },
    Snapshot {
        id: String,
    },
    #[serde(rename = "project-matrices")]
    ProjectMatrices {
        id: String,
        #[serde(rename = "baseRevision")]
        base_revision: u64,
        matrices: Vec<Matrix>,
    },
    #[serde(rename = "prepare-case")]
    PrepareCase {
        id: String,
        ir: CaseAssemblyIR,
    },
}
#[cfg(feature = "wire-json")]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum CoreReply {
    #[serde(rename = "modules-resolved")]
    ModulesResolved {
        id: String,
        result: ModuleResolution,
    },
    #[serde(rename = "keycaps-resolved")]
    KeycapsResolved {
        id: String,
        result: KeycapResolution,
    },
    #[serde(rename = "firmware-generated")]
    FirmwareGenerated {
        id: String,
        package: crate::firmware::FirmwarePackage,
    },
    #[serde(rename = "electrical-resolved")]
    ElectricalResolved {
        id: String,
        plan: crate::electrical::ElectricalPlan,
    },
    #[serde(rename = "mechanical-profile")]
    MechanicalProfile {
        id: String,
        profile: MechanicalPartProfile,
    },
    #[serde(rename = "mechanical-resolved")]
    MechanicalResolved {
        id: String,
        assembly: MechanicalAssembly,
    },
    Preview {
        id: String,
        scene: SceneDelta,
    },
    Scene {
        id: String,
        scene: SceneDelta,
        document: Box<ProjectDoc>,
    },
    #[serde(rename = "matrix-projections")]
    MatrixProjections {
        id: String,
        revision: u64,
        #[serde(rename = "matrixScenes")]
        matrix_scenes: Vec<MatrixScene>,
    },
    Error {
        id: String,
        message: String,
        revision: u64,
    },
    #[serde(rename = "case-prepared")]
    CasePrepared {
        id: String,
        ir: PreparedCaseAssemblyIR,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutlineExportFormat {
    Svg,
    Dxf,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalTrace {
    pub id: String,
    pub start: Vec2,
    pub end: Vec2,
    pub width: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pad_id: Option<String>,
    pub layer: Side,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalVia {
    pub id: String,
    pub at: Vec2,
    pub size: f64,
    pub drill: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pad_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FootprintGeometry {
    pub side: Side,
    pub courtyard: Vec<Vec2>,
    pub pads: Vec<Pad>,
    pub traces: Vec<LocalTrace>,
    pub vias: Vec<LocalVia>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ArtifactDiagnosticKind {
    Approximation,
    UnavailableModel,
    ExportUnsupported,
    ParseError,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactDiagnostic {
    pub kind: ArtifactDiagnosticKind,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_start: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_end: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompiledFootprint {
    pub definition: PartDefinition,
    pub geometry: FootprintGeometry,
    pub diagnostics: Vec<ArtifactDiagnostic>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_svg: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "wire-json", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "wire-json", serde(rename_all = "camelCase"))]
pub struct FootprintCompileJob {
    pub id: String,
    pub definition: PartDefinition,
    pub side: Side,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "wire-json", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "wire-json", serde(rename_all = "kebab-case"))]
pub enum ArtifactErrorCode {
    ParseError,
    Validation,
    Unsupported,
    StaleResult,
    MismatchedResults,
    NotFound,
    Internal,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "wire-json", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "wire-json", serde(rename_all = "camelCase"))]
pub struct ArtifactError {
    pub code: ArtifactErrorCode,
    pub message: String,
    pub diagnostics: Vec<ArtifactDiagnostic>,
}

impl ArtifactError {
    pub fn new(code: ArtifactErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            diagnostics: Vec::new(),
        }
    }

    pub fn format_with_diagnostics(&self) -> String {
        let mut message = self.message.clone();
        for diagnostic in &self.diagnostics {
            message.push(' ');
            message.push_str(&diagnostic.message);
        }
        message
    }
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "wire-json", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "wire-json", serde(rename_all = "camelCase"))]
pub struct FootprintPatch {
    #[cfg_attr(
        feature = "wire-json",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub footprint_name: Option<String>,
    #[cfg_attr(feature = "wire-json", serde(skip_serializing_if = "Option::is_none"))]
    pub reference: Option<String>,
    #[cfg_attr(feature = "wire-json", serde(skip_serializing_if = "Option::is_none"))]
    pub value: Option<String>,
    #[cfg_attr(feature = "wire-json", serde(skip_serializing_if = "Option::is_none"))]
    pub placement: Option<Pose2>,
    pub side: Side,
    pub pad_nets: BTreeMap<String, (u32, String)>,
    pub uuid_scope: String,
    #[cfg_attr(feature = "wire-json", serde(default))]
    pub model_forms: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrepareExportRequest {
    pub snapshot_token: String,
    pub expected_revision: u64,
    pub document: ProjectDoc,
    pub target: ExportTarget,
    pub contours: Vec<Contour>,
    pub model_paths: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
#[serde(rename_all_fields = "camelCase")]
pub enum ExportTarget {
    Board { board_id: String },
    StandaloneFootprints { definition_ids: Vec<String> },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderJob {
    pub job_id: String,
    pub definition: PartDefinition,
    pub part: Part,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReservedNet {
    pub name: String,
    pub index: u32,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "wire-json", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "wire-json", serde(rename_all = "camelCase"))]
pub struct ExportPlan {
    pub snapshot_token: String,
    pub fingerprint: String,
    pub revision: u64,
    pub target: ExportTarget,
    pub jobs: Vec<RenderJob>,
    pub reserved_nets: Vec<ReservedNet>,
    pub next_net_index: u32,
    pub contours: Vec<Contour>,
    pub captured_document: ProjectDoc,
    pub model_paths: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "wire-json", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "wire-json", serde(rename_all = "camelCase"))]
pub struct RenderedJob {
    pub snapshot_token: String,
    pub revision: u64,
    pub job_id: String,
    pub source: String,
    pub nets: Vec<ReservedNet>,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "wire-json", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "wire-json", serde(rename_all = "camelCase"))]
pub struct FinishExportRequest {
    pub plan: ExportPlan,
    pub results: Vec<RenderedJob>,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "wire-json", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "wire-json", serde(rename_all = "camelCase"))]
pub struct ArtifactFile {
    pub filename: String,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "wire-json", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "wire-json", serde(rename_all = "camelCase"))]
pub struct ExportArtifact {
    pub snapshot_token: String,
    pub revision: u64,
    pub files: Vec<ArtifactFile>,
    #[cfg_attr(
        feature = "wire-json",
        serde(default, skip_serializing_if = "Vec::is_empty")
    )]
    pub skipped_utilities: Vec<String>,
    #[cfg_attr(
        feature = "wire-json",
        serde(default, skip_serializing_if = "Vec::is_empty")
    )]
    pub diagnostics: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlineExportRequest {
    pub filename: String,
    pub board: Board,
    pub contours: Vec<Contour>,
    pub format: OutlineExportFormat,
}

#[cfg(feature = "wire-json")]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum ArtifactRequest {
    ReadBoardSource {
        id: String,
        source: String,
        placement: Pose2,
        flipped: bool,
    },
    ImportModuleBoard {
        id: String,
        #[serde(rename = "definitionId")]
        definition_id: String,
        name: String,
        source: String,
        provenance: HardwareSource,
        family: String,
        variant: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repair: Option<ModuleCircuitRepair>,
    },
    ExportMechanicalPlate {
        id: String,
        document: ProjectDoc,
        contours: Vec<Contour>,
    },
    ExtractMechanical {
        id: String,
        source: String,
        mappings: Vec<MechanicalPurposeMapping>,
        max_deviation_mm: f64,
    },
    PreviewBoard {
        id: String,
        source: String,
        revision: u64,
    },
    CompileFootprints {
        id: String,
        jobs: Vec<FootprintCompileJob>,
    },
    ImportFootprint {
        id: String,
        definition_id: String,
        source: String,
    },
    /// Plan, render and assemble the PCB preview of one board.
    PreviewPcb {
        id: String,
        request: PrepareExportRequest,
    },
    /// Plan, render and assemble KiCad files for a board or standalone footprints.
    ExportPcb {
        id: String,
        request: PrepareExportRequest,
    },
    ExportOutline {
        id: String,
        request: OutlineExportRequest,
    },
}

#[cfg(feature = "wire-json")]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum ArtifactReply {
    ReadBoardSource {
        id: String,
        result: ModuleBoard,
    },
    ImportModuleBoard {
        id: String,
        result: Box<ModuleDefinition>,
    },
    ExportMechanicalPlate {
        id: String,
        result: ExportArtifact,
    },
    ExtractMechanical {
        id: String,
        result: MechanicalExtraction,
    },
    PreviewBoard {
        id: String,
        result: PcbPreview,
    },
    CompileFootprints {
        id: String,
        result: Vec<CompiledFootprint>,
    },
    ImportFootprint {
        id: String,
        result: Box<CompiledFootprint>,
    },
    ExportPcb {
        id: String,
        result: ExportArtifact,
    },
    ExportOutline {
        id: String,
        result: ArtifactFile,
    },
    Error {
        id: String,
        error: ArtifactError,
    },
}
