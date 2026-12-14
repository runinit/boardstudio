use super::metadata::{ChangeMetadata, PairSyncScope, change_metadata};
use super::*;
use crate::mechanical::change::{
    BatteryChange, GasketSupportChange, HardwareChange, MechanicalDimension, MountChange,
    MountCollection, OpeningChange, PartMountingChange, ProcessChange, ProfileChange,
};
use crate::model::{MechanicalFeatureKind, MechanicalSwitchFamily, PlateMethod, Vec2};
use crate::test_support::{edit_configuration, mounting_hole_template, switch_document};

/// Every flag false, initialization and suspension refill allowed, no pair scope.
const LOCAL: ChangeMetadata = ChangeMetadata {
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

const SETTINGS: ChangeMetadata = ChangeMetadata {
    normalizes_processes: true,
    ..LOCAL
};

const PROJECTING: ChangeMetadata = ChangeMetadata {
    requires_projection: true,
    affects_outline: true,
    ..LOCAL
};

const BOTH: ChangeMetadata = ChangeMetadata {
    normalizes_processes: true,
    requires_projection: true,
    affects_outline: true,
    ..LOCAL
};

#[test]
fn change_metadata_classifies_every_domain() {
    let feature = |kind| PairSyncScope::Feature(kind);
    let cases = [
        (
            MechanicalChange::Battery(BatteryChange::SetPreset(None)),
            ChangeMetadata {
                configures_battery: true,
                initializes_closures: false,
                ..LOCAL
            },
        ),
        (
            MechanicalChange::Battery(BatteryChange::SetEnabled(true)),
            ChangeMetadata {
                initializes_closures: false,
                ..LOCAL
            },
        ),
        (
            MechanicalChange::Battery(BatteryChange::SetPlacement {
                at: Vec2 { x: 0.0, y: 0.0 },
                cable_exit: Vec2 { x: 1.0, y: 0.0 },
                angle_deg: Some(0.0),
            }),
            ChangeMetadata {
                configures_battery: true,
                initializes_closures: false,
                ..LOCAL
            },
        ),
        (
            MechanicalChange::ResetToDefaults,
            ChangeMetadata {
                pair_sync: PairSyncScope::Full,
                ..BOTH
            },
        ),
        (
            MechanicalChange::Pair(PairChange::Unlink {
                instance_id: "left".into(),
            }),
            ChangeMetadata {
                pair_sync: PairSyncScope::Full,
                ..BOTH
            },
        ),
        (
            MechanicalChange::Opening(OpeningChange::Add),
            ChangeMetadata {
                pair_sync: feature(MechanicalFeatureKind::Opening),
                ..PROJECTING
            },
        ),
        (
            MechanicalChange::Mount(MountChange::Remove {
                collection: MountCollection::Suspension,
                mount_id: "m".into(),
            }),
            ChangeMetadata {
                materializes_auto_suspension: true,
                refills_auto_suspension: false,
                pair_sync: feature(MechanicalFeatureKind::Mount),
                ..BOTH
            },
        ),
        (
            MechanicalChange::Mount(MountChange::SetPosition {
                collection: MountCollection::Closure,
                mount_id: "c".into(),
                at: Vec2 { x: 0.0, y: 0.0 },
            }),
            ChangeMetadata {
                pair_sync: feature(MechanicalFeatureKind::ClosureMount),
                ..PROJECTING
            },
        ),
        (
            MechanicalChange::Mount(MountChange::SetSuspensionMounts(vec![])),
            ChangeMetadata {
                initializes_closures: false,
                refills_auto_suspension: false,
                pair_sync: feature(MechanicalFeatureKind::Mount),
                ..BOTH
            },
        ),
        (
            MechanicalChange::Mount(MountChange::SetClosurePins(vec![])),
            ChangeMetadata {
                initializes_closures: false,
                ..LOCAL
            },
        ),
        (
            MechanicalChange::GasketSupport(GasketSupportChange::Reset),
            ChangeMetadata {
                pair_sync: feature(MechanicalFeatureKind::GasketSupport),
                ..PROJECTING
            },
        ),
        (
            MechanicalChange::SetDimension {
                field: MechanicalDimension::Clearance,
                value: 0.2,
            },
            ChangeMetadata {
                pair_sync: PairSyncScope::SharedConstruction,
                ..BOTH
            },
        ),
        (
            MechanicalChange::SetDimension {
                field: MechanicalDimension::WallThickness,
                value: 2.0,
            },
            ChangeMetadata {
                pair_sync: PairSyncScope::SharedConstruction,
                ..SETTINGS
            },
        ),
        (
            MechanicalChange::SetMethod(PlateMethod::Cnc),
            ChangeMetadata {
                reconciles_installation: true,
                pair_sync: PairSyncScope::SharedConstruction,
                ..SETTINGS
            },
        ),
        (
            MechanicalChange::SetArchitecture(EnclosureArchitecture::plate_tab_gasket_default()),
            ChangeMetadata {
                affects_outline: true,
                pair_sync: PairSyncScope::SharedConstruction,
                ..SETTINGS
            },
        ),
        (
            MechanicalChange::Process(ProcessChange::SetPreset {
                part_id: "top-case".into(),
                profile: ManufacturingProcessProfile::Jlc3dpFdm,
            }),
            ChangeMetadata {
                initializes_closures: false,
                reconciles_installation: true,
                direct_process_edit: true,
                pair_sync: PairSyncScope::SharedConstruction,
                ..SETTINGS
            },
        ),
        (
            MechanicalChange::Process(ProcessChange::SetMaterial {
                part_id: "bottom".into(),
                material: "aluminum".into(),
            }),
            ChangeMetadata {
                direct_process_edit: true,
                pair_sync: PairSyncScope::SharedConstruction,
                ..SETTINGS
            },
        ),
        (
            MechanicalChange::Profile(ProfileChange::SetSwitchFamily {
                definition_id: "switch".into(),
                family: MechanicalSwitchFamily::Mx,
            }),
            ChangeMetadata {
                pair_sync: PairSyncScope::SharedConstruction,
                ..BOTH
            },
        ),
        (
            MechanicalChange::Profile(ProfileChange::Remove {
                definition_id: "switch".into(),
            }),
            BOTH,
        ),
        (
            MechanicalChange::PartMounting(PartMountingChange::SetSocket {
                part_id: "part".into(),
                socket: None,
            }),
            ChangeMetadata {
                initializes_closures: false,
                touches_parts_only: true,
                ..LOCAL
            },
        ),
        (
            MechanicalChange::PartMounting(PartMountingChange::SetAutoPortEnabled {
                part_id: "part".into(),
                enabled: false,
            }),
            ChangeMetadata {
                initializes_closures: false,
                ..LOCAL
            },
        ),
        (
            MechanicalChange::Hardware(HardwareChange::SetQuantity {
                hardware_id: "h".into(),
                value: 2,
            }),
            LOCAL,
        ),
    ];
    for (change, expected) in cases {
        assert_eq!(change_metadata(&change), expected, "{change:?}");
    }
}

#[test]
fn hardware_quantity_rejects_zero() {
    let mut doc = switch_document(vec![], vec![]);
    doc.mechanical = Some(edit_configuration());
    let edit = |change| MechanicalEdit {
        target: MechanicalTarget::Board {
            board_id: "board".into(),
        },
        change,
        mounting_hole: Some(Box::new(mounting_hole_template())),
    };
    apply(
        &mut doc,
        &[],
        &edit(MechanicalChange::Hardware(HardwareChange::Add {
            part_id: "plate".into(),
            feature_id: "feature".into(),
        })),
    )
    .expect("hardware added");
    let snapshot = doc.clone();
    let error = apply(
        &mut doc,
        &[],
        &edit(MechanicalChange::Hardware(HardwareChange::SetQuantity {
            hardware_id: "case-mechanical-hardware-1".into(),
            value: 0,
        })),
    )
    .expect_err("zero quantity must be rejected");
    assert_eq!(error, "Hardware quantity must be a positive whole number.");
    assert_eq!(doc, snapshot);
}
