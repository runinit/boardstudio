//! The accepted mechanical resolver shared by the page's explicit APIs and the worker.

use boardstudio_core_kernel::case;
use boardstudio_core_mechanical::mechanical::{
    ClosureProposalCache, MechanicalInputs, MechanicalTarget, effective_inputs,
    inputs::effective_document_with_contours, resolve_accepted,
};
use boardstudio_core_mirrored_half::project_document;
use boardstudio_model::model::*;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

#[derive(Serialize, Deserialize)]
pub struct MechanicalRequest<'a> {
    pub session_epoch: u64,
    pub document: Cow<'a, ProjectDoc>,
    pub target: MechanicalTarget,
    pub board_contours: Cow<'a, [BoardContours]>,
    // The accepted scene's pre-tab provenance is skipped by its public wire format.
    pub outline: Option<MechanicalOutline<'a>>,
    pub physical_contours: Option<Cow<'a, [Contour]>>,
}

#[derive(Serialize, Deserialize)]
pub enum MechanicalOutline<'a> {
    Unchanged,
    PcbFeatures {
        base: Option<Cow<'a, [Contour]>>,
        tabs: Cow<'a, [ResolvedMountingTab]>,
    },
    Failed(Cow<'a, str>),
}

impl<'a> From<&'a CaseOutlineProjection> for MechanicalOutline<'a> {
    fn from(outline: &'a CaseOutlineProjection) -> Self {
        match outline {
            CaseOutlineProjection::Unchanged => Self::Unchanged,
            CaseOutlineProjection::PcbFeatures(features) => Self::PcbFeatures {
                base: features.base_contours.as_deref().map(Cow::Borrowed),
                tabs: Cow::Borrowed(&features.mounting_tabs),
            },
            CaseOutlineProjection::Failed(reason) => Self::Failed(Cow::Borrowed(reason)),
        }
    }
}

impl MechanicalOutline<'_> {
    fn into_projection(self) -> CaseOutlineProjection {
        match self {
            Self::Unchanged => CaseOutlineProjection::Unchanged,
            Self::PcbFeatures { base, tabs } => {
                CaseOutlineProjection::PcbFeatures(std::sync::Arc::new(CasePcbFeatures {
                    base_contours: base.map(Cow::into_owned),
                    mounting_tabs: tabs.into_owned(),
                }))
            }
            Self::Failed(reason) => CaseOutlineProjection::Failed(reason.as_ref().into()),
        }
    }
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct MechanicalResolution {
    pub assembly: MechanicalAssembly,
    pub prepared: Option<Result<PreparedCaseAssemblyIR, String>>,
    pub inputs: Option<MechanicalInputs>,
    pub counterpart_inputs: Option<(String, MechanicalInputs)>,
}

impl MechanicalRequest<'_> {
    pub fn resolve_frame(
        mut self,
        proposals: &mut ClosureProposalCache,
    ) -> Result<MechanicalResolution, String> {
        let (effective, _) =
            effective_document_with_contours(&self.document, &self.target, &self.board_contours)?;
        let outline = self.outline.take().map(MechanicalOutline::into_projection);
        Ok(self.resolve(&effective, outline.as_ref(), proposals))
    }

    pub fn resolve(
        self,
        effective: &ProjectDoc,
        accepted_outline: Option<&CaseOutlineProjection>,
        proposals: &mut ClosureProposalCache,
    ) -> MechanicalResolution {
        let contours = self.physical_contours.as_deref().unwrap_or_else(|| {
            effective
                .mechanical
                .as_ref()
                .and_then(|configuration| {
                    self.board_contours
                        .iter()
                        .find(|entry| entry.board_id == configuration.board_id)
                })
                .map_or(&[], |entry| entry.contours.as_slice())
        });
        let (mut assembly, prepared) = resolve_accepted(
            project_document(effective).geometry(),
            contours,
            accepted_outline,
            proposals,
        );
        let inputs = effective_inputs(&self.document, &self.board_contours, &self.target).ok();
        if effective
            .hardware
            .as_ref()
            .is_some_and(|hardware| !hardware.pairs.is_empty())
            && let Some(inputs) = &inputs
        {
            // Keep the Case findings in the same order as the explicit host resolver.
            assembly.generation_blocked |= !inputs.case_findings_are_clear();
            assembly.diagnostics.extend(
                inputs
                    .findings
                    .iter()
                    .filter(|finding| finding.scope == Scope::Case)
                    .cloned(),
            );
        }
        let counterpart_inputs = self.counterpart_inputs();
        let prepared = (!assembly.generation_blocked
            && !assembly
                .diagnostics
                .iter()
                .any(|finding| finding.severity == Severity::Error))
        .then(|| prepared.map_or_else(|| case::prepare(&assembly.case), Ok));
        MechanicalResolution {
            assembly,
            prepared,
            inputs,
            counterpart_inputs,
        }
    }

    fn counterpart_inputs(&self) -> Option<(String, MechanicalInputs)> {
        let MechanicalTarget::Instance { instance_id } = &self.target else {
            return None;
        };
        let peer = self
            .document
            .hardware
            .as_ref()?
            .pairs
            .iter()
            .find(|pair| pair.members.contains(instance_id))?
            .members
            .iter()
            .find(|member| *member != instance_id)?;
        effective_inputs(
            &self.document,
            &self.board_contours,
            &MechanicalTarget::Instance {
                instance_id: peer.clone(),
            },
        )
        .ok()
        .map(|inputs| (peer.clone(), inputs))
    }
}

#[cfg(target_arch = "wasm32")]
mod worker {
    use super::*;
    use std::cell::RefCell;
    use wasm_bindgen::prelude::*;

    thread_local! {
        static PROPOSALS: RefCell<Option<(u64, String, ClosureProposalCache)>> =
            const { RefCell::new(None) };
    }

    #[wasm_bindgen]
    pub fn resolve_accepted_mechanical_frame(frame: &[u8]) -> Result<Vec<u8>, JsError> {
        let request: MechanicalRequest<'_> = serde_json::from_slice(frame)?;
        let resolution = PROPOSALS
            .with_borrow_mut(|cache| {
                if cache.as_ref().is_some_and(|(epoch, id, _)| {
                    *epoch != request.session_epoch || *id != request.document.id
                }) {
                    *cache = None;
                }
                let (_, _, proposals) = cache.get_or_insert_with(|| {
                    (
                        request.session_epoch,
                        request.document.id.clone(),
                        ClosureProposalCache::default(),
                    )
                });
                request.resolve_frame(proposals)
            })
            .map_err(|error| JsError::new(&error))?;
        Ok(serde_json::to_vec(&resolution)?)
    }
}

#[cfg(target_arch = "wasm32")]
pub use worker::resolve_accepted_mechanical_frame;
