//! Settings staging and mount collection updates.

use super::super::inputs::effective_inputs_inner;
use super::changes::{apply_change, requires_projection};

use super::identity::{MechanicalIdentityLedger, reserved_identity_floor};
use super::ownership::{persist, persist_edit};
use super::projection::{
    auto_suspension_mounts, dedup_changed, initialize_target_closures, owner_id, project_changed,
    validate_supplied_template,
};
use crate::mechanical::types::resolve_target;
use crate::model::*;
use boardstudio_model::mechanical::change::{
    BatteryChange, MechanicalChange, MechanicalEdit, MountChange, MountCollection,
    PartMountingChange, ProcessChange,
};

pub(super) fn apply_settings(
    doc: &mut ProjectDoc,
    board_contours: &[BoardContours],
    edit: &MechanicalEdit,
    change: &MechanicalChange,
    board_id: &str,
    identities: &MechanicalIdentityLedger,
) -> Result<Vec<String>, String> {
    validate_supplied_template(edit.mounting_hole.as_deref())?;
    let configure_battery = matches!(
        change,
        MechanicalChange::Battery(BatteryChange::SetPreset(_))
            | MechanicalChange::Battery(BatteryChange::SetPlacement { .. })
            | MechanicalChange::Battery(BatteryChange::SetRecessInWedge(_))
            | MechanicalChange::Battery(BatteryChange::SetFollowUnderside(_))
            | MechanicalChange::Battery(BatteryChange::SetSize(_))
            | MechanicalChange::Battery(BatteryChange::SetCableWidth(_))
            | MechanicalChange::Battery(BatteryChange::SetPosition(_))
            | MechanicalChange::Battery(BatteryChange::SetCableExit(_))
            | MechanicalChange::Battery(BatteryChange::SetAngle(_))
            | MechanicalChange::Battery(BatteryChange::AutoPlace)
    );
    let inputs = effective_inputs_inner(doc, board_contours, &edit.target, configure_battery)?;
    let automatic = inputs.automatic;
    let mut configuration = inputs.configuration;
    let before = configuration.clone();
    if automatic
        && matches!(
            change,
            MechanicalChange::Mount(MountChange::Add {
                collection: MountCollection::Suspension,
            }) | MechanicalChange::Mount(MountChange::SetPosition {
                collection: MountCollection::Suspension,
                ..
            }) | MechanicalChange::Mount(MountChange::SetKind {
                collection: MountCollection::Suspension,
                ..
            }) | MechanicalChange::Mount(MountChange::Remove {
                collection: MountCollection::Suspension,
                ..
            }) | MechanicalChange::Mount(MountChange::SetHoleDiameter {
                collection: MountCollection::Suspension,
                ..
            }) | MechanicalChange::Mount(MountChange::SetBossDiameter {
                collection: MountCollection::Suspension,
                ..
            }) | MechanicalChange::Mount(MountChange::SetBossHeight {
                collection: MountCollection::Suspension,
                ..
            })
        )
    {
        configuration.mounts =
            auto_suspension_mounts(doc, board_contours, &edit.target, &configuration)?;
    }
    let mut changed = Vec::new();
    let identity_floor =
        reserved_identity_floor(doc, &edit.target).merged(identities.floors(&edit.target));
    apply_change(
        &mut configuration,
        change,
        &mut *doc,
        board_contours,
        &edit.target,
        identity_floor,
        &mut changed,
    )?;
    // A first edit can persist the Auto configuration without a mounting-hole
    // template. Its absent closure list still resolves to read-time bosses.
    let (_, instance) = resolve_target(doc, &edit.target)?;
    let materializing = match instance {
        Some(instance) => instance.mechanical.is_none(),
        None => doc
            .mechanical
            .as_ref()
            .is_none_or(|config| config.board_id != board_id),
    };
    let needs_initialization = !matches!(
        change,
        MechanicalChange::PartMounting(PartMountingChange::SetAutoPortEnabled { .. })
            | MechanicalChange::Process(ProcessChange::SetPreset { .. })
            | MechanicalChange::PartMounting(PartMountingChange::SetSocket { .. })
            | MechanicalChange::PartMounting(PartMountingChange::SetStackedOn { .. })
    ) && edit.mounting_hole.is_some()
        && configuration.effective_closure_mounts().is_none()
        && !configuration.architecture.is_gasket();
    // Part mounting edits change document parts without touching the stored
    // configuration, so their pushed part id - not configuration equality -
    // decides the no-op. The handler pushes only when the value differs.
    let part_mounting_changed = matches!(
        change,
        MechanicalChange::PartMounting(PartMountingChange::SetSocket { .. })
            | MechanicalChange::PartMounting(PartMountingChange::SetStackedOn { .. })
    ) && !changed.is_empty();
    if configuration == before && !needs_initialization && !materializing && !part_mounting_changed
    {
        return Ok(Vec::new());
    }
    // Whether projection needs a template is decided by the actual generated holes,
    // not by the change kind: removing the final generated hole creates nothing.
    let projection_required = requires_projection(change) || needs_initialization;
    changed.insert(0, owner_id(&edit.target, board_id));
    if needs_initialization {
        persist(doc, &edit.target, configuration.clone())?;
        let suggested =
            initialize_target_closures(doc, board_contours, &edit.target, &mut changed)?;
        configuration.closure_mounts = Some(suggested);
    }
    if automatic
        && configuration.mounts.is_empty()
        && !matches!(
            change,
            MechanicalChange::Mount(MountChange::SetSuspensionMounts(_))
                | MechanicalChange::Mount(MountChange::SetMountCollection {
                    collection: MountCollection::Suspension,
                    ..
                })
                | MechanicalChange::Mount(MountChange::Remove {
                    collection: MountCollection::Suspension,
                    ..
                })
        )
    {
        configuration.mounts =
            auto_suspension_mounts(doc, board_contours, &edit.target, &configuration)?;
    }
    // Route each changed value to the ownership that owns it: the pair's single
    // authored value for linked features, the pair or shared source for shared
    // construction, and the member's own configuration for everything local.
    persist_edit(doc, &edit.target, &before, configuration, &mut changed)?;
    if projection_required {
        project_changed(
            doc,
            board_contours,
            edit.mounting_hole.as_deref(),
            &mut changed,
        )?;
    }
    dedup_changed(&mut changed);
    Ok(changed)
}
