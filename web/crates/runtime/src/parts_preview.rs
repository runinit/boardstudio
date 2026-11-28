//! Page-private source capture for isolated Parts library samples.
//!
//! Parts previews borrow the active project's source assets and accepted
//! selection identity, but compile a disposable sample document. They never
//! reuse the live document as the renderer scene or map sample IDs back into
//! the project.

use crate::model_delivery::{
    PreviewLease, PreviewSlot, accepted_matches_scope, authored_board_preview_request,
    impl_preview_snapshot,
};
use boardstudio_application::{AcceptedSnapshot, Scope, SnapshotToken};
use boardstudio_model::model::{
    Asset, Board, Contour, ExportTarget, Part, PartDefinition, Pose2, PrepareExportRequest,
    ProjectDoc, Side, Vec2,
};
use std::{collections::BTreeMap, rc::Rc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartsPreviewOwnerIdentity {
    pub scope: Scope,
    pub snapshot_token: SnapshotToken,

    pub definition_id: String,
    pub recipe_identity: String,
    pub source_generation: u64,
    pub request_token: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct PartsPreviewRecipeMember {
    pub id: String,
    pub definition: PartDefinition,
    #[serde(default)]
    pub assets: Vec<Asset>,
    pub at: Vec2,
    pub rotation: f64,
    pub side: Side,
    pub generator_parameters: BTreeMap<String, serde_json::Value>,
}

pub type PartsPreviewOwnerLease = PreviewLease<PartsPreviewOwnerIdentity>;

#[derive(Clone, Debug)]
pub struct PartsPreviewCapture {
    pub owner: PartsPreviewOwnerIdentity,
    pub lease: Rc<PartsPreviewOwnerLease>,
    pub sample_document: ProjectDoc,
    pub contours: Vec<Contour>,
    pub path_assets: BTreeMap<String, String>,
    pub request: PrepareExportRequest,
    pub sample_scope: Scope,
}

#[derive(Clone, Debug)]
pub struct PartsPreviewSnapshot {
    pub owner: PartsPreviewOwnerIdentity,
    pub lease: Rc<PartsPreviewOwnerLease>,
    pub sample_document: ProjectDoc,
    pub contours: Vec<Contour>,
    pub preview: boardstudio_model::model::PcbPreview,
    pub model_rows: Option<crate::model_delivery::ModelDeliveryRows>,
}

impl_preview_snapshot!(PartsPreviewSnapshot, PartsPreviewOwnerIdentity);

pub type PartsPreviewLeaseSlot = PreviewSlot<PartsPreviewOwnerIdentity, PartsPreviewSnapshot>;

impl PartsPreviewLeaseSlot {
    pub fn select_generation(&self, generation: u64) {
        self.set_generation(generation);
        if self
            .pending()
            .is_some_and(|lease| lease.identity().source_generation != generation)
        {
            self.invalidate();
        }
    }

    pub fn replace(&self, lease: Rc<PartsPreviewOwnerLease>) {
        if lease.identity().source_generation == self.generation() {
            self.begin(lease);
        } else {
            lease.invalidate();
        }
    }

    pub fn invalidate_generation(&self, generation: u64) {
        if self
            .pending()
            .is_some_and(|lease| lease.identity().source_generation == generation)
        {
            self.invalidate();
        }
    }

    pub fn invalidate(&self) {
        self.retire();
    }
}

impl PartialEq for PartsPreviewSnapshot {
    fn eq(&self, other: &Self) -> bool {
        self.owner == other.owner && Rc::ptr_eq(&self.lease, &other.lease)
    }
}

impl Eq for PartsPreviewSnapshot {}

impl PartsPreviewCapture {
    pub fn capture(
        snapshot: &AcceptedSnapshot,
        scope: &Scope,
        source_generation: u64,
        request_token: String,
        members: &[PartsPreviewRecipeMember],
    ) -> Result<Self, String> {
        if request_token.is_empty() || source_generation == 0 || members.is_empty() {
            return Err("Parts preview needs a current request identity".into());
        }
        if !accepted_matches_scope(snapshot, scope) {
            return Err("Parts preview scope does not match its accepted source".into());
        }

        let recipe_identity = serde_json::to_string(members)
            .map_err(|error| format!("Could not identify the Parts preview recipe: {error}"))?;
        let definition = &members[0].definition;
        let owner = PartsPreviewOwnerIdentity {
            scope: scope.clone(),
            snapshot_token: snapshot.token,

            definition_id: definition.id.clone(),
            recipe_identity,
            source_generation,
            request_token: request_token.clone(),
        };
        let mut sample_document = ProjectDoc::empty("parts-library-sample", "Parts sample");
        sample_document.revision = snapshot.document.revision;
        sample_document.assets.clone_from(&snapshot.document.assets);
        for (index, member) in members.iter().enumerate() {
            for asset in &member.assets {
                match sample_document.assets.iter().find(|e| e.id == asset.id) {
                    Some(existing) if existing != asset => {
                        return Err(
                            "Parts preview asset identity conflicts with its accepted source"
                                .into(),
                        );
                    }
                    Some(_) => {}
                    None => sample_document.assets.push(asset.clone()),
                }
            }
            if !sample_document
                .definitions
                .iter()
                .any(|entry| entry.id == member.definition.id)
            {
                sample_document.definitions.push(member.definition.clone());
            }
            sample_document.parts.push(Part {
                keycap: member.definition.keycap,
                outline: None,
                id: format!("parts-sample-{index}"),
                definition_id: member.definition.id.clone(),
                reference: format!("P{}", index + 1),
                pose: Pose2 {
                    at: member.at,
                    rotation: member.rotation,
                },
                side: member.side.clone(),
                anchor: None,
                locked: None,
                properties: None,
                generator_parameters: Some(
                    member
                        .definition
                        .terminals
                        .keys()
                        .map(|t| (t.clone(), serde_json::Value::String(String::new())))
                        .chain(member.generator_parameters.clone())
                        .collect(),
                ),
            });
        }
        let contours = sample_contours(members);
        sample_document.boards.push(Board {
            id: "sample-board".into(),
            name: "Sample PCB".into(),
            outline_ids: Vec::new(),
            part_ids: sample_document
                .parts
                .iter()
                .map(|part| part.id.clone())
                .collect(),
            net_ids: Vec::new(),
            thickness: 1.6,
            traces: Vec::new(),
            vias: Vec::new(),
        });
        let sample_scope = Scope {
            session_epoch: scope.session_epoch,
            scope_epoch: 0,
            document_id: sample_document.id.clone(),
            board_id: "sample-board".into(),
            instance_id: None,
        };
        let path_assets = crate::case_preview::preview_model_paths(&sample_document);
        let request = authored_board_preview_request(
            &boardstudio_application::resolved_document(&sample_document),
            &sample_scope.board_id,
            &contours,
            &path_assets,
            request_token,
        );
        let lease = PartsPreviewOwnerLease::new(owner.clone());
        Ok(Self {
            owner,
            lease,
            sample_document,
            contours,
            path_assets,
            request,
            sample_scope,
        })
    }

    pub fn accept_preview(
        self,
        preview: boardstudio_model::model::PcbPreview,
        model_rows: Option<crate::model_delivery::ModelDeliveryRows>,
    ) -> Result<PartsPreviewSnapshot, String> {
        if preview.revision != self.sample_document.revision
            || self.request.expected_revision != self.sample_document.revision
            || self.request.document.id != self.sample_document.id
            || self.request.target
                != (ExportTarget::Board {
                    board_id: self.sample_scope.board_id.clone(),
                })
        {
            return Err("Core returned a Parts preview for a different sample source".into());
        }
        Ok(PartsPreviewSnapshot {
            owner: self.owner,
            lease: self.lease,
            sample_document: self.sample_document,
            contours: self.contours,
            preview,
            model_rows,
        })
    }
}

fn sample_contours(members: &[PartsPreviewRecipeMember]) -> Vec<Contour> {
    let mut empty = true;
    let (mut min_x, mut max_x, mut min_y, mut max_y) = (
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
    );
    for member in members {
        let keycap = member
            .definition
            .keycap
            .filter(|s| s.x.is_finite() && s.y.is_finite() && s.x > 0.0 && s.y > 0.0)
            .into_iter()
            .flat_map(|s| {
                let (hx, hy) = (s.x / 2.0, s.y / 2.0);
                [
                    Vec2 { x: -hx, y: -hy },
                    Vec2 { x: hx, y: -hy },
                    Vec2 { x: hx, y: hy },
                    Vec2 { x: -hx, y: hy },
                ]
            });
        let (sin, cos) = member.rotation.to_radians().sin_cos();
        // Back-side members mirror local X before rotation, matching Core's `part_to_world`.
        let back = member.side == Side::Back;
        let courtyard = member.definition.effective_courtyard(None);
        for p in courtyard.points.iter().copied().chain(keycap) {
            empty = false;
            let local_x = if back { -p.x } else { p.x };
            let x = member.at.x + local_x * cos - p.y * sin;
            let y = member.at.y + local_x * sin + p.y * cos;
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
    }
    let (min_x, max_x, min_y, max_y) = if empty {
        (-13.0, 13.0, -13.0, 13.0)
    } else {
        (min_x - 3.0, max_x + 3.0, min_y - 3.0, max_y + 3.0)
    };
    vec![Contour {
        hole: false,
        points: vec![
            Vec2 { x: min_x, y: min_y },
            Vec2 { x: max_x, y: min_y },
            Vec2 { x: max_x, y: max_y },
            Vec2 { x: min_x, y: max_y },
        ],
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_application::SessionEpoch;

    fn lease(generation: u64) -> Rc<PartsPreviewOwnerLease> {
        PartsPreviewOwnerLease::new(PartsPreviewOwnerIdentity {
            scope: Scope {
                session_epoch: SessionEpoch(1),
                scope_epoch: 0,
                document_id: "doc".into(),
                board_id: "board".into(),
                instance_id: None,
            },
            snapshot_token: SnapshotToken(1),

            definition_id: "definition".into(),
            recipe_identity: "recipe".into(),
            source_generation: generation,
            request_token: format!("request-{generation}"),
        })
    }

    #[test]
    fn late_old_generation_invalidation_cannot_revoke_new_parts_preview_lease() {
        let slot = PartsPreviewLeaseSlot::default();
        slot.select_generation(1);
        let old = lease(1);
        slot.replace(old.clone());

        slot.select_generation(2);
        assert!(!old.is_active(), "selection change retires the old lease");
        let late_old = lease(1);
        slot.replace(late_old.clone());
        assert!(
            !late_old.is_active(),
            "a late old task cannot reclaim the slot"
        );

        let current = lease(2);
        slot.replace(current.clone());
        slot.invalidate_generation(1);
        assert!(
            current.is_active(),
            "the old deferred effect must not revoke the new lease"
        );
        assert!(
            slot.pending()
                .as_ref()
                .is_some_and(|lease| Rc::ptr_eq(lease, &current))
        );
    }

    #[test]
    fn invalidation_retires_only_the_matching_pending_lease_and_stale_replacements() {
        let slot = PartsPreviewLeaseSlot::default();
        slot.select_generation(3);
        let current = lease(3);
        slot.replace(current.clone());

        slot.invalidate_generation(2);
        assert!(
            current.is_active(),
            "another generation's invalidation is ignored"
        );
        slot.select_generation(3);
        assert!(
            current.is_active(),
            "re-selecting the same generation keeps its lease"
        );

        slot.invalidate_generation(3);
        assert!(!current.is_active());
        assert!(
            slot.pending().is_none(),
            "the retired lease leaves the slot"
        );

        let stale = lease(2);
        slot.replace(stale.clone());
        assert!(
            !stale.is_active(),
            "a lease for another generation never installs"
        );
        assert!(slot.pending().is_none());
    }

    #[test]
    fn capture_refuses_requests_without_a_current_identity_or_matching_scope() {
        let scene: boardstudio_model::model::SceneDelta =
            serde_json::from_value(serde_json::json!({
                "revision": 0, "transactionId": "preview", "changedIds": [],
                "transforms": [], "matrixScenes": [], "contours": [], "boardContours": [],
                "boardReadiness": [], "findings": [],
                "readiness": {"layout": true, "outline": false, "pcb": false, "case": false}
            }))
            .expect("scene fixture");
        let snapshot = AcceptedSnapshot {
            session_epoch: SessionEpoch(1),
            token: SnapshotToken(1),
            document: std::sync::Arc::new(ProjectDoc::empty("doc", "Doc")),
            scene: std::sync::Arc::new(scene),
        };
        let scope = lease(1).identity().scope.clone();
        let definition: PartDefinition = serde_json::from_value(serde_json::json!({
            "id": "definition", "name": "Definition", "kind": "custom",
            "courtyard": [], "pads": []
        }))
        .unwrap();
        let member = PartsPreviewRecipeMember {
            id: "member".into(),
            definition,
            assets: vec![],
            at: Vec2 { x: 0.0, y: 0.0 },
            rotation: 0.0,
            side: Side::Front,
            generator_parameters: BTreeMap::new(),
        };
        let members = [member];
        let capture =
            |scope: &Scope, generation, token: &str, members: &[PartsPreviewRecipeMember]| {
                PartsPreviewCapture::capture(&snapshot, scope, generation, token.into(), members)
            };

        assert!(
            capture(&scope, 0, "request", &members).is_err(),
            "generation 0"
        );
        assert!(
            capture(&scope, 1, "", &members).is_err(),
            "empty request token"
        );
        assert!(
            capture(&scope, 1, "request", &[]).is_err(),
            "no recipe members"
        );
        let mut other_document = scope.clone();
        other_document.document_id = "other".into();
        assert!(
            capture(&other_document, 1, "request", &members).is_err(),
            "a scope that is not this accepted source"
        );
    }
}
