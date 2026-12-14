//! Pure vertex-coloured battery cell mesh: pouch, seal strip, cable and JST
//! plug, ported from the renderer so the case scene and live drag proxies can
//! emit the battery as one regular `"battery"` body.
//!
//! Positions and normals keep the renderer's float results, including the
//! translation-only zero-yaw path. The cable is a flat butt-capped quad, the
//! shape the renderer's two-point stroke tessellates to.

use std::rc::Rc;

use boardstudio_model::model::{MechanicalBattery, Pose3, Vec3};
use boardstudio_web_host::renderer_host::SceneMeshEntry;

/// Scene body id and explosion group of the battery cell.
pub const BATTERY_MESH_ID: &str = "battery";
const SEAL_COLOR: [f32; 3] = [0.9, 0.74, 0.56];
const CABLE_COLOR: [f32; 3] = [0.81, 0.25, 0.22];
const PLUG_COLOR: [f32; 3] = [0.93, 0.91, 0.86];
const CABLE_WIDTH: f32 = 0.45;
type Vec3f = [f32; 3];

#[derive(Clone, Debug, Default, PartialEq)]
struct BatteryPart(Vec<Vec3f>, Vec<Vec3f>, Vec3f);

/// Builds the 4-part battery body as one vertex-coloured `"battery"` entry.
/// Flat cells centre on `z_center` with yaw about world Z; a valid rigid
/// `pose` folds in yaw, tilt and height, so `z_center` is unused.
pub fn build_battery_mesh(
    battery: &MechanicalBattery,
    z_center: f32,
    pose: Option<Pose3>,
    pouch_color: [f32; 4],
) -> Option<SceneMeshEntry> {
    let parts = battery_parts(battery, z_center, pose, pouch_color)?;
    let (mut positions, mut normals, mut colors) = (Vec::new(), Vec::new(), Vec::new());
    for part in &parts {
        positions.extend(part.0.iter().flatten());
        normals.extend(part.1.iter().flatten());
        colors.extend(part.0.iter().flat_map(|_| part.2));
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
    let at = [battery.at.x as f32, battery.at.y as f32];
    let s = &battery.size;
    let size = [s.x as f32, s.y as f32, s.z as f32];
    let exit = [battery.cable_exit.x as f32, battery.cable_exit.y as f32];
    if !size.iter().all(|v| v.is_finite() && *v > 0.0)
        || !at.iter().chain(&exit).all(|v| v.is_finite())
    {
        return None;
    }
    let deg = battery.angle_deg as f32;
    let theta = if deg.is_finite() {
        deg.to_radians()
    } else {
        0.0
    };
    let (cos, sin) = (theta.cos(), theta.sin());
    let (hx, hy) = (size[0] / 2.0, size[1] / 2.0);
    let (dx, dy) = (exit[0] - at[0], exit[1] - at[1]);
    let (ldx, ldy) = (dx * cos + dy * sin, -dx * sin + dy * cos);
    let along_x = ldx.abs() * hy >= ldy.abs() * hx;
    let sign = if along_x { ldx.signum() } else { ldy.signum() };
    let sh = size[2] + 0.2;
    let longs = [(size[0] - 1.0).max(0.5), (size[1] - 1.0).max(0.5)];
    let i = along_x as usize;
    let edge = [
        [ldx.clamp(-hx, hx), sign * hy],
        [sign * hx, ldy.clamp(-hy, hy)],
    ][i];
    let seal_local = [[0.0, sign * hy - sign], [sign * hx - sign, 0.0]][i];
    let seal_size = [[longs[0], 2.0, sh], [2.0, longs[1], sh]][i];
    let plug_size = [[6.0, 4.5, 3.0], [4.5, 6.0, 3.0]][i];
    let pouch = [pouch_color[0], pouch_color[1], pouch_color[2]];
    // One rigid frame for sloped poses and all flats (zero yaw uses the
    // identity rotation, so positions stay bit-identical; normals skip the
    // renormalization only on the exact zero path).
    let c = |v: Vec3| [v.x as f32, v.y as f32, v.z as f32];
    let rigid = pose.filter(is_rigid);
    let flat = z_center.is_finite().then(|| {
        (
            [[cos, sin, 0.0], [-sin, cos, 0.0], [0.0, 0.0, 1.0]],
            [at[0], at[1], z_center],
        )
    });
    let frame = rigid
        .map(|p| ([c(p.x_axis), c(p.y_axis), c(p.z_axis)], c(p.origin)))
        .or(flat);
    let ([x, y, z], o) = frame?;
    let is_flat_zero = rigid.is_none() && theta == 0.0;
    let xf = |part: &mut BatteryPart, a: [f32; 2]| {
        for p in &mut part.0 {
            let (px, py, pz) = (p[0] + a[0], p[1] + a[1], p[2]);
            *p = [
                px * x[0] + py * y[0] + pz * z[0] + o[0],
                px * x[1] + py * y[1] + pz * z[1] + o[1],
                px * x[2] + py * y[2] + pz * z[2] + o[2],
            ];
        }
        if !is_flat_zero {
            for n in &mut part.1 {
                let v = [
                    n[0] * x[0] + n[1] * y[0] + n[2] * z[0],
                    n[0] * x[1] + n[1] * y[1] + n[2] * z[1],
                    n[0] * x[2] + n[1] * y[2] + n[2] * z[2],
                ];
                *n = if dot(v, v) > 1e-12 { normalize(v) } else { v };
            }
        }
    };
    let mut parts = vec![box_part(size, pouch), box_part(seal_size, SEAL_COLOR)];
    xf(&mut parts[0], [0.0, 0.0]);
    xf(&mut parts[1], seal_local);
    if (ldx - edge[0]).hypot(ldy - edge[1]) > 1e-3 {
        let mut c = cable_quad(edge, [ldx, ldy], 0.0);
        xf(&mut c, [0.0, 0.0]);
        parts.push(c);
    }
    let mut plug = box_part(plug_size, PLUG_COLOR);
    xf(&mut plug, [ldx, ldy]);
    parts.push(plug);
    Some(parts)
}

fn is_rigid(pose: &Pose3) -> bool {
    let c = |v: Vec3| [v.x as f32, v.y as f32, v.z as f32];
    let (x, y, z, o) = (
        c(pose.x_axis),
        c(pose.y_axis),
        c(pose.z_axis),
        c(pose.origin),
    );
    [x, y, z, o].iter().flatten().all(|v| v.is_finite())
        && [x, y, z]
            .iter()
            .all(|a| (dot(*a, *a).sqrt() - 1.0).abs() <= 1e-3)
        && dot(x, y).abs() <= 1e-3
        && dot(y, z).abs() <= 1e-3
        && dot(z, x).abs() <= 1e-3
        && (dot(cross(x, y), z) - 1.0).abs() <= 1e-3
}

/// Axis-aligned box centred on the origin in the renderer's face order.
fn box_part(size: Vec3f, color: Vec3f) -> BatteryPart {
    let h = size.map(|v| v / 2.0);
    let v = [
        [-h[0], -h[1], -h[2]],
        [h[0], -h[1], -h[2]],
        [h[0], h[1], -h[2]],
        [-h[0], h[1], -h[2]],
        [-h[0], -h[1], h[2]],
        [h[0], -h[1], h[2]],
        [h[0], h[1], h[2]],
        [-h[0], h[1], h[2]],
    ];
    let faces = [
        [0, 1, 2, 3],
        [4, 7, 6, 5],
        [0, 4, 5, 1],
        [1, 5, 6, 2],
        [2, 6, 7, 3],
        [4, 0, 3, 7],
    ];
    let mut part = BatteryPart(Vec::new(), Vec::new(), color);
    for f in faces {
        for t in [[f[0], f[1], f[2]], [f[0], f[2], f[3]]] {
            let (a, b, c) = (v[t[0]], v[t[1]], v[t[2]]);
            part.0.extend([a, b, c]);
            part.1.extend([normalize(cross(sub(b, a), sub(c, a))); 3]);
        }
    }
    part
}

/// Butt-capped cable quad of `CABLE_WIDTH` at height `z`, facing +Z.
fn cable_quad(from: [f32; 2], to: [f32; 2], z: f32) -> BatteryPart {
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let s = CABLE_WIDTH / 2.0 / dx.hypot(dy);
    let (nx, ny) = (-dy * s, dx * s);
    let at = |p: [f32; 2], side: f32| [p[0] + side * nx, p[1] + side * ny, z];
    let a = at(from, -1.0);
    let b = at(to, -1.0);
    let c = at(to, 1.0);
    let d = at(from, 1.0);
    BatteryPart(
        vec![a, b, c, a, c, d],
        vec![[0.0, 0.0, 1.0]; 6],
        CABLE_COLOR,
    )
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
fn normalize(v: Vec3f) -> Vec3f {
    let s = 1.0 / dot(v, v).sqrt();
    v.map(|x| x * s)
}

#[cfg(test)]
mod battery_rotation_tests {
    use super::*;
    use boardstudio_model::model::{Vec2, Vec3};

    const POUCH: [f32; 4] = [0.76, 0.43, 0.24, 1.0];
    const POUCH_RGB: Vec3f = [0.76, 0.43, 0.24];

    fn battery(exit: [f64; 2], angle: f64) -> MechanicalBattery {
        MechanicalBattery {
            cable_width: None,
            size: Vec3 {
                x: 30.0,
                y: 12.0,
                z: 3.0,
            },
            at: Vec2 { x: 0.0, y: 0.0 },
            cable_exit: Vec2 {
                x: exit[0],
                y: exit[1],
            },
            angle_deg: angle,
            recess_in_wedge: true,
            follow_underside: false,
            recess_in_floor: false,
            preset: None,
            placement: boardstudio_model::model::BatteryPlacement::Manual,
        }
    }

    fn build(cell: &MechanicalBattery, pose: Option<Pose3>) -> Vec<BatteryPart> {
        battery_parts(cell, -1.5, pose, POUCH).expect("battery builds")
    }

    fn bounds(p: &BatteryPart) -> (Vec3f, Vec3f) {
        let mut b = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for pt in &p.0 {
            b.0 = std::array::from_fn(|i| b.0[i].min(pt[i]));
            b.1 = std::array::from_fn(|i| b.1[i].max(pt[i]));
        }
        b
    }

    fn tilt(o: [f64; 3]) -> Pose3 {
        let v = |x, y, z| Vec3 { x, y, z };
        Pose3 {
            origin: v(o[0], o[1], o[2]),
            x_axis: v(1.0, 0.0, 0.0),
            y_axis: v(0.0, 0.0, -1.0),
            z_axis: v(0.0, 1.0, 0.0),
        }
    }

    #[test]
    fn flat_yaw_keeps_exact_zero_and_turns_with_exit() {
        let parts = build(&battery([20.0, 0.0], 0.0), None);
        assert_eq!(parts.len(), 4);
        assert_eq!(bounds(&parts[0]), ([-15.0, -6.0, -3.0], [15.0, 6.0, 0.0]));
        let (sl, sh) = bounds(&parts[1]);
        assert_eq!((sl[0], sl[1], sh[0], sh[1]), (13.0, -5.5, 15.0, 5.5));
        let (pl, ph) = bounds(&parts[3]);
        assert!((pl[0] - 17.75).abs() < 1e-4 && (ph[0] - 22.25).abs() < 1e-4);
        assert_eq!(parts[0].1, box_part([30.0, 12.0, 3.0], POUCH_RGB).1);
        let parts = build(&battery([0.0, 20.0], 90.0), None);
        let (l, h) = bounds(&parts[0]);
        assert!((l[0] + 6.0).abs() < 1e-2 && (h[0] - 6.0).abs() < 1e-2);
        assert!((l[1] + 15.0).abs() < 1e-2 && (h[1] - 15.0).abs() < 1e-2);
        let (l, h) = bounds(&parts[3]);
        assert!(((l[0] + h[0]) / 2.0).abs() < 1e-2 && (((l[1] + h[1]) / 2.0 - 20.0).abs() < 1e-2));
        let d = std::f64::consts::FRAC_1_SQRT_2;
        let parts = build(&battery([20.0 * d, 20.0 * d], 45.0), None);
        let (l, h) = bounds(&parts[0]);
        assert!((l[0] + (21.0 * d) as f32).abs() < 1e-2 && (h[0] - (21.0 * d) as f32).abs() < 1e-2);
        let (l, h) = bounds(&parts[3]);
        let (cx, cy) = ((l[0] + h[0]) / 2.0, (l[1] + h[1]) / 2.0);
        assert!((cx - (20.0 * d) as f32).abs() < 1e-2 && (cy - (20.0 * d) as f32).abs() < 1e-2);
    }

    #[test]
    fn posed_tilt_ignores_z_and_bad_pose_falls_back() {
        let cell = battery([20.0, 0.0], 0.0);
        let t = tilt([0.0, 0.0, 0.0]);
        let parts = build(&cell, Some(t));
        assert_eq!(parts.len(), 4);
        let (l, h) = bounds(&parts[0]);
        assert!((l[0] + 15.0).abs() < 1e-3 && (h[0] - 15.0).abs() < 1e-3);
        assert!((l[1] + 1.5).abs() < 1e-3 && (h[1] - 1.5).abs() < 1e-3);
        let ns = &parts[0].1;
        assert!(ns.iter().all(|n| (dot(*n, *n).sqrt() - 1.0).abs() < 1e-4));
        assert!(ns.contains(&[0.0, 1.0, 0.0]));
        assert!(parts[2].0.iter().all(|p| p[1].abs() < 1e-3));
        let low = battery_parts(&cell, -40.0, Some(tilt([0.0, 0.0, -3.1])), POUCH).expect("p");
        let high = battery_parts(&cell, 40.0, Some(tilt([0.0, 0.0, -3.1])), POUCH).expect("p");
        assert_eq!(low, high);
        let v = |x, y, z| Vec3 { x, y, z };
        let mut zero = t;
        zero.x_axis = v(0.0, 0.0, 0.0);
        zero.y_axis = v(0.0, 0.0, 0.0);
        zero.z_axis = v(0.0, 0.0, 0.0);
        let mut nan = t;
        nan.origin = v(f64::NAN, 0.0, 0.0);
        let mut scaled = t;
        scaled.x_axis = v(2.0, 0.0, 0.0);
        let mut flipped = t;
        flipped.z_axis = v(0.0, 0.0, -1.0);
        for pose in [zero, nan, scaled, flipped] {
            assert_eq!(build(&cell, None), build(&cell, Some(pose)));
        }
    }

    #[test]
    fn entry_is_coloured_body_and_edge_drops_cable() {
        let entry =
            build_battery_mesh(&battery([20.0, 0.0], 30.0), -1.5, None, POUCH).expect("entry");
        assert!(entry.id == "battery" && entry.explosion_group.as_deref() == Some("battery"));
        assert_eq!(entry.color, None);
        assert!(entry.positions.len().is_multiple_of(9));
        assert_eq!(entry.normals.len(), entry.positions.len());
        let colors = entry.colors.as_deref().expect("colours");
        assert_eq!(&colors[..3], &POUCH_RGB[..]);
        assert_eq!(&colors[colors.len() - 3..], &PLUG_COLOR[..]);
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
