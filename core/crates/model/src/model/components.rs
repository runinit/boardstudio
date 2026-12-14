pub use boardstudio_contracts::Vec3;

#[path = "components/archive.rs"]
mod archive;
#[path = "components/board.rs"]
mod board;
#[path = "components/constraints.rs"]
mod constraints;
#[path = "components/helpers.rs"]
mod helpers;
#[path = "components/matrix.rs"]
mod matrix;
#[path = "components/outline.rs"]
mod outline;
#[path = "components/parts.rs"]
mod parts;

pub use archive::{
    ArchiveAssetBuffer, ArchiveEntry, ArchiveReply, ArchiveRequest, MAX_PROJECT_ARCHIVE_BYTES,
};
pub use board::{
    Asset, Board, CopperTrace, CopperVia, Layout, LayoutLinkPair, LayoutMirrorLink, Net, Pin,
    Script,
};
pub use constraints::{Constraint, ConstraintEndpoint, ConstraintRelation, MirrorAxis, OffsetAxes};
pub(crate) use helpers::{default_true, is_false, is_true, is_zero_f64, is_zero_vec2};
pub use matrix::{
    AggregateAnchor, AggregateMethod, AnchorPart, ColumnLayout, DiodeDirection, EdgeAnchor, Follow,
    Matrix, MatrixAnchor, MatrixAssembly, MatrixCell, Mirror, PartAnchor, PartAnchorValueChange,
    RowLayout,
};
pub use outline::{
    BoardOutline, BoardOutlineScene, CaseOutlineProjection, CasePcbFeatures, CornerStyle,
    FindingMarker, Operation, OutlineBridge, OutlineCleanupStyle, OutlineConnection,
    OutlineControlPoint, OutlineFeature, OutlineGap, OutlineGapJoin, OutlineOwnership,
    OutlineProvenance, OutlineRepairSettings, OutlineSettings, OutlineSnapshot, OutlineVersion,
    PartOutline, ProtectedOutlineGap,
};
pub use parts::{
    EnvelopeOrigin, EnvelopeSource, KicadSource, Material, MatrixTerminals, Pad, PadShape, Part,
    PartDefinition, PartGenerator, PartKind, PartModel, SocketConstruction, SocketContactGroup,
    SocketLayout, SocketRequirement,
};
