//! Dedicated PCB mounting-hole adoption for the Case assembly.
//!
//! Ordinary Case edits no longer carry the mounting-hole template, so they can
//! never adopt PCB holes as a side effect. This sync is the explicit adoption
//! path: it compares the holes the assembly requires against the generated
//! `ceoloide/mounting_hole_npth` parts and commits a closure initialization
//! only when required holes are missing.
use super::*;
use boardstudio_application::Resolution;
use boardstudio_core_mechanical::mechanical::change::{
    MechanicalChange, MechanicalEdit, MechanicalTarget,
};
use boardstudio_core_mechanical::mechanical::{
    MechanicalEditDisposition, clearance, evaluate_edit,
};
use boardstudio_model::model::{EditOperation, PartDefinition};
use std::collections::BTreeMap;

/// Outcome of [`Runtime::sync_pcb_mount_requirements`].
#[derive(Clone, Debug)]
pub enum PcbMountSyncOutcome {
    /// Every required hole already matches the generated mounting-hole parts
    /// (exact position and drill diameter, with no stale generated holes).
    AlreadySynced,
    /// Closure locations were adopted; the payload is the new accepted snapshot.
    Adopted(AcceptedSnapshot),
}

impl Runtime {
    /// Reconcile the Case assembly's PCB mount requirements into generated
    /// mounting-hole parts, adopting them when required holes are missing,
    /// stale, or have a mismatched drill diameter.
    ///
    /// Uses Core's shared board-frame hole set (`clearance::desired_board_holes`)
    /// merged with the current target's `assembly.pcb_mount_requirements`
    /// (transformed from Case frame to Board frame when the instance is flipped).
    /// The caller supplies the normalized `ceoloide/mounting_hole_npth` catalogue
    /// entry; Core validates its source identity before projecting.
    pub fn sync_pcb_mount_requirements(
        self: &Rc<Self>,
        scope: Scope,
        token: SnapshotToken,
        revision: u64,
        mounting_hole: PartDefinition,
    ) -> Result<PcbMountSyncOutcome, String> {
        let model = self.model();
        let accepted = model.accepted.as_ref().ok_or("No accepted keyboard.")?;
        if accepted.token != token
            || accepted.document.revision != revision
            || self.scope().as_ref() != Some(&scope)
            || scope.document_id != accepted.document.id
        {
            return Err("The keyboard changed; review the Case assembly and try again.".into());
        }
        let target = match &scope.instance_id {
            Some(instance_id) => MechanicalTarget::Instance {
                instance_id: instance_id.clone(),
            },
            None => MechanicalTarget::Board {
                board_id: scope.board_id.clone(),
            },
        };
        let (assembly, configuration) =
            self.resolve_accepted_mechanical_settings(accepted.clone(), scope.clone())?;
        let desired = clearance::desired_board_hole_map(
            &accepted.document,
            &accepted.scene.board_contours,
            &scope.board_id,
            instance_is_flipped(accepted, &scope),
            &assembly,
        );
        let existing = clearance::generated_board_holes(&accepted.document, &scope.board_id);
        // The assembly resolved above already carries the accepted configuration
        // for this scope; reuse it instead of re-resolving effective inputs.
        if !adoption_needed(&desired, &existing, &assembly, &configuration) {
            return Ok(PcbMountSyncOutcome::AlreadySynced);
        }
        let edit = MechanicalEdit {
            target,
            change: MechanicalChange::InitializeClosures,
            mounting_hole: Some(Box::new(mounting_hole)),
        };
        let board_id = scope.board_id.clone();
        let snapshot = self.commit_with("sync-pcb-mount-requirements", |live| {
            match evaluate_edit(&live.document, &live.scene.board_contours, &edit) {
                Ok(MechanicalEditDisposition::Unchanged) => Resolution::Unchanged,
                Ok(MechanicalEditDisposition::Retire) => {
                    Resolution::Retire("The mechanical target is no longer available.".into())
                }
                // A malformed value stays a Core edit error: submitting lets Core report it.
                Ok(MechanicalEditDisposition::Changed) | Err(_) => Resolution::submit(
                    vec![board_id.clone()],
                    EditOperation::ApplyMechanicalEdit {
                        edit: Box::new(edit.clone()),
                    },
                ),
            }
        })?;
        Ok(PcbMountSyncOutcome::Adopted(snapshot))
    }
}

impl Runtime {
    /// The mount review from an already-resolved mechanical assembly only;
    /// never resolves on a miss, so it is safe in pre-paint render paths.
    ///
    /// The token and the review's revision are the reviewed identity that
    /// Apply passes back to [`Self::sync_pcb_mount_requirements`] unchanged.
    pub fn pcb_mount_preview_if_cached(
        &self,
        scope: &Scope,
    ) -> Option<(SnapshotToken, clearance::PcbMountReview)> {
        let accepted = self.model().accepted?;
        if self.scope().as_ref() != Some(scope) {
            return None;
        }
        let (assembly, configuration) =
            crate::captured_case::try_resolved_mechanical_cached(&accepted, scope)?;
        Some((
            accepted.token,
            mount_preview(&accepted, scope, &assembly, &configuration),
        ))
    }

    /// Resolve the scope's mechanical assembly (shared cache) and preview the
    /// mount adoption. For explicit user actions, not render paths.
    pub fn pcb_mount_preview(
        &self,
        scope: &Scope,
    ) -> Result<(SnapshotToken, clearance::PcbMountReview), String> {
        let accepted = self.model().accepted.ok_or("No accepted keyboard.")?;
        if self.scope().as_ref() != Some(scope) || scope.document_id != accepted.document.id {
            return Err("The keyboard changed; review the Case mounting holes again.".into());
        }
        let (assembly, configuration) =
            self.resolve_accepted_mechanical_settings(accepted.clone(), scope.clone())?;
        Ok((
            accepted.token,
            mount_preview(&accepted, scope, &assembly, &configuration),
        ))
    }

    /// Undo exactly the adoption committed as `adopted`: refuses once any
    /// other edit, scope change or undo moved the accepted snapshot.
    pub fn undo_pcb_mount_adoption(
        self: &Rc<Self>,
        scope: &Scope,
        adopted: SnapshotToken,
    ) -> Result<AcceptedSnapshot, String> {
        let live = self.model().accepted.ok_or("No accepted keyboard.")?;
        if live.token != adopted || self.scope().as_ref() != Some(scope) {
            return Err(
                "The keyboard changed after the mounting holes were applied; use Undo in the toolbar instead."
                    .into(),
            );
        }
        self.undo()
    }
}

fn adoption_needed(
    desired: &BTreeMap<clearance::BoardHoleKey, i64>,
    existing: &clearance::GeneratedBoardHoles,
    assembly: &MechanicalAssembly,
    configuration: &MechanicalConfiguration,
) -> bool {
    existing.has_structural_drift
        || desired != &existing.holes
        || assembly.closure_holes_blocking_fabrication()
        || (configuration.effective_closure_mounts().is_none()
            && !configuration.architecture.is_gasket()
            && !assembly.suggested_mounts.is_empty())
}

fn mount_preview(
    accepted: &AcceptedSnapshot,
    scope: &Scope,
    assembly: &MechanicalAssembly,
    configuration: &MechanicalConfiguration,
) -> clearance::PcbMountReview {
    let flipped = instance_is_flipped(accepted, scope);
    let desired = clearance::desired_board_hole_map(
        &accepted.document,
        &accepted.scene.board_contours,
        &scope.board_id,
        flipped,
        assembly,
    );
    let existing = clearance::generated_board_holes(&accepted.document, &scope.board_id);
    let holes = desired
        .iter()
        .map(|(key, drill)| clearance::PcbMountPreviewHole {
            at: key.to_vec2(),
            drill_diameter: *drill as f64 / 1_000.0,
            status: match existing.holes.get(key) {
                None => clearance::PcbMountHoleStatus::Missing,
                Some(existing) if existing != drill => clearance::PcbMountHoleStatus::DrillMismatch,
                Some(_) => clearance::PcbMountHoleStatus::Present,
            },
        })
        .collect();
    let stale = existing
        .holes
        .keys()
        .filter(|key| !desired.contains_key(key))
        .map(|key| key.to_vec2())
        .collect();
    let closures = clearance::classify_closure_mounts(
        &accepted.document,
        &accepted.scene.board_contours,
        configuration,
        flipped,
    );
    clearance::PcbMountReview {
        revision: accepted.document.revision,
        holes,
        stale,
        closures,
        needs_apply: adoption_needed(&desired, &existing, assembly, configuration),
    }
}

fn instance_is_flipped(accepted: &AcceptedSnapshot, scope: &Scope) -> bool {
    scope.instance_id.as_deref().is_some_and(|instance_id| {
        accepted.document.hardware.as_ref().is_some_and(|hardware| {
            hardware
                .instances
                .iter()
                .any(|instance| instance.id == instance_id && instance.flipped)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TestDoc, default_mech_config};
    use boardstudio_model::model::Vec2;

    fn mounting_hole_template() -> PartDefinition {
        boardstudio_core_kernel::generators::catalogue()
            .unwrap()
            .iter()
            .find(|definition| {
                definition
                    .generator
                    .as_ref()
                    .is_some_and(|generator| generator.source == "ceoloide/mounting_hole_npth")
            })
            .unwrap()
            .clone()
    }

    fn adoption_fixture() -> ProjectDoc {
        TestDoc::new("pcb-mount-sync")
            .board("board", &["switch"])
            .part("switch", 20., 20.)
            .rect_outline("board", Vec2 { x: 0., y: 0. }, Vec2 { x: 80., y: 55. })
            .with(|document| {
                document.definitions[0].courtyard = vec![
                    Vec2 { x: -8., y: -8. },
                    Vec2 { x: 8., y: -8. },
                    Vec2 { x: 8., y: 8. },
                    Vec2 { x: -8., y: 8. },
                ];
                let mut config = default_mech_config("board");
                config.architecture =
                    boardstudio_model::model::EnclosureArchitecture::Rigid {
                        integrated_plate_frame: false,
                        bottom_style:
                            boardstudio_model::model::MechanicalBottomStyle::Shell,
                        middle_frame: false,
                    };
                document.mechanical = Some(config);
            })
            .build()
    }

    fn mount_hole_count(document: &ProjectDoc) -> usize {
        document
            .parts
            .iter()
            .filter(|part| {
                document.definitions.iter().any(|definition| {
                    definition.id == part.definition_id
                        && definition.generator.as_ref().is_some_and(|generator| {
                            generator.source == "ceoloide/mounting_hole_npth"
                        })
                })
            })
            .count()
    }

    #[test]
    fn sync_adopts_missing_holes_then_reports_synced() {
        let runtime = Runtime::new().unwrap();
        runtime.open_project(adoption_fixture()).unwrap();
        let scope = runtime.scope().unwrap();
        let before = runtime.accepted_snapshot().unwrap();
        assert_eq!(mount_hole_count(&before.document), 0);

        let adopted = runtime
            .sync_pcb_mount_requirements(
                scope.clone(),
                before.token,
                before.document.revision,
                mounting_hole_template(),
            )
            .unwrap();
        let snapshot = match adopted {
            PcbMountSyncOutcome::Adopted(snapshot) => snapshot,
            PcbMountSyncOutcome::AlreadySynced => {
                panic!("the first sync adopts the missing mounting holes")
            }
        };
        assert!(snapshot.token != before.token);
        assert!(mount_hole_count(&snapshot.document) > 0);
        assert!(
            snapshot
                .document
                .mechanical
                .as_ref()
                .is_some_and(|config| config.closure_mounts.is_some()),
            "adoption saves the closure locations"
        );

        let live = runtime.accepted_snapshot().unwrap();
        assert_eq!(live.token, snapshot.token);
        let again = runtime
            .sync_pcb_mount_requirements(
                scope,
                live.token,
                live.document.revision,
                mounting_hole_template(),
            )
            .unwrap();
        assert!(
            matches!(again, PcbMountSyncOutcome::AlreadySynced),
            "a second sync finds every required hole already generated"
        );
    }

    #[test]
    fn preview_reviews_the_same_scope_apply_adopts_and_undo_is_scoped() {
        let runtime = Runtime::new().unwrap();
        runtime.open_project(adoption_fixture()).unwrap();
        let scope = runtime.scope().unwrap();
        let (token, review) = runtime.pcb_mount_preview(&scope).unwrap();
        let before = runtime.accepted_snapshot().unwrap();
        assert_eq!(
            (token, review.revision),
            (before.token, before.document.revision)
        );
        assert!(review.needs_apply);
        assert!(!review.holes.is_empty());
        assert!(
            review
                .holes
                .iter()
                .all(|hole| hole.status == clearance::PcbMountHoleStatus::Missing)
        );
        // Resolving warmed the shared cache, so the render-path read now hits.
        assert_eq!(
            runtime.pcb_mount_preview_if_cached(&scope),
            Some((token, review.clone()))
        );

        let PcbMountSyncOutcome::Adopted(adopted) = runtime
            .sync_pcb_mount_requirements(
                scope.clone(),
                token,
                review.revision,
                mounting_hole_template(),
            )
            .unwrap()
        else {
            panic!("the reviewed preview needs an adoption");
        };
        let (_, after) = runtime.pcb_mount_preview(&scope).unwrap();
        assert!(!after.needs_apply);
        assert!(
            after
                .holes
                .iter()
                .all(|hole| hole.status == clearance::PcbMountHoleStatus::Present)
        );

        assert!(
            runtime
                .undo_pcb_mount_adoption(&scope, before.token)
                .unwrap_err()
                .contains("changed")
        );
        let undone = runtime
            .undo_pcb_mount_adoption(&scope, adopted.token)
            .unwrap();
        assert_eq!(mount_hole_count(&undone.document), 0);
    }

    #[test]
    fn sync_refuses_a_stale_snapshot() {
        let runtime = Runtime::new().unwrap();
        runtime.open_project(adoption_fixture()).unwrap();
        let scope = runtime.scope().unwrap();
        let before = runtime.accepted_snapshot().unwrap();
        let stale = runtime
            .sync_pcb_mount_requirements(
                scope,
                before.token,
                before.document.revision + 1,
                mounting_hole_template(),
            )
            .unwrap_err();
        assert!(stale.contains("changed"), "{stale}");
    }

    #[test]
    fn sync_matches_flipped_instance_holes_in_board_frame() {
        let mut doc = adoption_fixture();
        doc.mechanical = None;
        doc.hardware = Some(boardstudio_model::model::HardwareConfiguration {
            topology: boardstudio_model::model::HardwareTopology::Split,
            transport: boardstudio_model::model::HardwareTransport::None,
            boards: vec![],
            instances: vec![boardstudio_model::model::PhysicalBoardInstance {
                id: "right-flipped".into(),
                name: "Right".into(),
                board_id: "board".into(),
                half: "right".into(),
                role: "peripheral".into(),
                flipped: true,
                controller_part_id: None,
                construction_ownership:
                    boardstudio_model::model::MechanicalConstructionOwnership::Local,
                mechanical: Some({
                    let mut config = default_mech_config("board");
                    config.architecture =
                        boardstudio_model::model::EnclosureArchitecture::Rigid {
                            integrated_plate_frame: false,
                            bottom_style:
                                boardstudio_model::model::MechanicalBottomStyle::Shell,
                            middle_frame: false,
                        };
                    config
                }),
                mechanical_disabled: false,
                mechanical_identity_reservation: None,
            }],
            pairs: vec![],
        });
        let runtime = Runtime::new().unwrap();
        runtime.open_project(doc).unwrap();
        runtime
            .navigate("board".into(), Some("right-flipped".into()))
            .unwrap();
        let scope = runtime.scope().unwrap();
        assert_eq!(scope.instance_id.as_deref(), Some("right-flipped"));
        let before = runtime.accepted_snapshot().unwrap();

        let adopted = runtime
            .sync_pcb_mount_requirements(
                scope.clone(),
                before.token,
                before.document.revision,
                mounting_hole_template(),
            )
            .unwrap();
        assert!(matches!(adopted, PcbMountSyncOutcome::Adopted(_)));

        let live = runtime.accepted_snapshot().unwrap();
        assert!(mount_hole_count(&live.document) > 0);
        let again = runtime
            .sync_pcb_mount_requirements(
                scope,
                live.token,
                live.document.revision,
                mounting_hole_template(),
            )
            .unwrap();
        assert!(
            matches!(again, PcbMountSyncOutcome::AlreadySynced),
            "flipped half must compare requirements in Board frame and report AlreadySynced"
        );
    }

    #[test]
    fn sync_removes_obsolete_closure_drills_on_magnetic_gasket_build() {
        let magnets = boardstudio_model::model::CaseClosureSpec::Magnets {
            diameter_mm: 3.0,
            depth_mm: 2.1,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.15,
            min_per_half: 4,
        };
        for closure in [
            magnets,
            boardstudio_model::model::CaseClosureSpec::default_magnetic_rails(),
        ] {
            let runtime = Runtime::new().unwrap();
            runtime.open_project(adoption_fixture()).unwrap();
            let scope = runtime.scope().unwrap();
            let before = runtime.accepted_snapshot().unwrap();
            let PcbMountSyncOutcome::Adopted(adopted) = runtime
                .sync_pcb_mount_requirements(
                    scope.clone(),
                    before.token,
                    before.document.revision,
                    mounting_hole_template(),
                )
                .unwrap()
            else {
                panic!("initial rigid fixture must adopt holes");
            };
            assert!(mount_hole_count(&adopted.document) > 0);

            let mut switched = (*adopted.document).clone();
            let cfg = switched.mechanical.as_mut().unwrap();
            cfg.wall_thickness = 4.0;
            cfg.architecture = boardstudio_model::model::EnclosureArchitecture::Gasket {
                style: boardstudio_model::model::GasketStyle::PoronStrip,
                carrier: boardstudio_model::model::GasketCarrier::Pcb,
                plate_mode: boardstudio_model::model::PlateMode::Plated,
                compression:
                    boardstudio_model::model::GasketCompressionSpec::poron_default(),
                closure,
                tuning: boardstudio_model::model::GasketTuningSpec::default(),
                pad: boardstudio_model::model::GasketPadSpec::default(),
                two_piece: None,
            };

            let runtime = Runtime::new().unwrap();
            runtime.open_project(switched).unwrap();
            let scope = runtime.scope().unwrap();
            let (token, review) = runtime.pcb_mount_preview(&scope).unwrap();
            assert!(
                review.needs_apply,
                "obsolete drills must require sync Apply"
            );
            assert!(review.holes.is_empty(), "{:?}", review.holes);
            assert!(!review.stale.is_empty(), "{:?}", review.stale);

            let PcbMountSyncOutcome::Adopted(cleaned) = runtime
                .sync_pcb_mount_requirements(
                    scope.clone(),
                    token,
                    review.revision,
                    mounting_hole_template(),
                )
                .unwrap()
            else {
                panic!("sync must prune obsolete closure drills on magnetic build");
            };
            assert_eq!(mount_hole_count(&cleaned.document), 0);

            let (_, after) = runtime.pcb_mount_preview(&scope).unwrap();
            assert!(!after.needs_apply);
            assert!(after.stale.is_empty());
        }
    }

    #[test]
    fn sync_initializes_rigid_mirror_pair_with_foreign_only_linked_magnet_closure() {
        let mut doc = adoption_fixture();
        let mut cfg = doc.mechanical.take().unwrap();
        cfg.closure_mounts = Some(Vec::new());
        let shared = boardstudio_core_mechanical::mechanical::features::shared_construction(&cfg);
        let stale_magnet = boardstudio_model::model::Mount {
            id: "magnet:outline-0:0".into(),
            at: Vec2 { x: 10.0, y: 10.0 },
            kind: boardstudio_model::model::MountKind::Hole,
            hole_diameter: 3.1,
            boss_diameter: Some(5.5),
            height: None,
        };
        let mut pair = boardstudio_model::model::MechanicalMirrorPair {
            id: "pair".into(),
            members: ["left".into(), "right".into()],
            mapping: boardstudio_model::model::Pose2 {
                at: Vec2 { x: 0.0, y: 0.0 },
                rotation: 0.0,
            },
            construction: shared,
            construction_source: "left".into(),
            halves: None,
            features: Vec::new(),
        };
        boardstudio_core_mechanical::mechanical::features::add_linked_feature(
            &mut pair,
            boardstudio_model::model::MechanicalFeature {
                id: stale_magnet.id.clone(),
                kind: boardstudio_model::model::MechanicalFeatureKind::ClosureMount,
                author: "left".into(),
                value: boardstudio_model::model::MechanicalFeatureValue::ClosureMount {
                    closure: boardstudio_model::model::ClosureMount::new(
                        boardstudio_model::model::ClosureMountKind::Magnet,
                        stale_magnet,
                    ),
                },
                members: Vec::new(),
            },
        )
        .unwrap();
        let inst =
            |id: &str, half: &str, flipped: bool| boardstudio_model::model::PhysicalBoardInstance {
                id: id.into(),
                name: half.into(),
                board_id: "board".into(),
                half: half.into(),
                role: "primary".into(),
                flipped,
                controller_part_id: None,
                construction_ownership:
                    boardstudio_model::model::MechanicalConstructionOwnership::Pair,
                mechanical: Some(cfg.clone()),
                mechanical_disabled: false,
                mechanical_identity_reservation: None,
            };
        doc.hardware = Some(boardstudio_model::model::HardwareConfiguration {
            topology: boardstudio_model::model::HardwareTopology::Split,
            transport: boardstudio_model::model::HardwareTransport::None,
            boards: Vec::new(),
            instances: vec![inst("left", "left", false), inst("right", "right", true)],
            pairs: vec![pair],
        });

        let runtime = Runtime::new().unwrap();
        runtime.open_project(doc).unwrap();
        runtime
            .navigate("board".into(), Some("right".into()))
            .unwrap();
        let scope = runtime.scope().unwrap();
        let (token, review) = runtime.pcb_mount_preview(&scope).unwrap();
        assert!(review.needs_apply, "foreign-only linked pair needs apply");

        let PcbMountSyncOutcome::Adopted(adopted) = runtime
            .sync_pcb_mount_requirements(
                scope.clone(),
                token,
                review.revision,
                mounting_hole_template(),
            )
            .unwrap()
        else {
            panic!("rigid pair with foreign-only linked magnet should adopt auto closures");
        };
        assert!(mount_hole_count(&adopted.document) > 0);

        let (_, after) = runtime.pcb_mount_preview(&scope).unwrap();
        assert!(!after.needs_apply);
        let live = runtime.accepted_snapshot().unwrap();
        let again = runtime
            .sync_pcb_mount_requirements(
                scope,
                live.token,
                live.document.revision,
                mounting_hole_template(),
            )
            .unwrap();
        assert!(matches!(again, PcbMountSyncOutcome::AlreadySynced));
    }

    #[test]
    fn non_npth_case_closure_part_at_desired_spot_agrees_between_preview_and_core_sync() {
        let mut doc = adoption_fixture();
        // First adopt normally to learn the exact desired hole coordinates and drill.
        let seed_runtime = Runtime::new().unwrap();
        seed_runtime.open_project(doc.clone()).unwrap();
        let seed_scope = seed_runtime.scope().unwrap();
        let (seed_token, seed_review) = seed_runtime.pcb_mount_preview(&seed_scope).unwrap();
        let PcbMountSyncOutcome::Adopted(adopted) = seed_runtime
            .sync_pcb_mount_requirements(
                seed_scope,
                seed_token,
                seed_review.revision,
                mounting_hole_template(),
            )
            .unwrap()
        else {
            panic!("seed adoption should succeed");
        };
        // Mutate the adopted document so one generated `case-closure/` part points to a
        // non-`ceoloide/mounting_hole_npth` definition at the exact same spot and drill.
        doc = (*adopted.document).clone();
        let gen_def_id = doc
            .parts
            .iter()
            .find(|part| part.id.starts_with(clearance::PART_PREFIX))
            .expect("generated closure part")
            .definition_id
            .clone();
        let def = doc
            .definitions
            .iter_mut()
            .find(|definition| definition.id == gen_def_id)
            .expect("generated closure definition");
        def.generator
            .as_mut()
            .expect("generated closure generator")
            .source = "vendor/non_npth_pad".into();

        let runtime = Runtime::new().unwrap();
        runtime.open_project(doc).unwrap();
        let scope = runtime.scope().unwrap();
        let (token, review) = runtime.pcb_mount_preview(&scope).unwrap();
        assert!(
            review.needs_apply,
            "non-npth case-closure/ part must report needs_apply"
        );
        // Core InitializeClosures must agree and re-project instead of rejecting as Unchanged.
        let outcome = runtime
            .sync_pcb_mount_requirements(
                scope.clone(),
                token,
                review.revision,
                mounting_hole_template(),
            )
            .unwrap();
        assert!(
            matches!(outcome, PcbMountSyncOutcome::Adopted(_)),
            "Core InitializeClosures must agree with preview and re-project: {outcome:?}"
        );
        let (_, after) = runtime.pcb_mount_preview(&scope).unwrap();
        assert!(!after.needs_apply);
    }
}
