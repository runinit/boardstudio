//! Case edit handle geometry and projection.

use crate::case_gesture_math::{MountMoveConstraints, mount_radius};
use boardstudio_core_kernel::case::readers::BodyDetails;
use boardstudio_core_mechanical::mechanical::battery_local_frame;
use boardstudio_core_mechanical::mechanical::change::MountCollection as Collection;
use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::{
    PlacementDraft, PlacementEvaluation, PlacementItem,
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
        let closure_spec = match &configuration.architecture {
            EnclosureArchitecture::Gasket { closure, .. } => Some(closure),
            _ => None,
        };
        for collection in [Collection::Suspension, Collection::Closure] {
            let (fallback_body, configured_mounts) = mechanical_mounts(configuration, collection);
            let suggested: Vec<Mount> = if collection == Collection::Closure
                && matches!(closure_spec, Some(CaseClosureSpec::Magnets { .. }))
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
            if collection == Collection::Closure
                && let Some(CaseClosureSpec::Magnets {
                    diameter_mm,
                    radial_clearance_mm,
                    ..
                }) = closure_spec
            {
                append_magnet_pockets(
                    &mut handles,
                    scene,
                    body,
                    mounts,
                    z,
                    *diameter_mm + 2.0 * *radial_clearance_mm,
                );
            } else {
                append_mounts(&mut handles, scene, body, mounts, z, collection);
            }
        }
        if matches!(closure_spec, Some(CaseClosureSpec::MagneticRails { .. })) {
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
            let z = battery_handle_z(assembly);
            handles.push(battery_handle(battery, z));
            handles.push(battery_rotate_handle(battery, z));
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
                let (fallback_body, _) = mechanical_mounts(configuration, *collection);
                let role = mount_role(configuration, *collection);
                let z = mount_handle_z(assembly, role, fallback_body);
                let mut handle = match (&configuration.architecture, *collection) {
                    (
                        EnclosureArchitecture::Gasket {
                            closure:
                                CaseClosureSpec::Magnets {
                                    diameter_mm,
                                    radial_clearance_mm,
                                    ..
                                },
                            ..
                        },
                        Collection::Closure,
                    ) => magnet_pocket_handle(mount, z, *diameter_mm + 2.0 * *radial_clearance_mm),
                    _ => mount_handle(mount, z, *collection),
                };
                handle.invalid = invalid;
                handles.push(handle);
            }
            PlacementItem::MagneticRail { rail } => {
                let mut handle = magnetic_rail_handle(rail, rail_handle_z(rail));
                handle.invalid = invalid || rail.fit_error.is_some();
                handles.push(handle);
            }
            // Battery handles come from the configuration below.
            PlacementItem::Battery { .. } => {}
        }
    }
    if let Some(battery) = &configuration.battery
        && battery_constraints(scene).is_some()
    {
        let z = battery_handle_z(assembly);
        handles.push(battery_handle(battery, z));
        handles.push(battery_rotate_handle(battery, z));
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
    ViewerHandle {
        id: BATTERY_HANDLE_ID.to_owned(),
        x: battery.at.x as f32,
        y: battery.at.y as f32,
        z: z as f32,
        tangent_x,
        tangent_y,
        normal_x: -tangent_y,
        normal_y: tangent_x,
        length: length as f32,
        invalid: false,
        target: ViewerHandleTarget::Battery,
    }
}

/// The yaw handle sits beyond the cell's `+x` edge; its tangent points along
/// `y_axis` and its right-handed normal points inward (`-x_axis`) toward the
/// cell center so dragging it sweeps the cell around its center.
fn battery_rotate_handle(battery: &MechanicalBattery, z: f64) -> ViewerHandle {
    let (x_axis, y_axis) = battery_local_frame(battery.angle_deg);
    let handle_x = battery.at.x + x_axis.x * (battery.size.x / 2.0 + 4.0);
    let handle_y = battery.at.y + x_axis.y * (battery.size.x / 2.0 + 4.0);
    ViewerHandle {
        id: BATTERY_ROTATE_HANDLE_ID.to_owned(),
        x: handle_x as f32,
        y: handle_y as f32,
        z: z as f32,
        tangent_x: y_axis.x as f32,
        tangent_y: y_axis.y as f32,
        normal_x: -y_axis.y as f32,
        normal_y: y_axis.x as f32,
        length: 6.0,
        invalid: false,
        target: ViewerHandleTarget::BatteryRotate,
    }
}

/// Repose both the cell bar and its yaw handle from the live battery draft,
/// carrying their yaw and invalid state through the drag.
pub(super) fn battery_handles(
    original_handles: &[ViewerHandle],
    battery: &MechanicalBattery,
    invalid: bool,
) -> Vec<ViewerHandle> {
    let mut result = original_handles.to_vec();
    for handle in &mut result {
        let updated = match handle.target {
            ViewerHandleTarget::Battery => battery_handle(battery, f64::from(handle.z)),
            ViewerHandleTarget::BatteryRotate => {
                battery_rotate_handle(battery, f64::from(handle.z))
            }
            _ => continue,
        };
        *handle = ViewerHandle { invalid, ..updated };
    }
    result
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
    ViewerHandle {
        id: format!("gasket-handle:{}", support.id),
        x: support.at.x as f32,
        y: support.at.y as f32,
        z: z as f32,
        tangent_x: support.tangent.x as f32,
        tangent_y: support.tangent.y as f32,
        normal_x: support.normal.x as f32,
        normal_y: support.normal.y as f32,
        length: support.length as f32,
        invalid: support.fit_error.is_some(),
        target: ViewerHandleTarget::Gasket {
            support_id: support.id.clone(),
        },
    }
}

pub(crate) fn mechanical_mounts(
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
    ViewerHandle {
        id: format!("mag-rail-handle:{}", rail.id),
        x: rail.channel_center.x as f32,
        y: rail.channel_center.y as f32,
        z: z as f32,
        tangent_x: rail.tangent.x as f32,
        tangent_y: rail.tangent.y as f32,
        normal_x: rail.normal.x as f32,
        normal_y: rail.normal.y as f32,
        length: rail.length as f32,
        invalid: rail.fit_error.is_some(),
        target: ViewerHandleTarget::MagneticRail {
            rail_id: rail.id.clone(),
        },
    }
}

fn append_magnet_pockets(
    handles: &mut Vec<ViewerHandle>,
    scene: &CadScene,
    body: &str,
    mounts: &[Mount],
    z: f64,
    pocket_diameter: f64,
) {
    if !mounts.is_empty() && mount_constraints(scene, body).is_some() {
        handles.extend(
            mounts
                .iter()
                .map(|mount| magnet_pocket_handle(mount, z, pocket_diameter)),
        );
    }
}

fn magnet_pocket_handle(mount: &Mount, z: f64, pocket_diameter: f64) -> ViewerHandle {
    let diameter = if pocket_diameter.is_finite() && pocket_diameter > 0.0 {
        pocket_diameter
    } else {
        mount.hole_diameter
    };
    ViewerHandle {
        id: format!("case-mount:closure/{}", mount.id),
        x: mount.at.x as f32,
        y: mount.at.y as f32,
        z: z as f32,
        tangent_x: 1.0,
        tangent_y: 0.0,
        normal_x: 0.0,
        normal_y: 1.0,
        length: (diameter + 1.5) as f32,
        invalid: false,
        target: ViewerHandleTarget::Mount {
            owner: Collection::Closure,
            mount_id: mount.id.clone(),
        },
    }
}

fn append_mounts(
    handles: &mut Vec<ViewerHandle>,
    scene: &CadScene,
    body: &str,
    mounts: &[Mount],
    z: f64,
    target: Collection,
) {
    if !mounts.is_empty() && mount_constraints(scene, body).is_some() {
        handles.extend(mounts.iter().map(|mount| mount_handle(mount, z, target)));
    }
}

fn mount_handle(mount: &Mount, z: f64, target: Collection) -> ViewerHandle {
    let name = match &target {
        Collection::Suspension => "suspension",
        Collection::Closure => "closure",
    };
    ViewerHandle {
        id: format!("case-mount:{name}/{}", mount.id),
        x: mount.at.x as f32,
        y: mount.at.y as f32,
        z: z as f32,
        tangent_x: 1.0,
        tangent_y: 0.0,
        normal_x: 0.0,
        normal_y: 1.0,
        length: (mount_radius(mount) * 2.0 + 3.0) as f32,
        invalid: false,
        target: ViewerHandleTarget::Mount {
            owner: target,
            mount_id: mount.id.clone(),
        },
    }
}

pub(super) fn gasket_handles(
    original_handles: &[ViewerHandle],
    supports: &[MechanicalGasketSupport],
    invalid: Option<&str>,
) -> Vec<ViewerHandle> {
    let mut result = original_handles.to_vec();
    for support in supports {
        let id = format!("gasket-handle:{}", support.id);
        if let Some(handle) = result.iter_mut().find(|handle| handle.id == id) {
            handle.x = support.at.x as f32;
            handle.y = support.at.y as f32;
            handle.tangent_x = support.tangent.x as f32;
            handle.tangent_y = support.tangent.y as f32;
            handle.normal_x = support.normal.x as f32;
            handle.normal_y = support.normal.y as f32;
            handle.length = support.length as f32;
            handle.invalid = invalid == Some(support.id.as_str()) || support.fit_error.is_some();
        }
    }
    result
}

pub(super) fn mount_handles(
    original_handles: &[ViewerHandle],
    target: &Collection,
    mounts: &[Mount],
    invalid: Option<&str>,
) -> Vec<ViewerHandle> {
    let mut result = original_handles.to_vec();
    for handle in &mut result {
        if let ViewerHandleTarget::Mount { owner, mount_id } = &handle.target
            && owner == target
            && let Some(mount) = mounts.iter().find(|mount| mount.id == *mount_id)
        {
            handle.x = mount.at.x as f32;
            handle.y = mount.at.y as f32;
            handle.invalid = invalid == Some(mount.id.as_str());
        }
    }
    result
}

pub(crate) fn mount_constraints(scene: &CadScene, body_id: &str) -> Option<MountMoveConstraints> {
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
    use boardstudio_model::model::{ClosureMount, ClosureMountKind, MountKind, TrayProfile, Vec2};

    #[test]
    fn gasket_draft_keeps_pick_identity_height_and_length() {
        let mut support = MechanicalGasketSupport {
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
        support.at = Vec2 { x: 5.0, y: 8.0 };
        support.tangent = Vec2 { x: 0.0, y: 1.0 };
        support.normal = Vec2 { x: -1.0, y: 0.0 };
        support.length = 40.0;
        let preview = gasket_handles(std::slice::from_ref(&handle), &[support], Some("s1"));
        assert_eq!(
            preview,
            [ViewerHandle {
                x: 5.0,
                y: 8.0,
                tangent_x: 0.0,
                tangent_y: 1.0,
                normal_x: -1.0,
                normal_y: 0.0,
                length: 40.0,
                invalid: true,
                ..handle
            }]
        );
    }

    #[test]
    fn mount_draft_keeps_other_owners_with_the_same_mount_id() {
        let mut mount = Mount {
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
        mount.at = Vec2 { x: 8.0, y: 9.0 };
        let preview = mount_handles(
            &[suspension.clone(), closure.clone()],
            &Collection::Suspension,
            &[mount],
            Some("m1"),
        );
        assert_eq!(
            preview,
            [
                ViewerHandle {
                    x: 8.0,
                    y: 9.0,
                    invalid: true,
                    ..suspension
                },
                closure
            ]
        );
    }

    #[test]
    fn battery_handle_sits_above_the_battery_layer_and_follows_the_draft() {
        let mut assembly = empty_assembly();
        assert!((battery_handle_z(&assembly) - 0.7).abs() < 1e-9);
        assembly.stack = vec![boardstudio_model::model::MechanicalStackLayer {
            id: "battery".into(),
            z: -7.6,
            thickness: 6.0,
        }];
        let z = battery_handle_z(&assembly);
        assert!((z - (-0.9)).abs() < 1e-9);
        let mut battery = MechanicalBattery {
            cable_width: None,
            size: boardstudio_model::model::Vec3 {
                x: 20.0,
                y: 34.0,
                z: 6.0,
            },
            at: Vec2 { x: 10.0, y: 5.0 },
            cable_exit: Vec2 { x: 10.0, y: 24.0 },
            angle_deg: 0.0,
            recess_in_wedge: true,
            follow_underside: false,
            preset: None,
        };
        let handle = battery_handle(&battery, z);
        assert_eq!(handle.target, ViewerHandleTarget::Battery);
        assert_eq!(viewport_handle(&handle).edit_group, 2);
        assert_eq!(
            (handle.x, handle.y, handle.length, handle.tangent_y),
            (10.0, 5.0, 34.0, 1.0)
        );
        battery.at = Vec2 { x: 12.0, y: 7.0 };
        assert_eq!(
            battery_handles(std::slice::from_ref(&handle), &battery, true),
            [ViewerHandle {
                x: 12.0,
                y: 7.0,
                invalid: true,
                ..handle
            }]
        );
    }

    fn oriented_battery(angle_deg: f64) -> MechanicalBattery {
        MechanicalBattery {
            cable_width: None,
            size: boardstudio_model::model::Vec3 {
                x: 30.0,
                y: 20.0,
                z: 6.0,
            },
            at: Vec2 { x: 10.0, y: 5.0 },
            cable_exit: Vec2 { x: 27.0, y: 5.0 },
            angle_deg,
            recess_in_wedge: true,
            follow_underside: false,
            preset: None,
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

    #[test]
    fn battery_handles_repose_both_the_bar_and_rotate_handle_live() {
        let before = oriented_battery(0.0);
        let mut moved = before.clone();
        moved.at = Vec2 { x: 20.0, y: 15.0 };
        moved.angle_deg = 90.0;
        let updated = battery_handles(
            &[
                battery_handle(&before, 2.0),
                battery_rotate_handle(&before, 2.0),
            ],
            &moved,
            true,
        );
        assert_eq!(updated.len(), 2);
        let bar = updated
            .iter()
            .find(|handle| handle.target == ViewerHandleTarget::Battery)
            .expect("battery bar survives the drag");
        assert!((f64::from(bar.x) - 20.0).abs() < 1e-5);
        assert!((f64::from(bar.y) - 15.0).abs() < 1e-5);
        assert!((f64::from(bar.tangent_x)).abs() < 1e-5);
        assert!((f64::from(bar.tangent_y) - 1.0).abs() < 1e-5);
        assert!(bar.invalid);
        let rotate = updated
            .iter()
            .find(|handle| handle.target == ViewerHandleTarget::BatteryRotate)
            .expect("battery rotate handle survives the drag");
        assert!((f64::from(rotate.x) - 20.0).abs() < 1e-5);
        assert!((f64::from(rotate.y) - 34.0).abs() < 1e-5);
        assert!((f64::from(rotate.tangent_x) + 1.0).abs() < 1e-5);
        assert!((f64::from(rotate.tangent_y)).abs() < 1e-5);
        assert!(rotate.invalid);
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
            "suggestedMounts": [],
            "nominalPlateContours": [],
            "plateContours": [],
            "diagnostics": []
        }))
        .expect("empty MechanicalAssembly parses")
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
        use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config};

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
                marker_pose: MarkerPose {
                    at: mount.at,
                    z: 0.0,
                },
            }],
            mirrored: None,
        }];
        let mut assembly: MechanicalAssembly = serde_json::from_value(serde_json::json!({
            "revision": 1,
            "case": { "revision": 1, "bodies": [] },
            "stack": [],
            "suggestedMounts": [],
            "nominalPlateContours": [],
            "plateContours": [],
            "diagnostics": []
        }))
        .expect("assembly parses");
        assembly.part_descriptors = vec![descriptor("bottom", BodyRole::BottomCase, -2.0, 2.0)];
        let doc = TestDoc::new("handles-placement")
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
                contours: vec![],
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
        let scene = CadScene {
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
        };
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
            GasketCarrier, GasketCompressionSpec, GasketStyle, MagneticRailProfile, PlateMode, Vec2,
        };
        use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config};

        let mut config = default_mech_config("board");
        config.architecture = EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: GasketCompressionSpec::poron_default(),
            closure: CaseClosureSpec::Magnets {
                diameter_mm: 3.0,
                depth_mm: 2.1,
                step_height_mm: 3.0,
                radial_clearance_mm: 0.2,
                min_per_half: 4,
            },
            tuning: Default::default(),
            pad: Default::default(),
            two_piece: None,
        };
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
        let doc = TestDoc::new("handles-magnetic")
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
                contours: vec![],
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
        let scene = CadScene {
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
        };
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
        assert!((pocket.length - 4.9).abs() < 1e-5);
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
        config.architecture = EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: boardstudio_model::model::GasketCompressionSpec::poron_default(),
            closure: CaseClosureSpec::Magnets {
                diameter_mm: 3.0,
                depth_mm: 2.1,
                step_height_mm: 3.0,
                radial_clearance_mm: 0.2,
                min_per_half: 4,
            },
            tuning: Default::default(),
            pad: Default::default(),
            two_piece: None,
        };
        config.closure_mounts = Some(vec![foreign_screw.clone(), active_magnet.clone()]);

        let (_, mounts) = mechanical_mounts(&config, Collection::Closure);
        assert_eq!(mounts.as_ref(), &[active_magnet.mount]);

        config.architecture = EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: boardstudio_model::model::GasketCompressionSpec::poron_default(),
            closure: CaseClosureSpec::default_magnetic_rails(),
            tuning: Default::default(),
            pad: Default::default(),
            two_piece: None,
        };
        let (_, rail_mounts) = mechanical_mounts(&config, Collection::Closure);
        assert!(rail_mounts.is_empty());
    }
}
