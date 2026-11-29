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
    MechanicalEditDisposition, effective_inputs, evaluate_edit,
};
use boardstudio_model::model::{EditOperation, PartDefinition, Vec2};

/// Outcome of [`Runtime::sync_pcb_mount_requirements`].
#[derive(Clone, Debug)]
pub enum PcbMountSyncOutcome {
    /// Every required hole already has a generated mounting-hole part.
    AlreadySynced,
    /// Closure locations were adopted; the payload is the new accepted snapshot.
    Adopted(AcceptedSnapshot),
}

impl Runtime {
    /// Reconcile the Case assembly's PCB mount requirements into generated
    /// mounting-hole parts, adopting them when required holes are missing.
    ///
    /// Requirements come from `assembly.pcb_mount_requirements` when Core emits
    /// them, otherwise from the target's effective closure mounts (or the
    /// suggested mounts a first adoption would save). The caller supplies the
    /// normalized `ceoloide/mounting_hole_npth` catalogue entry; Core validates
    /// its source identity before projecting.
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
        let (assembly, _) =
            self.resolve_accepted_mechanical_settings(accepted.clone(), scope.clone())?;
        let required = required_hole_positions(accepted, &scope, &assembly, &target)?;
        let existing = generated_hole_positions(accepted, &scope.board_id);
        if required.iter().all(|hole| existing.contains(hole)) {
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

/// Quantized hole position matching Core's fixed-5 hole keys.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct HoleKey(i64, i64);

fn hole_key(at: Vec2) -> HoleKey {
    HoleKey(
        (at.x * 100_000.0).round() as i64,
        (at.y * 100_000.0).round() as i64,
    )
}

/// Hole positions the assembly requires, in board frame.
fn required_hole_positions(
    accepted: &AcceptedSnapshot,
    scope: &Scope,
    assembly: &MechanicalAssembly,
    target: &MechanicalTarget,
) -> Result<BTreeSet<HoleKey>, String> {
    if !assembly.pcb_mount_requirements.is_empty() {
        return Ok(assembly
            .pcb_mount_requirements
            .iter()
            .map(|requirement| hole_key(requirement.at))
            .collect());
    }
    let inputs = effective_inputs(
        &accepted.document,
        &accepted.scene.board_contours,
        target,
    )
    .map_err(|error| format!("No effective mechanical configuration: {error}"))?;
    let mounts = inputs
        .configuration
        .closure_mounts
        .clone()
        .unwrap_or_else(|| assembly.suggested_mounts.clone());
    let flipped = scope.instance_id.as_deref().is_some_and(|instance_id| {
        accepted.document.hardware.as_ref().is_some_and(|hardware| {
            hardware
                .instances
                .iter()
                .any(|instance| instance.id == instance_id && instance.flipped)
        })
    });
    Ok(mounts
        .iter()
        .map(|mount| {
            hole_key(Vec2 {
                x: if flipped { -mount.at.x } else { mount.at.x },
                y: mount.at.y,
            })
        })
        .collect())
}

/// Positions of the generated mounting-hole parts on `board_id`, in board frame.
fn generated_hole_positions(
    accepted: &AcceptedSnapshot,
    board_id: &str,
) -> BTreeSet<HoleKey> {
    let document = &accepted.document;
    let board_parts = document
        .boards
        .iter()
        .find(|board| board.id == board_id)
        .map(|board| board.part_ids.as_slice())
        .unwrap_or_default();
    document
        .parts
        .iter()
        .filter(|part| board_parts.contains(&part.id))
        .filter(|part| {
            document.definitions.iter().any(|definition| {
                definition.id == part.definition_id
                    && definition.generator.as_ref().is_some_and(|generator| {
                        generator.source == "ceoloide/mounting_hole_npth"
                    })
            })
        })
        .map(|part| hole_key(part.pose.at))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{TestDoc, default_mech_config};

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
                document.mechanical = Some(default_mech_config("board"));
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
}
