//! One exhaustive classification of what a mechanical change does to derived state.

use boardstudio_model::mechanical::change::{
    BatteryChange, GasketSupportChange, MechanicalChange, MechanicalDimension, MountChange,
    MountCollection, OpeningChange, PartMountingChange, ProcessChange, ProfileChange,
};

use crate::model::MechanicalFeatureKind;

/// What one mechanical change does to derived state.
///
/// Process normalization, generated-closure projection, outline invalidation,
/// battery configuration, closure initialization, Auto suspension
/// materialization and pair persistence classify the same variants along
/// different axes. One exhaustive table answers all of them so the
/// classifications cannot drift apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ChangeMetadata {
    /// The layer processes are normalized after the change applies. Most
    /// settings edits normalize processes without moving generated holes,
    /// while geometry edits move holes without touching processes.
    pub normalizes_processes: bool,
    /// The change can create, move or remove generated clearance geometry.
    ///
    /// Only the clearance dimension changes a generated closure-hole
    /// diameter, so it is the one `SetDimension` field that projects. The
    /// pair lifecycle always projects: linking, unlinking and the per-feature
    /// localize/omit/rejoin actions move mounts, closure mounts, openings and
    /// gasket supports into and out of each half's ordinary configuration.
    pub requires_projection: bool,
    /// The change invalidates the outline cache: every projecting change,
    /// plus any `SetArchitecture`, which can place (entering PCB gasket) or
    /// remove (leaving it, Decision 1) outline-relevant gasket-tab parts. The
    /// direction needs the before-configuration, which this classifier does
    /// not see, so every architecture edit invalidates.
    pub affects_outline: bool,
    /// Effective inputs resolve the battery placement before the change
    /// applies, because the change edits an enabled battery.
    pub configures_battery: bool,
    /// The change may initialize absent closure mounts from a supplied
    /// template. Part mounting edits and process presets never do.
    pub initializes_closures: bool,
    /// The change edits an Auto suspension mount, so the read-time Auto
    /// suspension mounts materialize before it applies.
    pub materializes_auto_suspension: bool,
    /// An empty Auto suspension list refills after the change applies. The
    /// changes that explicitly set or remove suspension mounts keep it empty.
    pub refills_auto_suspension: bool,
    /// The change edits document parts without touching the stored
    /// configuration, so its pushed part id - not configuration equality -
    /// decides the no-op.
    pub touches_parts_only: bool,
    /// Normalization reconciles the screw-closure insert installation, which
    /// follows the top-case process: only a method change or a `plate` /
    /// `top-case` process change affects it. A gasket `SetArchitecture`
    /// carries the user's explicit closure-hardware choice and must never
    /// clobber it.
    pub reconciles_installation: bool,
    /// The change edits a layer process directly, so a preview never reports
    /// the resulting process difference as a dependent normalization.
    pub direct_process_edit: bool,
    /// The pair-owned domain the change authors on a paired half.
    pub pair_sync: PairSyncScope,
}

/// The pair-owned domain one change authors, so pair persistence can sync only
/// that domain instead of scanning all five feature kinds for unrelated edits.
///
/// The scope names the domain the change itself authors. Derived side effects
/// are signaled by the other metadata fields and widen what a consumer syncs:
/// `normalizes_processes` can rewrite `part_processes` (shared construction),
/// Auto suspension materialization and refill write suspension mounts, and
/// closure initialization writes closure mounts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PairSyncScope {
    /// The change authors only member-local state.
    None,
    /// The change authors the pair's shared construction subset.
    SharedConstruction,
    /// The change authors features of one kind.
    Feature(MechanicalFeatureKind),
    /// Lifecycle changes rewrite the whole configuration or pair ownership.
    Full,
}

const BASE: ChangeMetadata = ChangeMetadata {
    normalizes_processes: false,
    requires_projection: false,
    affects_outline: false,
    configures_battery: false,
    initializes_closures: true,
    materializes_auto_suspension: false,
    refills_auto_suspension: true,
    touches_parts_only: false,
    reconciles_installation: false,
    direct_process_edit: false,
    pair_sync: PairSyncScope::None,
};

/// The base metadata for a change that normalizes processes and/or projects.
const fn effects(normalizes_processes: bool, requires_projection: bool) -> ChangeMetadata {
    ChangeMetadata {
        normalizes_processes,
        requires_projection,
        affects_outline: requires_projection,
        ..BASE
    }
}

fn mount_kind(collection: &MountCollection) -> MechanicalFeatureKind {
    match collection {
        MountCollection::Suspension => MechanicalFeatureKind::Mount,
        MountCollection::Closure => MechanicalFeatureKind::ClosureMount,
    }
}

fn is_installation_process(part_id: &str) -> bool {
    matches!(part_id, "plate" | "top-case")
}

pub(super) fn change_metadata(change: &MechanicalChange) -> ChangeMetadata {
    use PairSyncScope::{Feature, Full, SharedConstruction};
    match change {
        MechanicalChange::Enable
        | MechanicalChange::Disable
        | MechanicalChange::ResetToDefaults
        | MechanicalChange::InitializeClosures
        | MechanicalChange::Pair(_) => ChangeMetadata {
            pair_sync: Full,
            ..effects(true, true)
        },
        MechanicalChange::SetMethod(_) => ChangeMetadata {
            reconciles_installation: true,
            pair_sync: SharedConstruction,
            ..effects(true, false)
        },
        MechanicalChange::SetArchitecture(_) => ChangeMetadata {
            affects_outline: true,
            pair_sync: SharedConstruction,
            ..effects(true, false)
        },
        MechanicalChange::SetAttachments(_) | MechanicalChange::SetExteriorProfile(_) => {
            ChangeMetadata {
                pair_sync: SharedConstruction,
                ..effects(true, false)
            }
        }
        MechanicalChange::SetDimension { field, .. } => {
            let projects = match field {
                MechanicalDimension::Clearance => true,
                MechanicalDimension::PlateThickness
                | MechanicalDimension::PlateFoamThickness
                | MechanicalDimension::PcbThickness
                | MechanicalDimension::BottomFoamThickness
                | MechanicalDimension::BottomThickness
                | MechanicalDimension::WallThickness
                | MechanicalDimension::OpeningAllowance => false,
            };
            ChangeMetadata {
                pair_sync: SharedConstruction,
                ..effects(true, projects)
            }
        }
        MechanicalChange::SetStabilizerKind(_)
        | MechanicalChange::CriticalFit(_)
        | MechanicalChange::Hardware(_) => BASE,
        MechanicalChange::Battery(battery) => ChangeMetadata {
            configures_battery: match battery {
                BatteryChange::SetEnabled(_) => false,
                BatteryChange::SetPlacementMode(_)
                | BatteryChange::SetPreset(_)
                | BatteryChange::AutoPlace
                | BatteryChange::SetRecessInWedge(_)
                | BatteryChange::SetFollowUnderside(_)
                | BatteryChange::SetRecessInFloor(_)
                | BatteryChange::SetSize(_)
                | BatteryChange::SetCableWidth(_)
                | BatteryChange::SetPosition(_)
                | BatteryChange::SetCableExit(_)
                | BatteryChange::SetAngle(_)
                | BatteryChange::SetPlacement { .. } => true,
            },
            initializes_closures: false,
            ..BASE
        },
        MechanicalChange::Mount(mount) => mount_metadata(mount),
        MechanicalChange::Opening(
            OpeningChange::Add
            | OpeningChange::Remove { .. }
            | OpeningChange::AddVertex { .. }
            | OpeningChange::RemoveVertex { .. }
            | OpeningChange::SetBottomZ { .. }
            | OpeningChange::SetHeight { .. }
            | OpeningChange::SetVertexPosition { .. },
        ) => ChangeMetadata {
            pair_sync: Feature(MechanicalFeatureKind::Opening),
            ..effects(false, true)
        },
        MechanicalChange::GasketSupport(support) => {
            let geometry = match support {
                GasketSupportChange::SetPlacement { .. } | GasketSupportChange::Reset => true,
                GasketSupportChange::SetLength { .. }
                | GasketSupportChange::SetWidth { .. }
                | GasketSupportChange::Unlink { .. } => false,
            };
            ChangeMetadata {
                pair_sync: Feature(MechanicalFeatureKind::GasketSupport),
                ..effects(!geometry, geometry)
            }
        }
        MechanicalChange::MagneticRail(_) => ChangeMetadata {
            pair_sync: Feature(MechanicalFeatureKind::MagneticRail),
            ..effects(false, true)
        },
        MechanicalChange::Process(process) => {
            let (initializes_closures, reconciles_installation) = match process {
                ProcessChange::SetPreset { part_id, .. } => {
                    (false, is_installation_process(part_id))
                }
                ProcessChange::SetMethod { part_id, .. }
                | ProcessChange::SetMaterial { part_id, .. }
                | ProcessChange::RemoveOverride { part_id } => {
                    (true, is_installation_process(part_id))
                }
                ProcessChange::AddOverride { .. } | ProcessChange::SetThickness { .. } => {
                    (true, false)
                }
            };
            ChangeMetadata {
                initializes_closures,
                reconciles_installation,
                direct_process_edit: true,
                pair_sync: SharedConstruction,
                ..effects(true, false)
            }
        }
        MechanicalChange::Profile(profile) => ChangeMetadata {
            // Changing the switch family rewrites the shared plate-to-PCB gap;
            // every other profile edit is member-local.
            pair_sync: match profile {
                ProfileChange::SetSwitchFamily { .. } => SharedConstruction,
                ProfileChange::AssignSwitch { .. }
                | ProfileChange::AssignStabilizer { .. }
                | ProfileChange::AssignImportedGeometry { .. }
                | ProfileChange::Update(_)
                | ProfileChange::Remove { .. } => PairSyncScope::None,
            },
            ..effects(true, true)
        },
        MechanicalChange::PartMounting(mounting) => ChangeMetadata {
            initializes_closures: false,
            touches_parts_only: match mounting {
                PartMountingChange::SetAutoPortEnabled { .. } => false,
                PartMountingChange::SetSocket { .. } | PartMountingChange::SetStackedOn { .. } => {
                    true
                }
            },
            ..BASE
        },
    }
}

fn mount_metadata(mount: &MountChange) -> ChangeMetadata {
    use PairSyncScope::Feature;
    let closure = Feature(MechanicalFeatureKind::ClosureMount);
    match mount {
        MountChange::Add { collection }
        | MountChange::SetKind { collection, .. }
        | MountChange::SetHoleDiameter { collection, .. }
        | MountChange::SetBossDiameter { collection, .. }
        | MountChange::SetBossHeight { collection, .. } => ChangeMetadata {
            materializes_auto_suspension: *collection == MountCollection::Suspension,
            pair_sync: Feature(mount_kind(collection)),
            ..effects(true, true)
        },
        MountChange::SetPosition { collection, .. } => ChangeMetadata {
            materializes_auto_suspension: *collection == MountCollection::Suspension,
            pair_sync: Feature(mount_kind(collection)),
            ..effects(false, true)
        },
        MountChange::Remove { collection, .. } => ChangeMetadata {
            materializes_auto_suspension: *collection == MountCollection::Suspension,
            refills_auto_suspension: *collection != MountCollection::Suspension,
            pair_sync: Feature(mount_kind(collection)),
            ..effects(true, true)
        },
        // Setting the whole suspension list is explicit, so an emptied Auto list
        // stays empty and does not implicitly initialize absent closures.
        MountChange::SetSuspensionMounts(_) => ChangeMetadata {
            initializes_closures: false,
            refills_auto_suspension: false,
            pair_sync: Feature(MechanicalFeatureKind::Mount),
            ..effects(true, true)
        },
        MountChange::SetClosureMounts(_)
        | MountChange::AddSuggestedClosures(_)
        | MountChange::AdoptClosurePositions(_) => ChangeMetadata {
            pair_sync: closure,
            ..effects(true, true)
        },
        // Pins are a member-local list beside the closure mounts and must never
        // implicitly initialize absent closures.
        MountChange::SetClosurePins(_) => ChangeMetadata {
            initializes_closures: false,
            ..BASE
        },
    }
}
