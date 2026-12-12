//! Mounts, closure mounts and hardware, and critical-fit changes.
use super::super::identity::{IdentityFloor, identity_index_for, reserve_identity};
use super::super::processes::{critical_fit_mut, hardware_mut};
use super::super::validation::closure_hardware_mut;
use super::super::validation::{
    coordinate_is_valid, find_item_mut, validate_dimension, validate_mounts,
};
use super::types::{MOUNT_UNAVAILABLE, remove_item};
use crate::model::*;
use boardstudio_model::mechanical::change::{
    MechanicalChange, MechanicalCriticalFitTextField, MechanicalDimension,
    MechanicalHardwareTextField, MechanicalMountCollection,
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
    collection: MechanicalMountCollection,
    id: &str,
) -> Result<&'a mut Mount, String> {
    match collection {
        MechanicalMountCollection::Suspension => find_item_mut(
            &mut configuration.mounts,
            |mount| mount.id == id,
            MOUNT_UNAVAILABLE,
        ),
        MechanicalMountCollection::Closure => find_item_mut(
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
    if let Some(()) = try_apply_closure_hardware(configuration, change)? {
        return Ok(Some(()));
    }
    if let Some(()) = try_apply_critical_fit(configuration, change, identity_floor, changed)? {
        return Ok(Some(()));
    }
    if let Some(()) = try_apply_hardware(configuration, change, identity_floor, changed)? {
        return Ok(Some(()));
    }
    try_apply_mounts(configuration, change, document, identity_floor, changed)
}

fn try_apply_closure_hardware(
    configuration: &mut MechanicalConfiguration,
    change: &MechanicalChange,
) -> Result<Option<()>, String> {
    match change {
        MechanicalChange::SetClosureInsertPreset(id) => {
            let hardware = closure_hardware_mut(configuration)?;
            *hardware = hardware.with_insert_preset(id)?;
        }
        MechanicalChange::SetClosureDrive(drive) => {
            closure_hardware_mut(configuration)?.drive = drive.clone();
        }
        MechanicalChange::SetClosureInstallation(installation) => {
            closure_hardware_mut(configuration)?.installation = installation.clone();
        }
        MechanicalChange::SetClosureFixedLength(length) => {
            let hardware = closure_hardware_mut(configuration)?;
            if let Some(length) = length
                && (!length.is_finite()
                    || *length <= 0.0
                    || !hardware.screw_lengths.contains(length))
            {
                return Err(
                    "Choose an available positive screw length or automatic length.".into(),
                );
            }
            hardware.fixed_length = *length;
        }
        MechanicalChange::SetClosureThread(thread) => {
            if thread.trim().is_empty() {
                return Err("The closure thread designation must not be empty.".into());
            }
            closure_hardware_mut(configuration)?.thread = thread.trim().to_owned();
        }
        MechanicalChange::SetClosureScrewLengths(lengths) => {
            if lengths.is_empty()
                || lengths
                    .iter()
                    .any(|length| !length.is_finite() || *length <= 0.0)
            {
                return Err("Enter positive lengths separated by commas.".into());
            }
            let hardware = closure_hardware_mut(configuration)?;
            hardware.screw_lengths = lengths.clone();
            if hardware
                .fixed_length
                .is_some_and(|fixed| !hardware.screw_lengths.contains(&fixed))
            {
                hardware.fixed_length = None;
            }
        }
        MechanicalChange::SetClosureHeadProfile(profile) => {
            closure_hardware_mut(configuration)?.head_profile = profile.clone();
        }
        MechanicalChange::SetClosureLengthDatum(datum) => {
            closure_hardware_mut(configuration)?.length_datum = datum.clone();
        }
        _ => return Ok(None),
    }
    Ok(Some(()))
}

fn try_apply_critical_fit(
    configuration: &mut MechanicalConfiguration,
    change: &MechanicalChange,
    identity_floor: IdentityFloor,
    changed: &mut Vec<String>,
) -> Result<Option<()>, String> {
    match change {
        MechanicalChange::AddCriticalFit { part_id } => {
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
        MechanicalChange::RemoveCriticalFit { fit_id } => {
            let removed = remove_item(
                configuration.critical_fits.as_mut(),
                |item| item.id == *fit_id,
                "The selected critical fit is no longer available.",
            )?;
            changed.push(removed.id);
        }
        MechanicalChange::SetCriticalFitText {
            fit_id,
            field,
            value,
        } => {
            let fit = critical_fit_mut(configuration, fit_id)?;
            match field {
                MechanicalCriticalFitTextField::Label => fit.label = value.clone(),
                MechanicalCriticalFitTextField::Tolerance => fit.tolerance = value.clone(),
            }
            changed.push(fit_id.clone());
        }
        MechanicalChange::SetCriticalFitPart { fit_id, part_id } => {
            if part_id.is_empty() {
                return Err("A generated part must be selected for a critical fit.".into());
            }
            critical_fit_mut(configuration, fit_id)?.part_id = part_id.clone();
            changed.push(fit_id.clone());
        }
        MechanicalChange::SetCriticalFitPoint {
            fit_id,
            field,
            value,
        } => {
            let endpoint: fn(&mut MechanicalCriticalFit) -> &mut f64 = match field {
                MechanicalDimension::CriticalFitFromX => |fit| &mut fit.from.x,
                MechanicalDimension::CriticalFitFromY => |fit| &mut fit.from.y,
                MechanicalDimension::CriticalFitToX => |fit| &mut fit.to.x,
                MechanicalDimension::CriticalFitToY => |fit| &mut fit.to.y,
                _ => return Err("The selected critical-fit endpoint is unavailable.".into()),
            };
            validate_dimension(*field, *value)?;
            *endpoint(critical_fit_mut(configuration, fit_id)?) = *value;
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
        MechanicalChange::AddHardware {
            part_id,
            feature_id,
        } => {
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
        MechanicalChange::RemoveHardware { hardware_id } => {
            let removed = remove_item(
                configuration.hardware.as_mut(),
                |item| item.id == *hardware_id,
                "The selected hardware entry is no longer available.",
            )?;
            changed.push(removed.id);
        }
        MechanicalChange::SetHardwareMount {
            hardware_id,
            part_id,
            feature_id,
        } => {
            if part_id.is_empty() || feature_id.is_empty() {
                return Err("Link the hardware to a generated mount feature.".into());
            }
            let entry = hardware_mut(configuration, hardware_id)?;
            entry.part_id = part_id.clone();
            entry.feature_id = feature_id.clone();
            changed.push(hardware_id.clone());
        }
        MechanicalChange::SetHardwareText {
            hardware_id,
            field,
            value,
        } => {
            let entry = hardware_mut(configuration, hardware_id)?;
            match field {
                MechanicalHardwareTextField::Designation => entry.designation = value.clone(),
                MechanicalHardwareTextField::Thread => entry.thread = value.clone(),
                MechanicalHardwareTextField::Tolerance => entry.tolerance = Some(value.clone()),
                MechanicalHardwareTextField::Notes => entry.notes = Some(value.clone()),
            }
            changed.push(hardware_id.clone());
        }
        MechanicalChange::SetHardwareDimension {
            hardware_id,
            field,
            value,
        } => {
            let entry = hardware_mut(configuration, hardware_id)?;
            if !matches!(
                field,
                MechanicalDimension::HardwareLength | MechanicalDimension::HardwareQuantity
            ) {
                return Err("The selected hardware dimension is unavailable.".into());
            }
            validate_dimension(*field, *value)?;
            if *field == MechanicalDimension::HardwareLength {
                entry.length = *value;
            } else {
                entry.quantity = *value as u32;
            }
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
        MechanicalChange::AddMount { collection } => {
            if *collection == MechanicalMountCollection::Closure
                && configuration.architecture.is_gasket()
            {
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
            match collection {
                MechanicalMountCollection::Suspension => configuration.mounts.push(mount),
                MechanicalMountCollection::Closure => {
                    let kind = new_closure_kind(configuration);
                    configuration
                        .closure_mounts
                        .get_or_insert_with(Vec::new)
                        .push(ClosureMount::new(kind, mount));
                }
            }
            changed.push(id);
        }
        MechanicalChange::AddSuggestedClosureMounts(suggestions) => {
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
        MechanicalChange::SetClosureMountPins { pinned_ids } => {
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
        MechanicalChange::SetMountCollection { collection, mounts } => {
            validate_mounts(mounts.iter())?;
            match collection {
                MechanicalMountCollection::Suspension => {
                    configuration.mounts = mounts.clone();
                }
                MechanicalMountCollection::Closure => {
                    // Magnetic rails are carved from the gasket ring and cannot
                    // take free-form ids; magnet pockets and screw closures are
                    // ordinary editable collections.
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
                    // Entries keep their saved kind and region by id; new
                    // entries take the active architecture's closure kind.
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
        MechanicalChange::AdoptClosurePositions(mounts) => {
            if !configuration.architecture.is_gasket() {
                return Err("Closure positions can only be adopted for an internal gasket.".into());
            }
            validate_mounts(mounts.iter().map(|closure| &closure.mount))?;
            configuration.closure_mounts = Some(mounts.clone());
            prune_closure_pins(configuration);
        }
        MechanicalChange::SetMountDimension {
            collection,
            mount_id,
            field,
            value,
        } => {
            validate_dimension(*field, *value)?;
            let mount = mount_mut(configuration, *collection, mount_id)?;
            match field {
                MechanicalDimension::MountPositionX => mount.at.x = *value,
                MechanicalDimension::MountPositionY => mount.at.y = *value,
                MechanicalDimension::MountHoleDiameter => mount.hole_diameter = *value,
                MechanicalDimension::MountBossDiameter => mount.boss_diameter = Some(*value),
                MechanicalDimension::MountBossHeight if mount.kind == MountKind::Boss => {
                    mount.height = Some(*value)
                }
                _ => return Err("The selected mount dimension is unavailable.".into()),
            }
            validate_mounts(std::slice::from_ref(mount))?;
            changed.push(mount_id.clone());
        }
        MechanicalChange::SetMountPosition {
            collection,
            mount_id,
            at,
        } => {
            if mount_id.is_empty() || !coordinate_is_valid(at.x) || !coordinate_is_valid(at.y) {
                return Err("Mount positions must be finite and within ±1,000,000 mm.".into());
            }
            let mount = mount_mut(configuration, *collection, mount_id)?;
            mount.at = *at;
            changed.push(mount_id.clone());
        }
        MechanicalChange::SetMountKind {
            collection,
            mount_id,
            kind,
        } => {
            let mount = mount_mut(configuration, *collection, mount_id)?;
            mount.kind = kind.clone();
            changed.push(mount_id.clone());
        }
        MechanicalChange::RemoveMount {
            collection,
            mount_id,
        } => {
            if mount_id.is_empty() {
                return Err(MOUNT_UNAVAILABLE.into());
            }
            let removed = match collection {
                MechanicalMountCollection::Suspension => {
                    if configuration.architecture.is_gasket() {
                        return Err("Suspension mounts are unavailable for a gasket mount.".into());
                    }
                    remove_item(
                        Some(&mut configuration.mounts),
                        |mount| mount.id == *mount_id,
                        MOUNT_UNAVAILABLE,
                    )?
                }
                MechanicalMountCollection::Closure => {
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
