pub use crate::courtyard::{CourtyardSource, ResolvedCourtyard};
pub use crate::hardware::{HardwareGate, HardwareOutput, HardwareProfile, HardwareSource, VikRole};
pub use crate::inputs::{EncoderDriver, InputProfile, PressContacts, PressScanMode, RotaryProfile};
pub use crate::keymap::{
    EncoderBinding, EncoderDirection, KeyBinding, KeymapChange, KeymapConfiguration, KeymapLayer,
    KeymapMacro, MacroChange, MacroStep,
};
pub use crate::modules::{
    EmbeddedCircuit, ModuleAttachment, ModuleBoard, ModuleCircuit, ModuleCircuitRepair,
    ModuleConnection, ModuleConstituent, ModuleDefinition, ModuleElectrical, ModuleInterface,
    ModuleModelCandidate, ModuleModelPlacement, ModuleProtocol, ModuleResolution, ModuleSupport,
    ModuleSupportGeometry, ModuleVolume, MountedModule, ResolvedModule, ResolvedModuleFootprint,
    ResolvedModulePad, VikSignal,
};
pub use boardstudio_contracts::keycap_roof;
pub use boardstudio_contracts::{
    AffineTransformError, CadStepImportOptions, MAX_COORDINATE_MM, is_sha256_hex,
    validate_affine_row_transform,
};
pub use boardstudio_contracts::{
    BodyOp, BodyRole, CaseAssemblyIR, CaseBody, CaseFeature, CaseIR, CaseKind, CaseOpening,
    CasePcbCircularSupport, CasePcbDrill, CasePcbSlot, CasePcbSource, CasePcbSourceContour,
    CasePcbSourcePrimitive, Contour, ExactRing, ExplosionGroup, FeatureSemantic, Gasket,
    GasketContactZone, Mount, MountKind, MountingTabInterface, PartStackSpec, PortInterface, Pose3,
    PreparedCaseAssemblyIR, PreparedCaseIR, PreparedCaseRegion, PreparedGasketRegion, RecessSpec,
    RingSegment, SocketKind, TabKeepoutPolicy, TopInterface, TopInterfaceFace,
};
pub use boardstudio_contracts::{
    KeycapBoardSettings, KeycapConfiguration, KeycapKeySettings, KeycapMatrixSettings, KeycapMount,
    KeycapProfile, KeycapSpec, Pose2, Side, Vec2,
};
pub use boardstudio_contracts::{MechanicalDrillShape, MechanicalShape};
pub use boardstudio_contracts::{polygon_contains, polygon_signed_area};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[path = "model/battery_presets.rs"]
mod battery_presets;
#[path = "model/components.rs"]
mod components;
#[path = "model/document.rs"]
mod document;
#[path = "model/enclosure.rs"]
mod enclosure;
#[path = "model/export.rs"]
mod export;
#[path = "model/mechanical.rs"]
mod mechanical;
#[path = "model/protocol.rs"]
mod protocol;

pub use self::battery_presets::*;
pub use self::components::*;
pub use self::document::*;
pub use self::enclosure::*;
pub use self::export::*;
pub use self::mechanical::*;
pub use self::protocol::*;
