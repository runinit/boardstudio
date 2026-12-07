//! Mechanical inputs resolution bound to the full enclosure resolver for pair-linked
//! gasket supports and magnetic rails.
pub use boardstudio_core_mechanical_base::mechanical::inputs::{
    MechanicalInputs, ResolveGasketSupports, ResolveMagneticRails, apply_mechanical_defaults,
    author_resolved_gasket_assembly_with, author_resolved_magnetic_rails_with,
    battery_omitted_finding, case_contours, destination_contours, effective_document,
    effective_document_with_contours, effective_inputs_inner as effective_inputs_base,
    fallback_case_contours, fallback_contour_finding, fit_battery, manual_battery, mirror_contours,
    mirror_document_parts, mirror_parts, pair_findings, resolved_pair_gasket_supports_with,
    resolved_pair_magnetic_rails_with, wants_wireless_battery,
};
#[doc(hidden)]
pub use boardstudio_core_mechanical_base::mechanical::inputs::{
    author_gasket_resolves, reset_author_gasket_resolves,
};
use boardstudio_model::mechanical::change::MechanicalTarget;
use boardstudio_model::model::{
    BoardContours, Contour, MechanicalConfiguration, MechanicalGasketSupport, ProjectDoc,
    ResolvedMagneticRail,
};

fn resolve_gasket_supports(
    document: &ProjectDoc,
    contours: &[Contour],
) -> Vec<MechanicalGasketSupport> {
    crate::resolve::resolve(document, contours).gasket_supports
}

fn resolve_magnetic_rails(
    document: &ProjectDoc,
    contours: &[Contour],
) -> Vec<ResolvedMagneticRail> {
    crate::resolve::resolve(document, contours).magnetic_rails
}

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
    let support_resolver: ResolveGasketSupports<'_> = &resolve_gasket_supports;
    let rail_resolver: ResolveMagneticRails<'_> = &resolve_magnetic_rails;
    effective_inputs_base(
        document,
        board_contours,
        target,
        resolve_generated.then_some((support_resolver, rail_resolver)),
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
        &resolve_gasket_supports,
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
        &resolve_magnetic_rails,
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
        &resolve_gasket_supports,
    )
}

/// Resolve all magnetic rails once in the author's accepted coordinate frame.
pub fn author_resolved_magnetic_rails(
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    author_id: &str,
) -> Result<Vec<ResolvedMagneticRail>, String> {
    author_resolved_magnetic_rails_with(
        document,
        board_contours,
        author_id,
        &resolve_magnetic_rails,
    )
}
