//! Mechanical package availability from the accepted board and physical instance.

use boardstudio_application::{AcceptedSnapshot, Scope};
use boardstudio_model::{case_readiness::case_outline_available, model::Severity};
use boardstudio_web_host::cad_jobs::resolved_mechanical_cached;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MechanicalExportReadiness {
    Unavailable,
    Blocked,
    DfmBlocked,
    ReadyWithWarnings,
    Ready,
}

impl MechanicalExportReadiness {
    pub fn ready(self) -> bool {
        matches!(self, Self::Ready | Self::ReadyWithWarnings)
    }
}

pub fn mechanical_export_readiness(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
) -> MechanicalExportReadiness {
    use MechanicalExportReadiness::*;
    if !case_outline_available(&snapshot.document, &snapshot.scene, &scope.board_id) {
        return Unavailable;
    }
    let Ok((assembly, _)) = resolved_mechanical_cached(snapshot, scope) else {
        return Unavailable;
    };
    if assembly.diagnostics.iter().any(|finding| {
        finding.severity == Severity::Error && finding.id.starts_with("mechanical:dfm:")
    }) {
        DfmBlocked
    } else if assembly.generation_blocked
        || assembly.case.bodies.is_empty()
        || assembly
            .diagnostics
            .iter()
            .any(|finding| finding.severity == Severity::Error)
    {
        Blocked
    } else if assembly
        .diagnostics
        .iter()
        .any(|finding| finding.severity == Severity::Warning)
    {
        ReadyWithWarnings
    } else {
        Ready
    }
}
