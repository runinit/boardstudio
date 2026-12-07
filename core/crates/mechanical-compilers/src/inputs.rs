//! Mechanical inputs resolution bound to the full enclosure resolver for pair-linked
//! gasket supports and magnetic rails.
pub use boardstudio_core_mechanical_base::mechanical::inputs::{
    MechanicalInputs, ResolveAuthorAssembly, ResolvedPairGasketFeatures,
    SuppressedPairMagneticRail, apply_mechanical_defaults, author_resolved_assembly_with,
    author_resolved_gasket_assembly_with, battery_omitted_finding, case_contours,
    destination_contours, effective_document, effective_document_with_contours,
    effective_inputs_inner as effective_inputs_base, fallback_case_contours,
    fallback_contour_finding, fit_battery, manual_battery, mirror_contours, mirror_document_parts,
    mirror_parts, pair_findings, resolved_pair_gasket_features_with,
    resolved_pair_gasket_supports_with, resolved_pair_magnetic_rails_with, wants_wireless_battery,
};
#[doc(hidden)]
pub use boardstudio_core_mechanical_base::mechanical::inputs::{
    author_gasket_resolves, reset_author_gasket_resolves,
};
use boardstudio_model::mechanical::change::MechanicalTarget;
use boardstudio_model::model::{
    BoardContours, MechanicalAssembly, MechanicalConfiguration, MechanicalGasketSupport,
    ProjectDoc, ResolvedMagneticRail,
};

/// For a member of an explicit mechanical pair the visible mounts, closure mounts and
/// authored openings are derived from the pair's single authored values here, so a
/// linked feature is never stored as a second writable copy on the member.
/// `board_contours` is the accepted outline projection this read is based on.
pub fn effective_inputs(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
) -> Result<MechanicalInputs, String> {
    effective_inputs_inner(document, board_contours, target, true)
}

/// The settings read includes generated details. Assembly projection resolves them
/// during construction, which also keeps pair-linked gasket reads from recursing.
pub fn effective_inputs_inner(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    resolve_generated: bool,
) -> Result<MechanicalInputs, String> {
    let resolver: ResolveAuthorAssembly<'_> = &crate::resolve::resolve;
    effective_inputs_base(
        document,
        board_contours,
        target,
        resolve_generated.then_some(resolver),
    )
}

/// Pair-linked gasket supports and magnetic rails resolved once per author half and reflected here.
pub fn resolved_pair_gasket_features(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    configuration: &MechanicalConfiguration,
) -> Result<ResolvedPairGasketFeatures, String> {
    resolved_pair_gasket_features_with(
        document,
        board_contours,
        target,
        configuration,
        &crate::resolve::resolve,
    )
}

/// Pair-linked gasket supports resolved on their author's contours and reflected here.
pub fn resolved_pair_gasket_supports(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    configuration: &MechanicalConfiguration,
) -> Result<Vec<MechanicalGasketSupport>, String> {
    resolved_pair_gasket_supports_with(
        document,
        board_contours,
        target,
        configuration,
        &crate::resolve::resolve,
    )
}

/// Pair-linked magnetic rails resolved on their author's contours and reflected here.
pub fn resolved_pair_magnetic_rails(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    configuration: &MechanicalConfiguration,
) -> Result<Vec<ResolvedMagneticRail>, String> {
    resolved_pair_magnetic_rails_with(
        document,
        board_contours,
        target,
        configuration,
        &crate::resolve::resolve,
    )
}

/// Resolve the author half's full mechanical assembly once in its accepted coordinate frame.
pub fn author_resolved_assembly(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    author_id: &str,
) -> Result<Option<MechanicalAssembly>, String> {
    author_resolved_assembly_with(
        document,
        board_contours,
        author_id,
        &crate::resolve::resolve,
    )
}

/// Resolve all supports once in the author's accepted coordinate frame.
pub fn author_resolved_gasket_assembly(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    author_id: &str,
) -> Result<Vec<MechanicalGasketSupport>, String> {
    author_resolved_gasket_assembly_with(
        document,
        board_contours,
        author_id,
        &crate::resolve::resolve,
    )
}
