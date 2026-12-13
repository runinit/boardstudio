//! Pure vertex-coloured battery cell mesh: pouch, seal strip, cable and JST
//! plug, ported from the renderer's `battery_layout` / `append_battery` /
//! `append_battery_posed` so the case scene and live drag proxies can emit the
//! battery as one regular `"battery"` body.
//!
//! Matrix and vector arithmetic mirror the renderer's column-major `cgmath`
//! operation order so positions and normals keep the renderer's exact float
//! results, including the translation-only zero-yaw path. The cable is a flat
//! butt-capped quad, the shape the renderer's two-point stroke tessellates to.

use std::rc::Rc;

use boardstudio_model::model::{MechanicalBattery, Pose3};
use boardstudio_web_host::renderer_host::SceneMeshEntry;

/// Scene body id and explosion group of the battery cell.
pub const BATTERY_MESH_ID: &str = "battery";

const SEAL_COLOR: [f32; 3] = [0.9, 0.74, 0.56];
const CABLE_COLOR: [f32; 3] = [0.81, 0.25, 0.22];
const PLUG_COLOR: [f32; 3] = [0.93, 0.91, 0.86];
const CABLE_WIDTH: f32 = 0.45;

type Vec3f = [f32; 3];
/// Column-major 4x4 matrix, as `cgmath::Matrix4`.
type Mat4 = [[f32; 4]; 4];

const IDENTITY: Mat4 = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// One coloured, unindexed triangle list of the battery.
#[derive(Clone, Debug, Default, PartialEq)]
struct BatteryPart {
    positions: Vec<Vec3f>,
    normals: Vec<Vec3f>,
    color: Vec3f,
}

/// The battery fields the renderer received as `f32` packet values.
struct Cell {
    at: [f32; 2],
    size: Vec3f,
    cable_exit: [f32; 2],
    angle_deg: f32,
}

/// Local-frame measurements the flat and posed construction share: the cable
/// exit projected into the pouch's yaw frame, the edge the cable leaves from,
/// and the seal/plug footprints chosen from that edge.
struct BatteryLayout {
    local_dx: f32,
    local_dy: f32,
    along_x: bool,
    sign: f32,
    local_edge: [f32; 2],
    seal_size: Vec3f,
    plug_size: Vec3f,
    inset: f32,
}

/// Builds the 4-part battery body (`pouch`, `seal`, `cable`, `plug`) as one
/// vertex-coloured `"battery"` entry in the `"battery"` explosion group.
///
/// Flat cells centre on `z_center` with their yaw about world Z. A valid rigid
/// `pose` (sloped underside placements) already folds in yaw, tilt and height,
/// so `z_center` is unused; a non-finite or non-rigid pose falls back to the
/// flat path. Returns `None` for a non-finite placement or a non-positive size.
pub fn build_battery_mesh(
    battery: &MechanicalBattery,
    z_center: f32,
    pose: Option<Pose3>,
    pouch_color: [f32; 4],
) -> Option<SceneMeshEntry> {
    let parts = battery_parts(battery, z_center, pose, pouch_color)?;
    let vertices = parts.iter().map(|part| part.positions.len()).sum::<usize>() * 3;
    let (mut positions, mut normals, mut colors) = (
        Vec::with_capacity(vertices),
        Vec::with_capacity(vertices),
        Vec::with_capacity(vertices),
    );
    for part in &parts {
        positions.extend(part.positions.iter().flatten());
        normals.extend(part.normals.iter().flatten());
        colors.extend(part.positions.iter().flat_map(|_| part.color));
    }
    Some(SceneMeshEntry {
        id: BATTERY_MESH_ID.to_owned(),
        name: Some("Battery".to_owned()),
        color: None,
        explosion_group: Some(BATTERY_MESH_ID.to_owned()),
        positions: Rc::from(positions),
        normals: Rc::from(normals),
        colors: Some(Rc::from(colors)),
        lines: None,
        edge_starts: None,
        edge_ends: None,
    })
}

fn battery_parts(
    battery: &MechanicalBattery,
    z_center: f32,
    pose: Option<Pose3>,
    pouch_color: [f32; 4],
) -> Option<Vec<BatteryPart>> {
    let cell = Cell {
        at: [battery.at.x as f32, battery.at.y as f32],
        size: [
            battery.size.x as f32,
            battery.size.y as f32,
            battery.size.z as f32,
        ],
        cable_exit: [battery.cable_exit.x as f32, battery.cable_exit.y as f32],
        angle_deg: battery.angle_deg as f32,
    };
    if !cell
        .size
        .iter()
        .all(|value| value.is_finite() && *value > 0.0)
        || !cell
            .at
            .iter()
            .chain(&cell.cable_exit)
            .all(|value| value.is_finite())
    {
        return None;
    }
    let pouch_color = [pouch_color[0], pouch_color[1], pouch_color[2]];
    // A non-finite yaw is treated as the unrotated cell so a malformed
    // battery still renders instead of producing NaN vertices.
    let theta = if cell.angle_deg.is_finite() {
        cell.angle_deg.to_radians()
    } else {
        0.0
    };
    let (cos, sin) = (theta.cos(), theta.sin());
    // Sloped placements carry a rigid pose whose axes already fold in the yaw;
    // any non-rigid or non-finite pose falls through to the horizontal path.
    if let Some(pose) = pose.map(pose_matrix).filter(is_valid_rigid) {
        return Some(posed_parts(&cell, pose, cos, sin, pouch_color));
    }
    if !z_center.is_finite() {
        return None;
    }
    Some(flat_parts(&cell, z_center, theta, cos, sin, pouch_color))
}

fn battery_layout(battery: &Cell, cos: f32, sin: f32) -> BatteryLayout {
    let (hx, hy) = (battery.size[0] / 2.0, battery.size[1] / 2.0);
    let exit = battery.cable_exit;
    let (dx, dy) = (exit[0] - battery.at[0], exit[1] - battery.at[1]);
    let local_dx = dx * cos + dy * sin;
    let local_dy = -dx * sin + dy * cos;
    let along_x = local_dx.abs() * hy >= local_dy.abs() * hx;
    let sign = if along_x {
        local_dx.signum()
    } else {
        local_dy.signum()
    };
    let seal_height = battery.size[2] + 0.2;
    let (local_edge, seal_size, plug_size) = if along_x {
        (
            [sign * hx, local_dy.clamp(-hy, hy)],
            [2.0, (battery.size[1] - 1.0).max(0.5), seal_height],
            [4.5, 6.0, 3.0],
        )
    } else {
        (
            [local_dx.clamp(-hx, hx), sign * hy],
            [(battery.size[0] - 1.0).max(0.5), 2.0, seal_height],
            [6.0, 4.5, 3.0],
        )
    };
    BatteryLayout {
        local_dx,
        local_dy,
        along_x,
        sign,
        local_edge,
        seal_size,
        plug_size,
        inset: sign * 1.0,
    }
}

fn flat_parts(
    battery: &Cell,
    center_z: f32,
    theta: f32,
    cos: f32,
    sin: f32,
    pouch_color: Vec3f,
) -> Vec<BatteryPart> {
    let push_box = |size: Vec3f, at: [f32; 2], color: Vec3f| {
        let [cx, cy] = at;
        let mut part = box_part(size, color);
        let transform = mat_mul(translation([cx, cy, center_z]), rotation_z(theta));
        if theta == 0.0 {
            // Exact legacy path: identity rotation moves positions only.
            translate_part(&mut part, transform);
        } else {
            rotate_part(&mut part, transform, cos, sin);
        }
        part
    };
    let [x, y] = battery.at;
    let mut parts = vec![push_box(battery.size, [x, y], pouch_color)];
    // The cable leaves the cell edge nearest its exit, behind a lighter pouch
    // seal strip, and ends in a JST-PH-sized connector so the cell's
    // orientation reads at a glance. `cable_exit` is already rotated with the
    // cell, so undo the yaw to place the seal/cable edge on the unrotated
    // pouch, then re-apply it to the resulting points.
    let (hx, hy) = (battery.size[0] / 2.0, battery.size[1] / 2.0);
    let exit = battery.cable_exit;
    let BatteryLayout {
        along_x,
        sign,
        local_edge,
        seal_size,
        plug_size,
        inset,
        ..
    } = battery_layout(battery, cos, sin);
    let rotate_about = |local: [f32; 2]| {
        [
            x + local[0] * cos - local[1] * sin,
            y + local[0] * sin + local[1] * cos,
        ]
    };
    // Preserve the exact unrotated arithmetic at zero yaw so the fast path
    // stays byte-identical to the pre-yaw scene.
    let seal_at = if theta == 0.0 {
        if along_x {
            [x + sign * hx - inset, y]
        } else {
            [x, y + sign * hy - inset]
        }
    } else {
        rotate_about(if along_x {
            [sign * hx - inset, 0.0]
        } else {
            [0.0, sign * hy - inset]
        })
    };
    parts.push(push_box(seal_size, seal_at, SEAL_COLOR));
    let edge = rotate_about(local_edge);
    if (exit[0] - edge[0]).hypot(exit[1] - edge[1]) > 1e-3 {
        parts.push(cable_part(edge, exit, center_z));
    }
    // The plug's center is the (already rotated) cable exit; only its body
    // turns with the pouch.
    parts.push(push_box(plug_size, exit, PLUG_COLOR));
    parts
}

/// Emits the pouch, seal strip, cable and JST plug through a rigid `Pose3`
/// frame that already folds in the cell's yaw and the case underside slope.
/// Local plane coordinates match the horizontal layout, so only the final
/// transform differs.
fn posed_parts(
    battery: &Cell,
    pose_mat: Mat4,
    cos: f32,
    sin: f32,
    pouch_color: Vec3f,
) -> Vec<BatteryPart> {
    let layout = battery_layout(battery, cos, sin);
    let mut pouch = box_part(battery.size, pouch_color);
    transform_rigid_part(&mut pouch, pose_mat);
    let (hx, hy) = (battery.size[0] / 2.0, battery.size[1] / 2.0);
    let local_seal = if layout.along_x {
        [layout.sign * hx - layout.inset, 0.0]
    } else {
        [0.0, layout.sign * hy - layout.inset]
    };
    let mut seal = box_part(layout.seal_size, SEAL_COLOR);
    transform_rigid_part(
        &mut seal,
        mat_mul(pose_mat, translation([local_seal[0], local_seal[1], 0.0])),
    );
    let mut parts = vec![pouch, seal];
    let local_exit = [layout.local_dx, layout.local_dy];
    let local_edge = layout.local_edge;
    if (local_exit[0] - local_edge[0]).hypot(local_exit[1] - local_edge[1]) > 1e-3 {
        let mut cable = cable_part(local_edge, local_exit, 0.0);
        transform_rigid_part(&mut cable, pose_mat);
        parts.push(cable);
    }
    let mut plug = box_part(layout.plug_size, PLUG_COLOR);
    transform_rigid_part(
        &mut plug,
        mat_mul(pose_mat, translation([local_exit[0], local_exit[1], 0.0])),
    );
    parts.push(plug);
    parts
}

/// Column-major rigid frame from a model pose.
fn pose_matrix(pose: Pose3) -> Mat4 {
    let column =
        |v: boardstudio_model::model::Vec3, w: f32| [v.x as f32, v.y as f32, v.z as f32, w];
    [
        column(pose.x_axis, 0.0),
        column(pose.y_axis, 0.0),
        column(pose.z_axis, 0.0),
        column(pose.origin, 1.0),
    ]
}

/// A pose is only usable when it represents a finite, right-handed
/// orthonormal basis; malformed poses fall back to horizontal placement.
fn is_valid_rigid(pose: &Mat4) -> bool {
    const TOLERANCE: f32 = 1e-3;
    if !pose.iter().flatten().all(|value| value.is_finite()) {
        return false;
    }
    let axis = |index: usize| -> Vec3f { [pose[index][0], pose[index][1], pose[index][2]] };
    let (x_axis, y_axis, z_axis) = (axis(0), axis(1), axis(2));
    for axis in [x_axis, y_axis, z_axis] {
        let len = dot(axis, axis).sqrt();
        if !len.is_finite() || (len - 1.0).abs() > TOLERANCE {
            return false;
        }
    }
    if dot(x_axis, y_axis).abs() > TOLERANCE
        || dot(y_axis, z_axis).abs() > TOLERANCE
        || dot(z_axis, x_axis).abs() > TOLERANCE
    {
        return false;
    }
    (dot(cross(x_axis, y_axis), z_axis) - 1.0).abs() <= TOLERANCE
}

/// An axis-aligned box centred on the origin: 12 flat-shaded triangles in the
/// renderer's `box_data` face and corner order.
fn box_part(size: Vec3f, color: Vec3f) -> BatteryPart {
    let half = size.map(|value| value / 2.0);
    let vertices = [
        [-half[0], -half[1], -half[2]],
        [half[0], -half[1], -half[2]],
        [half[0], half[1], -half[2]],
        [-half[0], half[1], -half[2]],
        [-half[0], -half[1], half[2]],
        [half[0], -half[1], half[2]],
        [half[0], half[1], half[2]],
        [-half[0], half[1], half[2]],
    ];
    let faces = [
        [0, 1, 2, 3],
        [4, 7, 6, 5],
        [0, 4, 5, 1],
        [1, 5, 6, 2],
        [2, 6, 7, 3],
        [4, 0, 3, 7],
    ];
    let mut part = BatteryPart {
        color,
        ..BatteryPart::default()
    };
    for face in faces {
        for triangle in [[face[0], face[1], face[2]], [face[0], face[2], face[3]]] {
            let [a, b, c] = triangle.map(|index| vertices[index]);
            part.positions.extend([a, b, c]);
            part.normals
                .extend([normalize(cross(sub(b, a), sub(c, a))); 3]);
        }
    }
    part
}

/// The renderer's two-point butt-capped cable stroke: a flat quad of
/// `CABLE_WIDTH` at height `z`, facing +Z.
fn cable_part(from: [f32; 2], to: [f32; 2], z: f32) -> BatteryPart {
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let scale = CABLE_WIDTH / 2.0 / dx.hypot(dy);
    let (nx, ny) = (-dy * scale, dx * scale);
    let corner = |at: [f32; 2], side: f32| [at[0] + side * nx, at[1] + side * ny, z];
    let (from_right, to_right) = (corner(from, -1.0), corner(to, -1.0));
    let (from_left, to_left) = (corner(from, 1.0), corner(to, 1.0));
    BatteryPart {
        positions: vec![
            from_right, to_right, to_left, from_right, to_left, from_left,
        ],
        normals: vec![[0.0, 0.0, 1.0]; 6],
        color: CABLE_COLOR,
    }
}

/// Pure translations (the common placement) move positions only.
fn translate_part(part: &mut BatteryPart, transform: Mat4) {
    if transform == IDENTITY {
        return;
    }
    if is_pure_translation(&transform) {
        let offset = [transform[3][0], transform[3][1], transform[3][2]];
        for point in &mut part.positions {
            point[0] += offset[0];
            point[1] += offset[1];
            point[2] += offset[2];
        }
        return;
    }
    for point in &mut part.positions {
        *point = truncate(mat_vec(&transform, extend(*point, 1.0)));
    }
}

/// A rigid Z rotation: positions through the full transform, normals through
/// the rotation columns so lighting follows the turned body.
fn rotate_part(part: &mut BatteryPart, transform: Mat4, cos: f32, sin: f32) {
    for point in &mut part.positions {
        *point = truncate(mat_vec(&transform, extend(*point, 1.0)));
    }
    for normal in &mut part.normals {
        let [nx, ny, nz] = *normal;
        *normal = normalize([nx * cos - ny * sin, nx * sin + ny * cos, nz]);
    }
}

/// Every position `(x, y, z, 1)` and normal `(nx, ny, nz, 0)` through `mat`,
/// renormalizing normals the linear part leaves non-degenerate.
fn transform_rigid_part(part: &mut BatteryPart, mat: Mat4) {
    for point in &mut part.positions {
        *point = truncate(mat_vec(&mat, extend(*point, 1.0)));
    }
    for normal in &mut part.normals {
        let vector = truncate(mat_vec(&mat, extend(*normal, 0.0)));
        *normal = if magnitude(vector) > 1e-6 {
            normalize(vector)
        } else {
            vector
        };
    }
}

/// Upper 3x3 is identity: no rotation, scale or shear.
fn is_pure_translation(transform: &Mat4) -> bool {
    transform[0][..3] == [1.0, 0.0, 0.0]
        && transform[1][..3] == [0.0, 1.0, 0.0]
        && transform[2][..3] == [0.0, 0.0, 1.0]
}

fn translation(offset: Vec3f) -> Mat4 {
    let mut matrix = IDENTITY;
    matrix[3] = [offset[0], offset[1], offset[2], 1.0];
    matrix
}

/// `cgmath::Matrix4::from_angle_z`.
fn rotation_z(theta: f32) -> Mat4 {
    let (s, c) = theta.sin_cos();
    [
        [c, s, 0.0, 0.0],
        [-s, c, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

/// `cgmath` `Matrix4 * Vector4`: the left-to-right column combination.
fn mat_vec(m: &Mat4, v: [f32; 4]) -> [f32; 4] {
    std::array::from_fn(|row| {
        m[0][row] * v[0] + m[1][row] * v[1] + m[2][row] * v[2] + m[3][row] * v[3]
    })
}

/// `cgmath` `Matrix4 * Matrix4`: each column is `a * b[column]`.
fn mat_mul(a: Mat4, b: Mat4) -> Mat4 {
    b.map(|column| mat_vec(&a, column))
}

fn extend(v: Vec3f, w: f32) -> [f32; 4] {
    [v[0], v[1], v[2], w]
}

fn truncate(v: [f32; 4]) -> Vec3f {
    [v[0], v[1], v[2]]
}

fn sub(a: Vec3f, b: Vec3f) -> Vec3f {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: Vec3f, b: Vec3f) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vec3f, b: Vec3f) -> Vec3f {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn magnitude(v: Vec3f) -> f32 {
    dot(v, v).sqrt()
}

/// `cgmath` `normalize`: scale by `1 / |v|`.
fn normalize(v: Vec3f) -> Vec3f {
    let scale = 1.0 / magnitude(v);
    v.map(|value| value * scale)
}

#[cfg(test)]
mod battery_rotation_tests {
    use super::*;
    use boardstudio_model::model::{Vec2, Vec3};

    const SIZE: [f64; 3] = [30.0, 12.0, 3.0];
    const POUCH: [f32; 4] = [0.76, 0.43, 0.24, 1.0];
    const POUCH_RGB: Vec3f = [0.76, 0.43, 0.24];

    fn battery(cable_exit: [f64; 2], angle_deg: f64) -> MechanicalBattery {
        MechanicalBattery {
            cable_width: None,
            size: Vec3 {
                x: SIZE[0],
                y: SIZE[1],
                z: SIZE[2],
            },
            at: Vec2 { x: 0.0, y: 0.0 },
            cable_exit: Vec2 {
                x: cable_exit[0],
                y: cable_exit[1],
            },
            angle_deg,
            recess_in_wedge: true,
            follow_underside: false,
            preset: None,
        }
    }

    fn build(battery: &MechanicalBattery, pose: Option<Pose3>) -> Vec<BatteryPart> {
        battery_parts(battery, -1.5, pose, POUCH).expect("battery geometry builds")
    }

    fn bounds3(part: &BatteryPart) -> (Vec3f, Vec3f) {
        let mut low = [f32::INFINITY; 3];
        let mut high = [f32::NEG_INFINITY; 3];
        for point in &part.positions {
            for axis in 0..3 {
                low[axis] = low[axis].min(point[axis]);
                high[axis] = high[axis].max(point[axis]);
            }
        }
        (low, high)
    }

    fn centroid3(part: &BatteryPart) -> Vec3f {
        let (low, high) = bounds3(part);
        std::array::from_fn(|axis| (low[axis] + high[axis]) / 2.0)
    }

    fn xy_bounds(part: &BatteryPart) -> ([f32; 2], [f32; 2]) {
        let (low, high) = bounds3(part);
        ([low[0], low[1]], [high[0], high[1]])
    }

    fn center(part: &BatteryPart) -> [f32; 2] {
        let (low, high) = xy_bounds(part);
        [(low[0] + high[0]) / 2.0, (low[1] + high[1]) / 2.0]
    }

    fn bits(points: &[Vec3f]) -> Vec<[u32; 3]> {
        points.iter().map(|p| p.map(f32::to_bits)).collect()
    }

    fn vec3(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3 { x, y, z }
    }

    /// A 90° tilt about X: local +Z becomes world +Y (`z_axis`), local +Y
    /// becomes world -Z (`y_axis`).
    fn tilt_pose(origin: [f64; 3]) -> Pose3 {
        Pose3 {
            origin: vec3(origin[0], origin[1], origin[2]),
            x_axis: vec3(1.0, 0.0, 0.0),
            y_axis: vec3(0.0, 0.0, -1.0),
            z_axis: vec3(0.0, 1.0, 0.0),
        }
    }

    fn assert_near(actual: Vec3f, expected: Vec3f) {
        for (a, e) in actual.iter().zip(expected) {
            assert!(
                (a - e).abs() < 1e-3,
                "expected {expected:?}, got {actual:?}"
            );
        }
    }

    fn assert_xy(low: [f32; 2], high: [f32; 2], expected_low: [f32; 2], expected_high: [f32; 2]) {
        for (actual, expected) in [(low, expected_low), (high, expected_high)] {
            assert!(
                (actual[0] - expected[0]).abs() < 1e-2 && (actual[1] - expected[1]).abs() < 1e-2,
                "expected bounds {expected:?}, got {actual:?}"
            );
        }
    }

    #[test]
    fn zero_yaw_preserves_axis_aligned_pouch_seal_and_plug() {
        let parts = build(&battery([20.0, 0.0], 0.0), None);
        // pouch, seal strip, cable, JST plug
        assert_eq!(parts.len(), 4);
        let (pouch_low, pouch_high) = xy_bounds(&parts[0]);
        assert_xy(pouch_low, pouch_high, [-15.0, -6.0], [15.0, 6.0]);
        let (seal_low, seal_high) = xy_bounds(&parts[1]);
        assert_xy(seal_low, seal_high, [13.0, -5.5], [15.0, 5.5]);
        let (plug_low, plug_high) = xy_bounds(&parts[3]);
        assert_xy(plug_low, plug_high, [17.75, -3.0], [22.25, 3.0]);
        // The zero-yaw path only translates the origin-centred box: exact
        // corner arithmetic, untouched axis normals.
        assert_eq!(bounds3(&parts[0]), ([-15.0, -6.0, -3.0], [15.0, 6.0, 0.0]));
        assert_eq!(
            bits(&parts[0].normals),
            bits(&box_part([30.0, 12.0, 3.0], POUCH_RGB).normals)
        );
    }

    #[test]
    fn ninety_degree_yaw_turns_the_pouch_and_tracks_the_rotated_exit() {
        // Exit already rotated 90° CCW from the local +X face.
        let parts = build(&battery([0.0, 20.0], 90.0), None);
        let (low, high) = xy_bounds(&parts[0]);
        assert_xy(low, high, [-6.0, -15.0], [6.0, 15.0]);
        let (low, high) = xy_bounds(&parts[1]);
        assert_xy(low, high, [-5.5, 13.0], [5.5, 15.0]);
        let plug = center(&parts[3]);
        assert!((plug[0] - 0.0).abs() < 1e-2 && (plug[1] - 20.0).abs() < 1e-2);
    }

    #[test]
    fn forty_five_degree_yaw_rotates_bounds_and_keeps_plug_at_exit() {
        let diag = std::f64::consts::FRAC_1_SQRT_2;
        let exit = [20.0 * diag, 20.0 * diag];
        let parts = build(&battery(exit, 45.0), None);
        let pouch_extent = (15.0 * diag + 6.0 * diag) as f32;
        let (low, high) = xy_bounds(&parts[0]);
        assert_xy(
            low,
            high,
            [-pouch_extent, -pouch_extent],
            [pouch_extent, pouch_extent],
        );
        let plug = center(&parts[3]);
        assert!((plug[0] - exit[0] as f32).abs() < 1e-2 && (plug[1] - exit[1] as f32).abs() < 1e-2);
    }

    #[test]
    fn posed_battery_maps_parts_onto_the_tilted_plane() {
        let parts = build(&battery([20.0, 0.0], 0.0), Some(tilt_pose([0.0, 0.0, 0.0])));
        // pouch, seal strip, cable, JST plug
        assert_eq!(parts.len(), 4);

        // The tilted pouch spans the cell's 30x12 footprint in world X/Z and
        // its 3 mm thickness in world Y.
        let (low, high) = bounds3(&parts[0]);
        assert!((low[0] + 15.0).abs() < 1e-3 && (high[0] - 15.0).abs() < 1e-3);
        assert!((low[1] + 1.5).abs() < 1e-3 && (high[1] - 1.5).abs() < 1e-3);
        assert!((low[2] + 6.0).abs() < 1e-3 && (high[2] - 6.0).abs() < 1e-3);

        // Every transformed normal stays unit length and at least one follows
        // the tilted +Z axis (world +Y).
        let normals = &parts[0].normals;
        assert!(!normals.is_empty());
        assert!(normals.iter().all(|n| (magnitude(*n) - 1.0).abs() < 1e-4));
        assert!(
            normals
                .iter()
                .any(|n| n[0].abs() < 1e-4 && (n[1] - 1.0).abs() < 1e-4 && n[2].abs() < 1e-4)
        );

        // Seal strip sits just inside the +X edge on the tilted plane.
        assert_near(centroid3(&parts[1]), [14.0, 0.0, 0.0]);
        // The cable stroke is coplanar with the pouch (local z = 0).
        assert!(parts[2].positions.iter().all(|p| p[1].abs() < 1e-3));
        // The plug follows the cable exit on the tilted plane.
        assert_near(centroid3(&parts[3]), [20.0, 0.0, 0.0]);
    }

    #[test]
    fn posed_battery_ignores_z_center_and_rides_the_pose_origin() {
        let cell = battery([20.0, 0.0], 0.0);
        let low = battery_parts(&cell, -40.0, Some(tilt_pose([0.0, 0.0, -3.1])), POUCH)
            .expect("posed battery");
        let high = battery_parts(&cell, 40.0, Some(tilt_pose([0.0, 0.0, -3.1])), POUCH)
            .expect("posed battery");
        assert_eq!(low, high);
        let base = build(&cell, Some(tilt_pose([0.0, 0.0, 0.0])));
        for (base, shifted) in base[0].positions.iter().zip(&low[0].positions) {
            assert_near(*shifted, [base[0], base[1], base[2] - 3.1]);
        }
    }

    #[test]
    fn non_finite_or_non_rigid_pose_falls_back_to_the_legacy_horizontal_path() {
        let cell = battery([20.0, 0.0], 0.0);
        let legacy = build(&cell, None);
        let bad_poses = [
            Pose3 {
                origin: vec3(f64::NAN, 0.0, 0.0),
                ..tilt_pose([20.0, 0.0, -3.1])
            },
            Pose3 {
                origin: vec3(0.0, 0.0, 0.0),
                x_axis: vec3(0.0, 0.0, 0.0),
                y_axis: vec3(0.0, 0.0, 0.0),
                z_axis: vec3(0.0, 0.0, 0.0),
            },
            Pose3 {
                x_axis: vec3(2.0, 0.0, 0.0),
                ..tilt_pose([20.0, 0.0, -3.1])
            },
            Pose3 {
                x_axis: vec3(1.0, 0.0, 0.0),
                y_axis: vec3(0.0, 1.0, 0.0),
                z_axis: vec3(0.0, 0.0, -1.0),
                ..tilt_pose([20.0, 0.0, -3.1])
            },
        ];
        for bad_pose in bad_poses {
            let posed = build(&cell, Some(bad_pose));
            assert_eq!(legacy.len(), posed.len());
            for (expected, actual) in legacy.iter().zip(&posed) {
                assert_eq!(bits(&expected.positions), bits(&actual.positions));
                assert_eq!(bits(&expected.normals), bits(&actual.normals));
            }
        }
    }

    #[test]
    fn mesh_entry_is_one_vertex_coloured_battery_body() {
        let cell = battery([20.0, 0.0], 30.0);
        let parts = build(&cell, None);
        let entry = build_battery_mesh(&cell, -1.5, None, POUCH).expect("battery entry");
        assert_eq!(entry.id, "battery");
        assert_eq!(entry.explosion_group.as_deref(), Some("battery"));
        assert_eq!(entry.color, None);
        let vertices: usize = parts.iter().map(|part| part.positions.len()).sum();
        assert_eq!(entry.positions.len(), vertices * 3);
        assert!(entry.positions.len().is_multiple_of(9));
        assert_eq!(entry.normals.len(), entry.positions.len());
        let colors = entry.colors.as_deref().expect("vertex colours");
        assert_eq!(colors.len(), entry.positions.len());
        assert_eq!(&colors[..3], &POUCH_RGB);
        assert_eq!(&colors[colors.len() - 3..], &PLUG_COLOR);
        assert!(colors.as_chunks::<3>().0.contains(&SEAL_COLOR));
        assert!(colors.as_chunks::<3>().0.contains(&CABLE_COLOR));
    }

    #[test]
    fn exit_on_the_edge_drops_the_cable_and_invalid_cells_build_nothing() {
        // The exit sits exactly on the +X edge midpoint: no cable segment.
        assert_eq!(build(&battery([15.0, 0.0], 0.0), None).len(), 3);
        let mut flat = battery([20.0, 0.0], 0.0);
        flat.size.z = 0.0;
        assert!(build_battery_mesh(&flat, 0.0, None, POUCH).is_none());
        let mut lost = battery([20.0, 0.0], 0.0);
        lost.at.x = f64::INFINITY;
        assert!(build_battery_mesh(&lost, 0.0, None, POUCH).is_none());
        assert!(build_battery_mesh(&battery([20.0, 0.0], 0.0), f32::NAN, None, POUCH).is_none());
    }
}
