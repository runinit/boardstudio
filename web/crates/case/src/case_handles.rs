//! Case edit handle geometry and projection.

use crate::case_gesture_math::MountMoveConstraints;
use boardstudio_core_kernel::case::readers::BodyDetails;
use boardstudio_core_mechanical::mechanical::battery_local_frame;
use boardstudio_core_mechanical::mechanical::change::MountCollection as Collection;
use boardstudio_core_mechanical::mechanical::keepouts::mount_radius;
use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::{
    BATTERY_ITEM_ID, PlacementDraft, PlacementEvaluation, PlacementGeometry, PlacementItem,
};
use boardstudio_model::model::{
    BodyRole, CaseClosureSpec, EnclosureArchitecture, FeatureSemantic, MechanicalAssembly,
    MechanicalBattery, MechanicalConfiguration, MechanicalGasketSupport, Mount,
    ResolvedMagneticRail,
};
use boardstudio_web_runtime::case_generation_lifecycle::CadScene;

#[derive(Clone, Debug, PartialEq)]
pub struct ViewerHandle {
    pub id: String,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub tangent_x: f32,
    pub tangent_y: f32,
    pub normal_x: f32,
    pub normal_y: f32,
    pub length: f32,
    pub invalid: bool,
    pub target: ViewerHandleTarget,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ViewerHandleTarget {
    Gasket { support_id: String },
    Mount { owner: Collection, mount_id: String },
    MagneticRail { rail_id: String },
    Battery,
    BatteryRotate,
}

const BATTERY_HANDLE_ID: &str = "case-battery";
pub const BATTERY_ROTATE_HANDLE_ID: &str = "case-battery-rotate";

/// One bar handle at `at` with tangent/normal orientation and `length`.
fn bar_handle(
    id: String,
    at: (f32, f32, f32),
    tangent: (f32, f32),
    normal: (f32, f32),
    length: f32,
    invalid: bool,
    target: ViewerHandleTarget,
) -> ViewerHandle {
    ViewerHandle {
        id,
        x: at.0,
        y: at.1,
        z: at.2,
        tangent_x: tangent.0,
        tangent_y: tangent.1,
        normal_x: normal.0,
        normal_y: normal.1,
        length,
        invalid,
        target,
    }
}

pub(super) fn project_handles(
    scene: &CadScene,
    gaskets_editable: bool,
    configuration: Option<&MechanicalConfiguration>,
) -> Vec<ViewerHandle> {
    if !scene.is_exact() || scene.prepared.revision != scene.snapshot.document.revision {
        return Vec::new();
    }

    let mut handles = Vec::new();
    if gaskets_editable && let Some(assembly) = scene.mechanical.as_ref() {
        let z = gasket_handle_z(assembly);
        handles.extend(
            assembly
                .gasket_supports
                .iter()
                .map(|support| gasket_handle(support, z)),
        );
    }

    if let Some(configuration) = configuration
        && let Some(assembly) = scene.mechanical.as_ref()
    {
        let closure = closure_spec_of(configuration);
        for collection in [Collection::Suspension, Collection::Closure] {
            let (fallback_body, configured_mounts) = mechanical_mounts(configuration, collection);
            let suggested: Vec<Mount> = if collection == Collection::Closure
                && matches!(closure, Some(CaseClosureSpec::Magnets { .. }))
            {
                assembly
                    .suggested_mounts
                    .iter()
                    .map(|entry| entry.mount.clone())
                    .collect()
            } else {
                Vec::new()
            };
            let mounts: &[Mount] = if !suggested.is_empty() {
                suggested.as_slice()
            } else {
                configured_mounts.as_ref()
            };
            let role = mount_role(configuration, collection);
            let z = mount_handle_z(assembly, role, fallback_body);
            let body = assembly
                .part_descriptors
                .iter()
                .find(|descriptor| descriptor.role == role)
                .map(|descriptor| descriptor.id.as_str())
                .unwrap_or(fallback_body);
            append_constrained_mounts(&mut handles, scene, body, mounts, |mount| {
                mount_handle_for(mount, collection, closure, z)
            });
        }
        if matches!(closure, Some(CaseClosureSpec::MagneticRails { .. })) {
            handles.extend(
                assembly
                    .magnetic_rails
                    .iter()
                    .map(|rail| magnetic_rail_handle(rail, rail_handle_z(rail))),
            );
        }
        if let Some(battery) = &configuration.battery
            && battery_constraints(scene).is_some()
        {
            handles.extend(battery_handles(battery, battery_handle_z(assembly)));
        }
    }
    handles
}

/// Project handles directly from the active uncommitted [`PlacementDraft`] and its
/// latest [`PlacementEvaluation`] list, including invalid states when items collide.
pub(crate) fn project_placement_handles(
    scene: &CadScene,
    draft: &PlacementDraft,
    evaluations: &[PlacementEvaluation],
    configuration: &MechanicalConfiguration,
) -> Vec<ViewerHandle> {
    let Some(assembly) = scene.mechanical.as_ref() else {
        return Vec::new();
    };
    let gasket_z = gasket_handle_z(assembly);
    let mut handles = Vec::with_capacity(draft.candidates.len());
    for candidate in &draft.candidates {
        let invalid = evaluations
            .iter()
            .find(|eval| eval.item_id == candidate.item.id())
            .is_some_and(|eval| !eval.is_clear());
        match &candidate.item {
            PlacementItem::GasketSupport { support } => {
                let mut handle = gasket_handle(support, gasket_z);
                handle.invalid = invalid || support.fit_error.is_some();
                handles.push(handle);
            }
            PlacementItem::Mount { mount, collection } => {
                let z = mount_z(configuration, assembly, *collection);
                let mut handle =
                    mount_handle_for(mount, *collection, closure_spec_of(configuration), z);
                handle.invalid = invalid;
                handles.push(handle);
            }
            PlacementItem::MagneticRail { rail } => {
                let mut handle = magnetic_rail_handle(rail, rail_handle_z(rail));
                handle.invalid = invalid || rail.fit_error.is_some();
                handles.push(handle);
            }
            // Battery handles come after the loop, above the other handles.
            PlacementItem::Battery { .. } => {}
        }
    }
    if let Some(battery) = draft.battery()
        && battery_constraints(scene).is_some()
    {
        let evaluation = evaluations
            .iter()
            .find(|eval| eval.item_id == BATTERY_ITEM_ID);
        let z = match evaluation.and_then(|eval| eval.geometry.as_ref()) {
            Some(PlacementGeometry::Battery(cell)) => cell.z_band.1 + 0.7,
            _ => battery_handle_z(assembly),
        };
        let invalid = evaluation.is_some_and(|eval| !eval.is_clear());
        for mut handle in battery_handles(battery, z) {
            handle.invalid = invalid;
            handles.push(handle);
        }
    }
    handles
}

/// Just above the battery layer's top, where the cell sits in the stack.
fn battery_handle_z(assembly: &MechanicalAssembly) -> f64 {
    assembly
        .stack
        .iter()
        .find(|layer| layer.id == "battery")
        .map_or(0.0, |layer| layer.z + layer.thickness)
        + 0.7
}

/// One handle at the cell center spanning its long edge, so the bar reads the
/// cell's extent while it moves. The bar follows the cell's yaw so a rotated
/// cell shows its actual long edge.
fn battery_handle(battery: &MechanicalBattery, z: f64) -> ViewerHandle {
    let (x_axis, y_axis) = battery_local_frame(battery.angle_deg);
    let (tangent, length) = if battery.size.x >= battery.size.y {
        (x_axis, battery.size.x)
    } else {
        (y_axis, battery.size.y)
    };
    let tangent_x = tangent.x as f32;
    let tangent_y = tangent.y as f32;
    bar_handle(
        BATTERY_HANDLE_ID.to_owned(),
        (battery.at.x as f32, battery.at.y as f32, z as f32),
        (tangent_x, tangent_y),
        (-tangent_y, tangent_x),
        length as f32,
        false,
        ViewerHandleTarget::Battery,
    )
}

/// The yaw handle sits beyond the cell's `+x` edge; its tangent points along
/// `y_axis` and its right-handed normal points inward (`-x_axis`) toward the
/// cell center so dragging it sweeps the cell around its center.
fn battery_rotate_handle(battery: &MechanicalBattery, z: f64) -> ViewerHandle {
    let (x_axis, y_axis) = battery_local_frame(battery.angle_deg);
    let handle_x = battery.at.x + x_axis.x * (battery.size.x / 2.0 + 4.0);
    let handle_y = battery.at.y + x_axis.y * (battery.size.x / 2.0 + 4.0);
    let tangent_x = y_axis.x as f32;
    let tangent_y = y_axis.y as f32;
    bar_handle(
        BATTERY_ROTATE_HANDLE_ID.to_owned(),
        (handle_x as f32, handle_y as f32, z as f32),
        (tangent_x, tangent_y),
        (-tangent_y, tangent_x),
        6.0,
        false,
        ViewerHandleTarget::BatteryRotate,
    )
}

/// The battery rests on the bottom case, so its drag respects that body's outline
/// and openings, read the same way mount drags read theirs.
pub(super) fn battery_constraints(scene: &CadScene) -> Option<MountMoveConstraints> {
    let body = scene
        .mechanical
        .as_ref()?
        .part_descriptors
        .iter()
        .find(|descriptor| descriptor.role == BodyRole::BottomCase)
        .map_or("bottom", |descriptor| descriptor.id.as_str());
    mount_constraints(scene, body)
}

/// Closure spec for a Gasket architecture, if any.
fn closure_spec_of(configuration: &MechanicalConfiguration) -> Option<&CaseClosureSpec> {
    match &configuration.architecture {
        EnclosureArchitecture::Gasket { closure, .. } => Some(closure),
        _ => None,
    }
}

/// Mount handle Z for one collection: role lookup with its fallback body.
fn mount_z(
    configuration: &MechanicalConfiguration,
    assembly: &MechanicalAssembly,
    collection: Collection,
) -> f64 {
    let (fallback_body, _) = mechanical_mounts(configuration, collection);
    mount_handle_z(
        assembly,
        mount_role(configuration, collection),
        fallback_body,
    )
}

/// One mount handle: the magnet pocket handle for Closure mounts under a
/// Magnets closure, the plain mount handle otherwise.
fn mount_handle_for(
    mount: &Mount,
    collection: Collection,
    closure: Option<&CaseClosureSpec>,
    z: f64,
) -> ViewerHandle {
    if collection == Collection::Closure
        && let Some(pocket) = closure.and_then(CaseClosureSpec::magnet_pocket_diameter_mm)
    {
        magnet_pocket_handle(mount, z, pocket)
    } else {
        mount_handle(mount, z, collection)
    }
}

/// Both battery handles at `z`: the cell bar and the yaw handle.
fn battery_handles(battery: &MechanicalBattery, z: f64) -> [ViewerHandle; 2] {
    [
        battery_handle(battery, z),
        battery_rotate_handle(battery, z),
    ]
}

fn gasket_handle_z(assembly: &MechanicalAssembly) -> f64 {
    assembly
        .part_descriptors
        .iter()
        .find(|descriptor| descriptor.role == BodyRole::TopCase)
        .map(|descriptor| descriptor.z_max + 0.7)
        .or_else(|| {
            assembly
                .part_descriptors
                .iter()
                .map(|descriptor| descriptor.z_max + 0.7)
                .max_by(f64::total_cmp)
        })
        .unwrap_or(9.0)
}

fn mount_role(configuration: &MechanicalConfiguration, collection: Collection) -> BodyRole {
    match collection {
        Collection::Suspension
            if matches!(
                configuration.architecture,
                EnclosureArchitecture::Rigid { .. }
            ) =>
        {
            BodyRole::Plate
        }
        Collection::Suspension | Collection::Closure => BodyRole::BottomCase,
    }
}

fn mount_handle_z(assembly: &MechanicalAssembly, role: BodyRole, fallback_body_id: &str) -> f64 {
    assembly
        .part_descriptors
        .iter()
        .find(|descriptor| descriptor.role == role)
        .map(|descriptor| {
            // Prefer the canonical stack slab elevation when present so an integrated
            // plate frame (whose Lid body starts at the case floor) keeps its handles
            // at the plate slab elevation.
            assembly
                .stack
                .iter()
                .find(|layer| layer.id == descriptor.id)
                .map_or(descriptor.z_min, |layer| layer.z)
                + 0.8
        })
        .or_else(|| {
            assembly
                .stack
                .iter()
                .find(|layer| layer.id == fallback_body_id)
                .map(|layer| layer.z + 0.8)
        })
        .unwrap_or(0.8)
}

fn gasket_handle(support: &MechanicalGasketSupport, z: f64) -> ViewerHandle {
    bar_handle(
        format!("gasket-handle:{}", support.id),
        (support.at.x as f32, support.at.y as f32, z as f32),
        (support.tangent.x as f32, support.tangent.y as f32),
        (support.normal.x as f32, support.normal.y as f32),
        support.length as f32,
        support.fit_error.is_some(),
        ViewerHandleTarget::Gasket {
            support_id: support.id.clone(),
        },
    )
}

fn mechanical_mounts(
    configuration: &MechanicalConfiguration,
    collection: Collection,
) -> (&'static str, std::borrow::Cow<'_, [Mount]>) {
    match collection {
        Collection::Suspension if configuration.architecture.is_gasket() => {
            ("bottom", std::borrow::Cow::Borrowed(&[]))
        }
        Collection::Suspension => (
            if matches!(
                configuration.architecture,
                EnclosureArchitecture::Rigid { .. }
            ) {
                "plate"
            } else {
                "bottom"
            },
            std::borrow::Cow::Borrowed(&configuration.mounts),
        ),
        Collection::Closure => (
            "bottom",
            std::borrow::Cow::Owned(
                configuration
                    .active_closure_mounts()
                    .map(|entry| entry.mount.clone())
                    .collect(),
            ),
        ),
    }
}

fn rail_handle_z(rail: &ResolvedMagneticRail) -> f64 {
    if rail.upper_z_band.1.is_finite() {
        rail.upper_z_band.1 + 0.7
    } else {
        9.0
    }
}

fn magnetic_rail_handle(rail: &ResolvedMagneticRail, z: f64) -> ViewerHandle {
    bar_handle(
        format!("mag-rail-handle:{}", rail.id),
        (
            rail.channel_center.x as f32,
            rail.channel_center.y as f32,
            z as f32,
        ),
        (rail.tangent.x as f32, rail.tangent.y as f32),
        (rail.normal.x as f32, rail.normal.y as f32),
        rail.length as f32,
        rail.fit_error.is_some(),
        ViewerHandleTarget::MagneticRail {
            rail_id: rail.id.clone(),
        },
    )
}

fn append_constrained_mounts(
    handles: &mut Vec<ViewerHandle>,
    scene: &CadScene,
    body: &str,
    mounts: &[Mount],
    project: impl Fn(&Mount) -> ViewerHandle,
) {
    if !mounts.is_empty() && mount_constraints(scene, body).is_some() {
        handles.extend(mounts.iter().map(project));
    }
}

fn magnet_pocket_handle(mount: &Mount, z: f64, pocket_diameter: f64) -> ViewerHandle {
    let diameter = if pocket_diameter.is_finite() && pocket_diameter > 0.0 {
        pocket_diameter
    } else {
        mount.hole_diameter
    };
    bar_handle(
        format!("case-mount:closure/{}", mount.id),
        (mount.at.x as f32, mount.at.y as f32, z as f32),
        (1.0, 0.0),
        (0.0, 1.0),
        (diameter + 1.5) as f32,
        false,
        ViewerHandleTarget::Mount {
            owner: Collection::Closure,
            mount_id: mount.id.clone(),
        },
    )
}

fn mount_handle(mount: &Mount, z: f64, target: Collection) -> ViewerHandle {
    let name = match &target {
        Collection::Suspension => "suspension",
        Collection::Closure => "closure",
    };
    bar_handle(
        format!("case-mount:{name}/{}", mount.id),
        (mount.at.x as f32, mount.at.y as f32, z as f32),
        (1.0, 0.0),
        (0.0, 1.0),
        (mount_radius(mount).unwrap_or(mount.hole_diameter / 2.0) * 2.0 + 3.0) as f32,
        false,
        ViewerHandleTarget::Mount {
            owner: target,
            mount_id: mount.id.clone(),
        },
    )
}

fn mount_constraints(scene: &CadScene, body_id: &str) -> Option<MountMoveConstraints> {
    let body = scene
        .prepared
        .bodies
        .iter()
        .find(|body| body.body.id == body_id)?;
    let details = BodyDetails::new(body);
    let mut holes = details
        .regions
        .iter()
        .flat_map(|region| region.holes.iter().cloned())
        .collect::<Vec<_>>();
    holes.extend(
        details
            .openings
            .iter()
            // The recessed battery pocket follows the cell, so it must not
            // block dragging the cell that sits in it.
            .filter(|detail| detail.semantic != Some(FeatureSemantic::BatteryPocket))
            .map(|detail| &detail.opening)
            .filter(|opening| {
                opening.z < details.stock.high && opening.z + opening.height > details.stock.low
            })
            .map(|opening| opening.points.clone()),
    );
    let outer = details
        .regions
        .iter()
        .map(|region| region.outer.to_vec())
        .filter(|outer| outer.len() >= 3)
        .collect::<Vec<_>>();
    (!outer.is_empty()).then_some(MountMoveConstraints { outer, holes })
}

/// Project the typed Case handle onto the shared geometry-only viewport
/// handle: gaskets are edit group 0, mounts edit group 1, the battery group 2.
pub(crate) fn viewport_handle(
    handle: &ViewerHandle,
) -> boardstudio_web_ui_shared::viewport_3d::ViewportHandle {
    boardstudio_web_ui_shared::viewport_3d::ViewportHandle {
        id: handle.id.clone(),
        x: handle.x,
        y: handle.y,
        z: handle.z,
        tangent_x: handle.tangent_x,
        tangent_y: handle.tangent_y,
        normal_x: handle.normal_x,
        normal_y: handle.normal_y,
        length: handle.length,
        invalid: handle.invalid,
        edit_group: match handle.target {
            ViewerHandleTarget::Gasket { .. } => 0,
            ViewerHandleTarget::Mount { .. } | ViewerHandleTarget::MagneticRail { .. } => 1,
            ViewerHandleTarget::Battery | ViewerHandleTarget::BatteryRotate => 2,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{gasket_architecture, standard_test_battery};
    use boardstudio_model::model::{ClosureMount, ClosureMountKind, MountKind, TrayProfile, Vec2};

    #[test]
    fn gasket_handle_keeps_pick_identity_height_and_length() {
        let support = MechanicalGasketSupport {
            id: "s1".into(),
            fit_error: None,
            placement: None,
            region_id: "plate".into(),
            outline_key: "outer".into(),
            anchor: 0.25,
            at: Vec2 { x: 2.0, y: 4.0 },
            tangent: Vec2 { x: 1.0, y: 0.0 },
            normal: Vec2 { x: 0.0, y: 1.0 },
            length: 6.0,
            width: 2.0,
            z: 0.0,
            thickness: 1.0,
            pair_id: None,
            mirror_axis: None,
            unlinked: false,
        };
        let handle = gasket_handle(&support, 9.0);
        assert_eq!(handle.id, "gasket-handle:s1");
        assert_eq!(
            (handle.x, handle.y, handle.z, handle.length),
            (2.0, 4.0, 9.0, 6.0)
        );
    }

    #[test]
    fn mount_handle_ids_are_distinct_per_collection() {
        let mount = Mount {
            id: "m1".into(),
            kind: MountKind::Hole,
            at: Vec2 { x: 2.0, y: 4.0 },
            hole_diameter: 3.0,
            boss_diameter: None,
            height: None,
        };
        let suspension = mount_handle(&mount, 2.0, Collection::Suspension);
        let closure = mount_handle(&mount, 3.0, Collection::Closure);
        assert_eq!(suspension.id, "case-mount:suspension/m1");
        assert_eq!(closure.id, "case-mount:closure/m1");
        assert!(
            (suspension.length - 6.0).abs() < 1e-5,
            "{}",
            suspension.length
        );
        // Compiled gasket closures are `Hole` mounts whose boss is the closure
        // land: the handle spans the land, like every Core keepout of it.
        let land = Mount {
            boss_diameter: Some(5.4),
            ..mount
        };
        let land_handle = mount_handle(&land, 3.0, Collection::Closure);
        assert!(
            (land_handle.length - 8.4).abs() < 1e-5,
            "{}",
            land_handle.length
        );
    }

    #[test]
    fn battery_handle_sits_above_the_battery_layer() {
        let mut assembly = empty_assembly();
        assert!((battery_handle_z(&assembly) - 0.7).abs() < 1e-9);
        assembly.stack = vec![boardstudio_model::model::MechanicalStackLayer {
            id: "battery".into(),
            z: -7.6,
            thickness: 6.0,
        }];
        let z = battery_handle_z(&assembly);
        assert!((z - (-0.9)).abs() < 1e-9);
        let battery = MechanicalBattery {
            cable_width: None,
            size: boardstudio_model::model::Vec3 {
                x: 20.0,
                y: 34.0,
                z: 6.0,
            },
            ..standard_test_battery(Vec2 { x: 10.0, y: 5.0 }, Vec2 { x: 10.0, y: 24.0 })
        };
        let handle = battery_handle(&battery, z);
        assert_eq!(handle.target, ViewerHandleTarget::Battery);
        assert_eq!(viewport_handle(&handle).edit_group, 2);
        assert_eq!(
            (handle.x, handle.y, handle.length, handle.tangent_y),
            (10.0, 5.0, 34.0, 1.0)
        );
    }

    fn oriented_battery(angle_deg: f64) -> MechanicalBattery {
        MechanicalBattery {
            cable_width: None,
            angle_deg,
            ..standard_test_battery(Vec2 { x: 10.0, y: 5.0 }, Vec2 { x: 27.0, y: 5.0 })
        }
    }

    #[test]
    fn battery_bar_follows_the_cell_yaw() {
        for (angle, tangent_x, tangent_y) in [
            (0.0, 1.0, 0.0),
            (90.0, 0.0, 1.0),
            (
                45.0,
                f64::from(std::f32::consts::FRAC_1_SQRT_2),
                f64::from(std::f32::consts::FRAC_1_SQRT_2),
            ),
        ] {
            let handle = battery_handle(&oriented_battery(angle), 2.0);
            assert!(
                (f64::from(handle.tangent_x) - tangent_x).abs() < 1e-5,
                "{angle}"
            );
            assert!(
                (f64::from(handle.tangent_y) - tangent_y).abs() < 1e-5,
                "{angle}"
            );
            assert!((f64::from(handle.normal_x) + f64::from(handle.tangent_y)).abs() < 1e-9);
            assert!((f64::from(handle.normal_y) - f64::from(handle.tangent_x)).abs() < 1e-9);
            assert!((f64::from(handle.length) - 30.0).abs() < 1e-5);
        }
    }

    #[test]
    fn battery_rotate_handle_sits_beyond_the_rotated_long_edge() {
        let zero = battery_rotate_handle(&oriented_battery(0.0), 2.0);
        assert_eq!(zero.id, BATTERY_ROTATE_HANDLE_ID);
        assert_eq!(zero.target, ViewerHandleTarget::BatteryRotate);
        assert_eq!(viewport_handle(&zero).edit_group, 2);
        assert!((f64::from(zero.x) - 29.0).abs() < 1e-5);
        assert!((f64::from(zero.y) - 5.0).abs() < 1e-5);
        assert!((f64::from(zero.tangent_x)).abs() < 1e-5);
        assert!((f64::from(zero.tangent_y) - 1.0).abs() < 1e-5);
        assert!((f64::from(zero.normal_x) + 1.0).abs() < 1e-5);
        assert!((f64::from(zero.normal_y)).abs() < 1e-5);
        assert_eq!(zero.length, 6.0);

        let ninety = battery_rotate_handle(&oriented_battery(90.0), 2.0);
        assert!((f64::from(ninety.x) - 10.0).abs() < 1e-5);
        assert!((f64::from(ninety.y) - 24.0).abs() < 1e-5);
        assert!((f64::from(ninety.tangent_x) + 1.0).abs() < 1e-5);
        assert!((f64::from(ninety.tangent_y)).abs() < 1e-5);
        assert!((f64::from(ninety.normal_x)).abs() < 1e-5);
        assert!((f64::from(ninety.normal_y) + 1.0).abs() < 1e-5);

        let diagonal = battery_rotate_handle(&oriented_battery(45.0), 2.0);
        let offset = 19.0 * std::f64::consts::FRAC_1_SQRT_2;
        assert!((f64::from(diagonal.x) - (10.0 + offset)).abs() < 1e-5);
        assert!((f64::from(diagonal.y) - (5.0 + offset)).abs() < 1e-5);
        assert!(
            (f64::from(diagonal.tangent_x) + f64::from(std::f32::consts::FRAC_1_SQRT_2)).abs()
                < 1e-5
        );
        assert!(
            (f64::from(diagonal.tangent_y) - f64::from(std::f32::consts::FRAC_1_SQRT_2)).abs()
                < 1e-5
        );
    }

    fn descriptor(
        id: &str,
        role: BodyRole,
        z_min: f64,
        z_max: f64,
    ) -> boardstudio_model::model::PartDescriptor {
        boardstudio_model::model::PartDescriptor {
            id: id.into(),
            label: id.into(),
            role,
            z_min,
            z_max,
            thickness: z_max - z_min,
            pose: Default::default(),
            process_configurable: false,
            preset_configurable: false,
            thickness_configurable: false,
            editable_fields: Vec::new(),
        }
    }

    fn empty_assembly() -> MechanicalAssembly {
        serde_json::from_value(serde_json::json!({
            "revision": 1,
            "case": { "revision": 1, "bodies": [] },
            "stack": [],
            "gasketSupports": [],
            "gasketTracks": [],
            "generatedHardware": [],
            "suggestedMounts": [],
            "nominalPlateContours": [],
            "plateContours": [],
            "diagnostics": [],
            "generationBlocked": false
        }))
        .expect("empty MechanicalAssembly parses")
    }

    fn scene_with_assembly(assembly: MechanicalAssembly, doc_id: &str) -> CadScene {
        use boardstudio_web_runtime::test_support::TestDoc;
        let doc = TestDoc::new(doc_id)
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
            .build();
        let snapshot = boardstudio_application::AcceptedSnapshot {
            token: boardstudio_application::SnapshotToken(1),
            session_epoch: boardstudio_application::SessionEpoch(1),
            document: std::sync::Arc::new(doc),
            scene: std::sync::Arc::new(boardstudio_model::model::SceneDelta {
                module_scenes: vec![],
                revision: 1,
                transaction_id: String::new(),
                changed_ids: vec![],
                transforms: vec![],
                matrix_scenes: vec![],
                board_contours: vec![],
                board_readiness: vec![],
                board_outline_scenes: vec![],
                finding_markers: vec![],
                findings: vec![],
                readiness: boardstudio_model::model::Readiness {
                    layout: true,
                    outline: true,
                    pcb: true,
                    case_ready: true,
                },
            }),
        };
        CadScene {
            scope: boardstudio_application::Scope {
                session_epoch: boardstudio_application::SessionEpoch(1),
                scope_epoch: 0,
                document_id: "doc".into(),
                board_id: "board".into(),
                instance_id: None,
            },
            token: snapshot.token,
            snapshot,
            result: Default::default(),
            prepared: std::rc::Rc::new(boardstudio_model::model::PreparedCaseAssemblyIR {
                revision: 1,
                bodies: vec![],
            }),
            physical_fingerprint: None,
            mechanical: Some(std::rc::Rc::new(assembly)),
            fidelity: crate::case_generation_lifecycle::CaseSceneFidelity::Exact,
            contours: std::rc::Rc::from([]),
        }
    }

    #[test]
    fn gasket_and_mount_handle_z_derive_from_part_descriptors_by_role() {
        let mut assembly = empty_assembly();
        // Empty descriptors -> 9.0 default for gaskets, 0.8 default for mounts.
        assert_eq!(gasket_handle_z(&assembly), 9.0);
        assert_eq!(mount_handle_z(&assembly, BodyRole::Plate, "plate"), 0.8);

        // No TopCase -> falls back to max z_max across part_descriptors + 0.7.
        assembly.part_descriptors = vec![
            descriptor("bottom-tray", BodyRole::BottomCase, -3.2, 2.0),
            descriptor("switch-plate", BodyRole::Plate, 3.5, 5.0),
        ];
        assert!((gasket_handle_z(&assembly) - 5.7).abs() < 1e-6);
        assert!((mount_handle_z(&assembly, BodyRole::BottomCase, "bottom") - (-2.4)).abs() < 1e-6);
        assert!((mount_handle_z(&assembly, BodyRole::Plate, "plate") - 4.3).abs() < 1e-6);

        // With TopCase -> uses TopCase z_max + 0.7 even if another part is taller.
        assembly
            .part_descriptors
            .push(descriptor("upper-shell", BodyRole::TopCase, 5.0, 12.5));
        assert!((gasket_handle_z(&assembly) - 13.2).abs() < 1e-6);

        let mut config: MechanicalConfiguration = serde_json::from_value(serde_json::json!({
            "boardId": "board",
            "method": "printed",
            "architecture": {
                "kind": "rigid",
                "integratedPlateFrame": false,
                "bottomStyle": "sheet",
                "middleFrame": false
            },
            "plateThickness": 1.5,
            "plateFoamThickness": 0.0,
            "pcbThickness": 1.6,
            "bottomFoamThickness": 0.0,
            "bottomThickness": 3.0,
            "plateToPcb": 3.5,
            "wallThickness": 2.0,
            "clearance": 0.3,
            "mounts": [],
            "closureMounts": [],
            "profiles": []
        }))
        .expect("MechanicalConfiguration parses");
        assert_eq!(mount_role(&config, Collection::Suspension), BodyRole::Plate);
        assert_eq!(
            mount_role(&config, Collection::Closure),
            BodyRole::BottomCase
        );
        config.architecture = EnclosureArchitecture::Tray {
            profile: TrayProfile::default(),
            rim_height_mm: None,
        };
        assert_eq!(
            mount_role(&config, Collection::Suspension),
            BodyRole::BottomCase
        );

        // H3: integrated plate frame Lid has descriptor.z_min at case floor (-3.6) while
        // the canonical stack keeps the plate slab at plate_to_pcb (3.5).
        assembly.part_descriptors = vec![descriptor("plate", BodyRole::Plate, -3.6, 5.0)];
        assembly.stack = vec![boardstudio_model::model::MechanicalStackLayer {
            id: "plate".into(),
            z: 3.5,
            thickness: 1.5,
        }];
        assert!((mount_handle_z(&assembly, BodyRole::Plate, "plate") - 4.3).abs() < 1e-6);
    }

    #[test]
    fn project_placement_handles_tracks_draft_positions_and_obstacle_invalidity() {
        use boardstudio_core_mechanical::mechanical::MarkerPose;
        use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::{
            PlacementCandidate, PlacementObstacle, PlacementObstacleKind,
        };
        use boardstudio_model::model::{MountKind, Vec2};
        use boardstudio_web_runtime::test_support::default_mech_config;

        let config = default_mech_config("board");
        let mount = Mount {
            id: "m1".into(),
            kind: MountKind::Boss,
            at: Vec2 { x: 18.2, y: 24.5 },
            hole_diameter: 2.2,
            boss_diameter: Some(4.0),
            height: None,
        };
        let draft = PlacementDraft::from_candidates(vec![PlacementCandidate {
            item: PlacementItem::Mount {
                mount: mount.clone(),
                collection: Collection::Suspension,
            },
            pinned: true,
        }]);
        let evaluations = vec![PlacementEvaluation {
            item_id: "m1".into(),
            geometry: None,
            obstacles: vec![PlacementObstacle {
                blocker_id: "usb".into(),
                kind: PlacementObstacleKind::PortOpening,
                label: "USB opening".into(),
                deficit_mm: 0.4,
                near: false,
                qualitative: false,
                marker_pose: MarkerPose {
                    at: mount.at,
                    z: 0.0,
                },
            }],
            mirrored: None,
            battery_fit: None,
        }];
        let mut assembly = empty_assembly();
        assembly.part_descriptors = vec![descriptor("bottom", BodyRole::BottomCase, -2.0, 2.0)];
        let scene = scene_with_assembly(assembly, "handles-placement");
        let handles = project_placement_handles(&scene, &draft, &evaluations, &config);
        assert_eq!(handles.len(), 1);
        assert_eq!(handles[0].id, "case-mount:suspension/m1");
        assert!((handles[0].x - 18.2).abs() < 1e-5);
        assert!((handles[0].y - 24.5).abs() < 1e-5);
        assert!(handles[0].invalid);
    }

    #[test]
    fn project_placement_handles_emits_magnetic_rail_slide_and_closure_magnet_pocket_handles() {
        use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::PlacementCandidate;
        use boardstudio_model::model::{
            GasketCarrier, GasketStyle, MagneticRailProfile, PlateMode, Vec2,
        };
        use boardstudio_web_runtime::test_support::default_mech_config;

        let mut config = default_mech_config("board");
        config.architecture = gasket_architecture(
            GasketStyle::PoronStrip,
            GasketCarrier::Plate,
            PlateMode::Plated,
            CaseClosureSpec::Magnets {
                diameter_mm: 3.0,
                depth_mm: 2.1,
                step_height_mm: 3.0,
                radial_clearance_mm: 0.2,
                min_per_half: 4,
            },
        );
        let rail = ResolvedMagneticRail {
            id: "plate:rail:0".into(),
            region_id: "plate".into(),
            outline_key: "outer".into(),
            anchor: 0.25,
            at: Vec2 { x: 40.0, y: 60.0 },
            channel_center: Vec2 { x: 40.0, y: 63.6 },
            tangent: Vec2 { x: 1.0, y: 0.0 },
            normal: Vec2 { x: 0.0, y: 1.0 },
            length: 26.5,
            channel_width: 3.4,
            pocket_depth: 2.1,
            land_width: 5.4,
            lower_z_band: (-1.1, 1.0),
            upper_z_band: (1.0, 3.1),
            profile: MagneticRailProfile::default(),
            disc_centers: vec![],
            placement: None,
            pair_id: None,
            mirror_axis: None,
            unlinked: false,
            fit_error: Some("overlaps port".into()),
        };
        let pocket_mount = Mount {
            id: "closure-mag-0".into(),
            kind: MountKind::Hole,
            at: Vec2 { x: 12.0, y: 5.0 },
            hole_diameter: 3.4,
            boss_diameter: Some(5.4),
            height: None,
        };
        let draft = PlacementDraft::from_candidates(vec![
            PlacementCandidate {
                item: PlacementItem::Mount {
                    mount: pocket_mount,
                    collection: Collection::Closure,
                },
                pinned: false,
            },
            PlacementCandidate {
                item: PlacementItem::MagneticRail { rail },
                pinned: false,
            },
        ]);
        let mut assembly = empty_assembly();
        assembly.part_descriptors = vec![descriptor("bottom", BodyRole::BottomCase, -2.0, 2.0)];
        let scene = scene_with_assembly(assembly, "handles-magnetic");
        let handles = project_placement_handles(&scene, &draft, &[], &config);
        assert_eq!(handles.len(), 2);

        let pocket = &handles[0];
        assert_eq!(
            pocket.target,
            ViewerHandleTarget::Mount {
                owner: Collection::Closure,
                mount_id: "closure-mag-0".into(),
            }
        );
        // The compiled Ø3.1 pocket (Ø3 + 0.1 allowance) plus the 1.5 mm grip;
        // the 0.2 mm step-lip radial clearance never widens the pocket.
        assert!((pocket.length - 4.6).abs() < 1e-5, "{}", pocket.length);
        assert_eq!(viewport_handle(pocket).edit_group, 1);

        let rail_h = &handles[1];
        assert_eq!(
            rail_h.target,
            ViewerHandleTarget::MagneticRail {
                rail_id: "plate:rail:0".into(),
            }
        );
        assert!((rail_h.x - 40.0).abs() < 1e-5);
        assert!((rail_h.y - 63.6).abs() < 1e-5);
        assert!((rail_h.tangent_x - 1.0).abs() < 1e-5);
        assert!((rail_h.length - 26.5).abs() < 1e-5);
        assert!(rail_h.invalid);
        assert_eq!(viewport_handle(rail_h).edit_group, 1);
    }

    #[test]
    fn mechanical_mounts_excludes_foreign_closure_mounts() {
        use boardstudio_model::model::{GasketCarrier, GasketStyle, PlateMode};

        let foreign_screw = ClosureMount::new(
            ClosureMountKind::GasketScrew,
            Mount {
                id: "closure:outline-0:0".into(),
                at: boardstudio_model::model::Vec2 { x: 10.0, y: 10.0 },
                kind: MountKind::Boss,
                hole_diameter: 2.2,
                boss_diameter: Some(4.5),
                height: Some(3.0),
            },
        );
        let active_magnet = ClosureMount::new(
            ClosureMountKind::Magnet,
            Mount {
                id: "magnet:outline-0:0".into(),
                at: boardstudio_model::model::Vec2 { x: 20.0, y: 10.0 },
                kind: MountKind::Hole,
                hole_diameter: 3.1,
                boss_diameter: Some(6.0),
                height: None,
            },
        );
        let mut config = boardstudio_web_runtime::test_support::default_mech_config("board");
        config.architecture = gasket_architecture(
            GasketStyle::PoronStrip,
            GasketCarrier::Plate,
            PlateMode::Plated,
            CaseClosureSpec::Magnets {
                diameter_mm: 3.0,
                depth_mm: 2.1,
                step_height_mm: 3.0,
                radial_clearance_mm: 0.2,
                min_per_half: 4,
            },
        );
        config.closure_mounts = Some(vec![foreign_screw.clone(), active_magnet.clone()]);

        let (_, mounts) = mechanical_mounts(&config, Collection::Closure);
        assert_eq!(mounts.as_ref(), &[active_magnet.mount]);

        config.architecture = gasket_architecture(
            GasketStyle::PoronStrip,
            GasketCarrier::Plate,
            PlateMode::Plated,
            CaseClosureSpec::default_magnetic_rails(),
        );
        let (_, rail_mounts) = mechanical_mounts(&config, Collection::Closure);
        assert!(rail_mounts.is_empty());
    }
}
