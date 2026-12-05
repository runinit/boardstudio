//! Mechanical package availability from the accepted board and physical instance.

use boardstudio_application::{AcceptedSnapshot, Scope};
use boardstudio_model::case_readiness::case_outline_available;
use boardstudio_web_runtime::captured_case::{
    resolved_mechanical_cached, try_resolved_mechanical_cached,
};
use boardstudio_web_runtime::runtime::{MechanicalPackageBlocker, MechanicalPackageScope};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MechanicalExportReadiness {
    Blocked(MechanicalPackageBlocker),
    ReadyWithWarnings,
    Ready,
}

impl MechanicalExportReadiness {
    pub fn ready(self) -> bool {
        matches!(self, Self::Ready | Self::ReadyWithWarnings)
    }

    pub fn reason(self, scope: MechanicalPackageScope) -> Option<&'static str> {
        use MechanicalPackageBlocker::*;
        match self {
            Self::Blocked(UnsavedPcbHoles) => {
                Some("Save automatic closure locations so mounting bosses receive PCB holes.")
            }
            Self::Blocked(NoParts) => Some(scope.missing_parts_message()),
            Self::Blocked(Assembly) => Some("Resolve the blocking mechanical findings in Case."),
            Self::Blocked(Dfm) => Some("Resolve the blocking Manufacturing DFM findings in Case."),
            Self::ReadyWithWarnings => Some("Review the Case findings included with the download."),
            Self::Ready => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MechanicalExportOptions {
    full: MechanicalExportReadiness,
    printed: MechanicalExportReadiness,
    cnc: MechanicalExportReadiness,
}

impl MechanicalExportOptions {
    pub fn readiness(self, scope: MechanicalPackageScope) -> MechanicalExportReadiness {
        match scope {
            MechanicalPackageScope::Full => self.full,
            MechanicalPackageScope::Jlc3dpStl => self.printed,
            MechanicalPackageScope::JlcCncStep => self.cnc,
        }
    }

    pub fn needs_pcb_holes(self) -> bool {
        self.full == MechanicalExportReadiness::Blocked(MechanicalPackageBlocker::UnsavedPcbHoles)
    }
}

fn export_options_from_assembly(
    assembly: &boardstudio_model::model::MechanicalAssembly,
    configuration: &boardstudio_model::model::MechanicalConfiguration,
) -> MechanicalExportOptions {
    let readiness = |scope: MechanicalPackageScope| match scope.check(assembly, configuration) {
        Err(blocker) => MechanicalExportReadiness::Blocked(blocker),
        Ok(()) if scope.has_warnings(assembly, configuration) => {
            MechanicalExportReadiness::ReadyWithWarnings
        }
        Ok(()) => MechanicalExportReadiness::Ready,
    };
    MechanicalExportOptions {
        full: readiness(MechanicalPackageScope::Full),
        printed: readiness(MechanicalPackageScope::Jlc3dpStl),
        cnc: readiness(MechanicalPackageScope::JlcCncStep),
    }
}

pub fn mechanical_export_options(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
) -> Option<MechanicalExportOptions> {
    if !case_outline_available(&snapshot.document, &snapshot.scene, &scope.board_id) {
        return None;
    }
    let (assembly, configuration) = resolved_mechanical_cached(snapshot, scope).ok()?;
    Some(export_options_from_assembly(&assembly, &configuration))
}

/// Read mechanical package export readiness only if mechanical resolution is
/// already cached for `(snapshot, scope)`, avoiding synchronous resolution
/// before first paint on interactive edits.
pub fn mechanical_export_options_if_cached(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
) -> Option<MechanicalExportOptions> {
    if !case_outline_available(&snapshot.document, &snapshot.scene, &scope.board_id) {
        return None;
    }
    let (assembly, configuration) = try_resolved_mechanical_cached(snapshot, scope)?;
    Some(export_options_from_assembly(&assembly, &configuration))
}
