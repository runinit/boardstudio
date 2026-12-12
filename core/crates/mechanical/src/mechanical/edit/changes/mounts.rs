//! Mounts, closure mounts and hardware, and critical-fit changes.
use super::super::identity::{IdentityFloor, identity_index_for, reserve_identity};
use super::super::processes::{critical_fit_mut, hardware_mut};
use super::super::validation::{coordinate_is_valid, find_item_mut, validate_mounts};
use super::types::{MOUNT_UNAVAILABLE, remove_item};
use crate::model::*;
use boardstudio_model::mechanical::change::{
    CriticalFitChange, HardwareChange, MechanicalChange, MechanicalHardwareTextField, MountChange,
    MountCollection,
};

/// Drops the gasket-only closure mounts (gasket screws and magnet pockets) when the
/// enclosure leaves the gasket architecture.
pub(super) fn cleanup_gasket_state(configuration: &mut MechanicalConfiguration) {
    if let Some(closures) = configuration.closure_mounts.as_mut() {
        closures.retain(|entry| {
            !matches!(
                entry.kind,
                ClosureMountKind::GasketScrew | ClosureMountKind::Magnet
            )
        });
        if closures.is_empty() {
            configuration.closure_mounts = None;
        }
    }
}

fn mount_mut<'a>(
    configuration: &'a mut MechanicalConfiguration,
    collection: MountCollection,
    id: &str,
) -> Result<&'a mut Mount, String> {
    match collection {
        MountCollection::Suspension => find_item_mut(
            &mut configuration.mounts,
            |mount| mount.id == id,
            MOUNT_UNAVAILABLE,
        ),
        MountCollection::Closure => find_item_mut(
            configuration
                .closure_mounts
                .as_deref_mut()
                .unwrap_or_default(),
            |closure| closure.mount.id == id,
            MOUNT_UNAVAILABLE,
        )
        .map(|closure| &mut closure.mount),
    }
}

/// The closure-mount kind new entries take under the active architecture.
fn new_closure_kind(configuration: &MechanicalConfiguration) -> ClosureMountKind {
    configuration
        .architecture
        .expected_closure_mount_kind()
        .unwrap_or_default()
}

/// Whether the active closure is a magnetic rail. Rail runs are carved from the
/// gasket ring itself, so they cannot take free-form mount ids.
fn gasket_rail_closure(configuration: &MechanicalConfiguration) -> bool {
    matches!(
        configuration.architecture,
        EnclosureArchitecture::Gasket {
            closure: CaseClosureSpec::MagneticRails { .. },
            ..
        }
    )
}

/// Applies one change in this domain, or `None` when another domain owns it.
pub(super) fn try_apply(
    configuration: &mut MechanicalConfiguration,
    change: &MechanicalChange,
    document: &ProjectDoc,
    identity_floor: IdentityFloor,
    changed: &mut Vec<String>,
) -> Result<Option<()>, String> {
    if let Some(()) = try_apply_critical_fit(configuration, change, identity_floor, changed)? {
        return Ok(Some(()));
    }
    if let Some(()) = try_apply_hardware(configuration, change, identity_floor, changed)? {
        return Ok(Some(()));
    }
    try_apply_mounts(configuration, change, document, identity_floor, changed)
}

fn try_apply_critical_fit(
    configuration: &mut MechanicalConfiguration,
    change: &MechanicalChange,
    identity_floor: IdentityFloor,
    changed: &mut Vec<String>,
) -> Result<Option<()>, String> {
    match change {
        MechanicalChange::CriticalFit(CriticalFitChange::Add { part_id }) => {
            if part_id.is_empty() {
                return Err("A generated part must be selected for a critical fit.".into());
            }
            let highest = configuration
                .critical_fits
                .as_ref()
                .into_iter()
                .flatten()
                .filter_map(|fit| identity_index_for(&fit.id, "case-critical-fit"))
                .max()
                .unwrap_or(0);
            let fit_id = reserve_identity(
                &mut configuration.next_critical_fit_identity,
                highest,
                identity_floor.critical_fit,
                "case-critical-fit",
                "Critical fit",
            )?;
            configuration
                .critical_fits
                .get_or_insert_with(Vec::new)
                .push(MechanicalCriticalFit {
                    id: fit_id.clone(),
                    part_id: part_id.clone(),
                    label: "Critical dimension".into(),
                    from: Vec2 { x: 0.0, y: 0.0 },
                    to: Vec2 { x: 10.0, y: 0.0 },
                    tolerance: "±0.2 mm".into(),
                });
            changed.push(fit_id);
        }
        MechanicalChange::CriticalFit(CriticalFitChange::Remove { fit_id }) => {
            let removed = remove_item(
                configuration.critical_fits.as_mut(),
                |item| item.id == *fit_id,
                "The selected critical fit is no longer available.",
            )?;
            changed.push(removed.id);
        }
        MechanicalChange::CriticalFit(CriticalFitChange::SetLabel { fit_id, value }) => {
            critical_fit_mut(configuration, fit_id)?.label = value.clone();
            changed.push(fit_id.clone());
        }
        MechanicalChange::CriticalFit(CriticalFitChange::SetTolerance { fit_id, value }) => {
            critical_fit_mut(configuration, fit_id)?.tolerance = value.clone();
            changed.push(fit_id.clone());
        }
        MechanicalChange::CriticalFit(CriticalFitChange::SetPart { fit_id, part_id }) => {
            if part_id.is_empty() {
                return Err("A generated part must be selected for a critical fit.".into());
            }
            critical_fit_mut(configuration, fit_id)?.part_id = part_id.clone();
            changed.push(fit_id.clone());
        }
        MechanicalChange::CriticalFit(CriticalFitChange::SetFrom { fit_id, at }) => {
            critical_fit_mut(configuration, fit_id)?.from = *at;
            changed.push(fit_id.clone());
        }
        MechanicalChange::CriticalFit(CriticalFitChange::SetTo { fit_id, at }) => {
            critical_fit_mut(configuration, fit_id)?.to = *at;
            changed.push(fit_id.clone());
        }
        _ => return Ok(None),
    }
    Ok(Some(()))
}

fn try_apply_hardware(
    configuration: &mut MechanicalConfiguration,
    change: &MechanicalChange,
    identity_floor: IdentityFloor,
    changed: &mut Vec<String>,
) -> Result<Option<()>, String> {
    match change {
        MechanicalChange::Hardware(HardwareChange::Add {
            part_id,
            feature_id,
        }) => {
            if part_id.is_empty() || feature_id.is_empty() {
                return Err("Link the hardware to a generated mount feature.".into());
            }
            let highest = configuration
                .hardware
                .as_ref()
                .into_iter()
                .flatten()
                .filter_map(|entry| identity_index_for(&entry.id, "case-mechanical-hardware"))
                .max()
                .unwrap_or(0);
            let hardware_id = reserve_identity(
                &mut configuration.next_hardware_identity,
                highest,
                identity_floor.hardware,
                "case-mechanical-hardware",
                "Hardware",
            )?;
            configuration.hardware.get_or_insert_with(Vec::new).push(
                MechanicalHardwareSpecification {
                    id: hardware_id.clone(),
                    part_id: part_id.clone(),
                    feature_id: feature_id.clone(),
                    designation: "Socket screw".into(),
                    thread: "M2 × 0.4".into(),
                    length: 6.0,
                    quantity: 4,
                    notes: Some(String::new()),
                    tolerance: None,
                },
            );
            changed.push(hardware_id);
        }
        MechanicalChange::Hardware(HardwareChange::Remove { hardware_id }) => {
            let removed = remove_item(
                configuration.hardware.as_mut(),
                |item| item.id == *hardware_id,
                "The selected hardware entry is no longer available.",
            )?;
            changed.push(removed.id);
        }
        MechanicalChange::Hardware(HardwareChange::SetMount {
            hardware_id,
            part_id,
            feature_id,
        }) => {
            if part_id.is_empty() || feature_id.is_empty() {
                return Err("Link the hardware to a generated mount feature.".into());
            }
            let entry = hardware_mut(configuration, hardware_id)?;
            entry.part_id = part_id.clone();
            entry.feature_id = feature_id.clone();
            changed.push(hardware_id.clone());
        }
        MechanicalChange::Hardware(HardwareChange::SetText {
            hardware_id,
            field,
            value,
        }) => {
            let entry = hardware_mut(configuration, hardware_id)?;
            match field {
                MechanicalHardwareTextField::Designation => entry.designation = value.clone(),
                MechanicalHardwareTextField::Thread => entry.thread = value.clone(),
                MechanicalHardwareTextField::Tolerance => entry.tolerance = Some(value.clone()),
                MechanicalHardwareTextField::Notes => entry.notes = Some(value.clone()),
            }
            changed.push(hardware_id.clone());
        }
        MechanicalChange::Hardware(HardwareChange::SetLength { hardware_id, value }) => {
            if !value.is_finite() || *value < 0.1 {
                return Err("Hardware length must be at least 0.1 mm.".into());
            }
            let entry = hardware_mut(configuration, hardware_id)?;
            entry.length = *value;
            changed.push(hardware_id.clone());
        }
        MechanicalChange::Hardware(HardwareChange::SetQuantity { hardware_id, value }) => {
            if *value == 0 {
                return Err("Hardware quantity must be a positive whole number.".into());
            }
            let entry = hardware_mut(configuration, hardware_id)?;
            entry.quantity = *value;
            changed.push(hardware_id.clone());
        }
        _ => return Ok(None),
    }
    Ok(Some(()))
}

fn try_apply_mounts(
    configuration: &mut MechanicalConfiguration,
    change: &MechanicalChange,
    document: &ProjectDoc,
    identity_floor: IdentityFloor,
    changed: &mut Vec<String>,
) -> Result<Option<()>, String> {
    match change {
        MechanicalChange::Mount(MountChange::Add { collection }) => {
            if *collection == MountCollection::Closure && configuration.architecture.is_gasket() {
                // Gasket closures only build on eligible closure-track sites,
                // which a free-form mount at the origin never is.
                return Err("Adding closure screws is unavailable for a gasket enclosure; save the automatic closure locations and move them along the closure track.".into());
            }
            // The old first-gap search skipped ids used by the whole document. Keeping
            // those collision exclusions as the high-water mark makes the next id
            // monotonic without ever colliding with a Part or Case-body mount.
            let highest = configuration
                .mounts
                .iter()
                .chain(
                    configuration
                        .closure_mounts
                        .iter()
                        .flatten()
                        .map(|closure| &closure.mount),
                )
                .map(|mount| &mount.id)
                .chain(document.parts.iter().map(|part| &part.id))
                .filter_map(|id| identity_index_for(id, "case-mechanical-mount"))
                .max()
                .unwrap_or(0);
            let id = reserve_identity(
                &mut configuration.next_mount_identity,
                highest,
                identity_floor.mount,
                "case-mechanical-mount",
                "Mount",
            )?;
            let mount = Mount {
                id: id.clone(),
                at: Vec2 { x: 0.0, y: 0.0 },
                kind: MountKind::Hole,
                hole_diameter: 2.5,
                boss_diameter: Some(5.0),
                height: Some(5.0),
            };
            match *collection {
                MountCollection::Suspension => configuration.mounts.push(mount),
                MountCollection::Closure => {
                    let kind = new_closure_kind(configuration);
                    configuration
                        .closure_mounts
                        .get_or_insert_with(Vec::new)
                        .push(ClosureMount::new(kind, mount));
                }
            }
            changed.push(id);
        }
        MechanicalChange::Mount(MountChange::AddSuggestedClosures(suggestions)) => {
            if configuration.architecture.is_gasket() {
                return Err("Adding closure screws is unavailable for a gasket enclosure.".into());
            }
            let height = configuration.plate_to_pcb
                + configuration.pcb_thickness
                + configuration
                    .bottom_foam_thickness
                    .max(configuration.battery_height());
            let mounts = configuration.closure_mounts.get_or_insert_with(Vec::new);
            for suggestion in suggestions {
                let suggested = &suggestion.mount;
                let id = format!("auto-closure/{}", suggested.id);
                if mounts.iter().any(|closure| {
                    closure.mount.id == id
                        || closure.mount.id == suggested.id
                        || crate::geometry2d::distance(closure.mount.at, suggested.at) < 0.01
                }) {
                    continue;
                }
                let mut closure = suggestion.clone();
                closure.mount.id = id.clone();
                closure.mount.kind = MountKind::Boss;
                closure.mount.hole_diameter = 2.2;
                closure.mount.height = Some(height);
                mounts.push(closure);
                changed.push(id);
            }
            validate_mounts(mounts.iter().map(|closure| &closure.mount))?;
        }
        MechanicalChange::Mount(MountChange::SetClosurePins(pinned_ids)) => {
            if pinned_ids.iter().any(|id| id.is_empty()) {
                return Err("Pinned closure mount ids must be non-empty.".into());
            }
            let mut seen = std::collections::HashSet::with_capacity(pinned_ids.len());
            let mut deduped = Vec::with_capacity(pinned_ids.len());
            for id in pinned_ids {
                if seen.insert(id.as_str()) {
                    deduped.push(id.clone());
                }
            }
            changed.extend(deduped.iter().cloned());
            configuration.pinned_closure_mount_ids = Some(deduped);
        }
        MechanicalChange::Mount(MountChange::SetMountCollection { collection, mounts }) => {
            validate_mounts(mounts.iter())?;
            match *collection {
                MountCollection::Suspension => {
                    configuration.mounts = mounts.clone();
                }
                MountCollection::Closure => {
                    if gasket_rail_closure(configuration) {
                        let existing = configuration
                            .closure_mounts
                            .iter()
                            .flatten()
                            .map(|closure| closure.mount.id.as_str())
                            .collect::<std::collections::HashSet<_>>();
                        if mounts
                            .iter()
                            .any(|mount| !existing.contains(mount.id.as_str()))
                        {
                            return Err(
                                "Adding magnet or rail closures is unavailable for a gasket enclosure."
                                    .into(),
                            );
                        }
                    }
                    let kind = new_closure_kind(configuration);
                    let saved = configuration.closure_mounts.take().unwrap_or_default();
                    let closures = mounts
                        .iter()
                        .map(
                            |mount| match saved.iter().find(|c| c.mount.id == mount.id) {
                                Some(existing) => ClosureMount {
                                    mount: mount.clone(),
                                    ..existing.clone()
                                },
                                None => ClosureMount::new(kind, mount.clone()),
                            },
                        )
                        .collect();
                    configuration.closure_mounts = Some(closures);
                    prune_closure_pins(configuration);
                }
            }
        }
        MechanicalChange::Mount(MountChange::SetSuspensionMounts(mounts)) => {
            validate_mounts(mounts.iter())?;
            configuration.mounts = mounts.clone();
        }
        MechanicalChange::Mount(MountChange::SetClosureMounts(closures)) => {
            validate_mounts(closures.iter().map(|c| &c.mount))?;
            configuration.closure_mounts = Some(closures.clone());
            prune_closure_pins(configuration);
        }
        MechanicalChange::Mount(MountChange::AdoptClosurePositions(mounts)) => {
            if !configuration.architecture.is_gasket() {
                return Err("Closure positions can only be adopted for an internal gasket.".into());
            }
            validate_mounts(mounts.iter().map(|closure| &closure.mount))?;
            configuration.closure_mounts = Some(mounts.clone());
            prune_closure_pins(configuration);
        }
        MechanicalChange::Mount(MountChange::SetHoleDiameter {
            collection,
            mount_id,
            value,
        }) => {
            let mount = mount_mut(configuration, *collection, mount_id)?;
            mount.hole_diameter = *value;
            validate_mounts(std::slice::from_ref(mount))?;
            changed.push(mount_id.clone());
        }
        MechanicalChange::Mount(MountChange::SetBossDiameter {
            collection,
            mount_id,
            value,
        }) => {
            let mount = mount_mut(configuration, *collection, mount_id)?;
            mount.boss_diameter = Some(*value);
            validate_mounts(std::slice::from_ref(mount))?;
            changed.push(mount_id.clone());
        }
        MechanicalChange::Mount(MountChange::SetBossHeight {
            collection,
            mount_id,
            value,
        }) => {
            let mount = mount_mut(configuration, *collection, mount_id)?;
            if mount.kind == MountKind::Boss {
                mount.height = Some(*value);
            }
            validate_mounts(std::slice::from_ref(mount))?;
            changed.push(mount_id.clone());
        }
        MechanicalChange::Mount(MountChange::SetPosition {
            collection,
            mount_id,
            at,
        }) => {
            if mount_id.is_empty() || !coordinate_is_valid(at.x) || !coordinate_is_valid(at.y) {
                return Err("Mount positions must be finite and within ±1,000,000 mm.".into());
            }
            let mount = mount_mut(configuration, *collection, mount_id)?;
            mount.at = *at;
            changed.push(mount_id.clone());
        }
        MechanicalChange::Mount(MountChange::SetKind {
            collection,
            mount_id,
            kind,
        }) => {
            let mount = mount_mut(configuration, *collection, mount_id)?;
            mount.kind = kind.clone();
            changed.push(mount_id.clone());
        }
        MechanicalChange::Mount(MountChange::Remove {
            collection,
            mount_id,
        }) => {
            if mount_id.is_empty() {
                return Err(MOUNT_UNAVAILABLE.into());
            }
            let removed = match *collection {
                MountCollection::Suspension => {
                    if configuration.architecture.is_gasket() {
                        return Err("Suspension mounts are unavailable for a gasket mount.".into());
                    }
                    remove_item(
                        Some(&mut configuration.mounts),
                        |mount| mount.id == *mount_id,
                        MOUNT_UNAVAILABLE,
                    )?
                }
                MountCollection::Closure => {
                    let removed = remove_item(
                        configuration.closure_mounts.as_mut(),
                        |closure| closure.mount.id == *mount_id,
                        MOUNT_UNAVAILABLE,
                    )?
                    .mount;
                    prune_closure_pins(configuration);
                    removed
                }
            };
            changed.push(removed.id);
        }
        _ => return Ok(None),
    }
    Ok(Some(()))
}

fn prune_closure_pins(configuration: &mut MechanicalConfiguration) {
    let Some(pinned) = configuration.pinned_closure_mount_ids.as_mut() else {
        return;
    };
    let live: std::collections::HashSet<&str> = configuration
        .closure_mounts
        .iter()
        .flatten()
        .map(|closure| closure.mount.id.as_str())
        .collect();
    pinned.retain(|id| live.contains(id.as_str()));
}
