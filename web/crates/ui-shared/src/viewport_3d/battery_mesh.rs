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
struct BatteryPart {
    positions: Vec<Vec3f>,
    normals: Vec<Vec3f>,
    color: Vec3f,
}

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
    let at = [battery.at.x as f32, battery.at.y as f32];
    let size = [
        battery.size.x as f32,
        battery.size.y as f32,
        battery.size.z as f32,
    ];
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
    let (ldx, ldy) = (
        (exit[0] - at[0]) * cos + (exit[1] - at[1]) * sin,
        -(exit[0] - at[0]) * sin + (exit[1] - at[1]) * cos,
    );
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
    if let Some(pose) = pose.filter(is_rigid) {
        let c = |v: Vec3| [v.x as f32, v.y as f32, v.z as f32];
        let (x, y, z, o) = (
            c(pose.x_axis),
            c(pose.y_axis),
            c(pose.z_axis),
            c(pose.origin),
        );
        let xf = |part: &mut BatteryPart, a: [f32; 2]| {
            for p in &mut part.positions {
                let (px, py, pz) = (p[0] + a[0], p[1] + a[1], p[2]);
                *p = [
                    px * x[0] + py * y[0] + pz * z[0] + o[0],
                    px * x[1] + py * y[1] + pz * z[1] + o[1],
                    px * x[2] + py * y[2] + pz * z[2] + o[2],
                ];
            }
            for n in &mut part.normals {
                let v = [
                    n[0] * x[0] + n[1] * y[0] + n[2] * z[0],
                    n[0] * x[1] + n[1] * y[1] + n[2] * z[1],
                    n[0] * x[2] + n[1] * y[2] + n[2] * z[2],
                ];
                *n = if dot(v, v) > 1e-12 { normalize(v) } else { v };
            }
        };
        let mut pouch_part = box_part(size, pouch);
        xf(&mut pouch_part, [0.0, 0.0]);
        let mut seal_part = box_part(seal_size, SEAL_COLOR);
        xf(&mut seal_part, seal_local);
        let cable = ([ldx, ldy], edge);
        let cable_part = (cable.0[0] - cable.1[0]).hypot(cable.0[1] - cable.1[1]) > 1e-3;
        let cable = cable_part.then(|| {
            let mut c = cable_quad(edge, [ldx, ldy], 0.0);
            xf(&mut c, [0.0, 0.0]);
            c
        });
        let mut plug_part = box_part(plug_size, PLUG_COLOR);
        xf(&mut plug_part, [ldx, ldy]);
        return Some(join4(pouch_part, seal_part, cable, plug_part));
    }
    if !z_center.is_finite() {
        return None;
    }
    let [x, y] = at;
    let rot = |p: [f32; 2]| [x + p[0] * cos - p[1] * sin, y + p[0] * sin + p[1] * cos];
    // Exact unrotated arithmetic at zero yaw keeps the fast path bit-identical.
    let seal_at = if theta == 0.0 {
        if along_x {
            [x + sign * hx - sign, y]
        } else {
            [x, y + sign * hy - sign]
        }
    } else {
        rot(seal_local)
    };
    let xf = |part: &mut BatteryPart, a: [f32; 2]| {
        if theta == 0.0 {
            for p in &mut part.positions {
                p[0] += a[0];
                p[1] += a[1];
                p[2] += z_center;
            }
        } else {
            for p in &mut part.positions {
                let [px, py, pz] = *p;
                *p = [
                    cos * px + -sin * py + a[0],
                    sin * px + cos * py + a[1],
                    pz + z_center,
                ];
            }
            for n in &mut part.normals {
                let [nx, ny, nz] = *n;
                *n = normalize([nx * cos - ny * sin, nx * sin + ny * cos, nz]);
            }
        }
    };
    let mut pouch_part = box_part(size, pouch);
    xf(&mut pouch_part, [x, y]);
    let mut seal_part = box_part(seal_size, SEAL_COLOR);
    xf(&mut seal_part, seal_at);
    let edge_w = rot(edge);
    let cable = (exit[0] - edge_w[0]).hypot(exit[1] - edge_w[1]) > 1e-3;
    let cable = cable.then(|| cable_quad(edge_w, exit, z_center));
    let mut plug_part = box_part(plug_size, PLUG_COLOR);
    xf(&mut plug_part, exit);
    Some(join4(pouch_part, seal_part, cable, plug_part))
}

/// Pouch, seal, cable-if-needed, plug in display order.
fn join4(
    pouch: BatteryPart,
    seal: BatteryPart,
    cable: Option<BatteryPart>,
    plug: BatteryPart,
) -> Vec<BatteryPart> {
    let mut parts = vec![pouch, seal];
    parts.extend(cable);
    parts.push(plug);
    parts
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
    let mut part = BatteryPart {
        color,
        ..BatteryPart::default()
    };
    for f in faces {
        for t in [[f[0], f[1], f[2]], [f[0], f[2], f[3]]] {
            let (a, b, c) = (v[t[0]], v[t[1]], v[t[2]]);
            part.positions.extend([a, b, c]);
            part.normals
                .extend([normalize(cross(sub(b, a), sub(c, a))); 3]);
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
    BatteryPart {
        positions: vec![
            at(from, -1.0),
            at(to, -1.0),
            at(to, 1.0),
            at(from, -1.0),
            at(to, 1.0),
            at(from, 1.0),
        ],
        normals: vec![[0.0, 0.0, 1.0]; 6],
        color: CABLE_COLOR,
    }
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
            preset: None,
        }
    }

    fn build(cell: &MechanicalBattery, pose: Option<Pose3>) -> Vec<BatteryPart> {
        battery_parts(cell, -1.5, pose, POUCH).expect("battery builds")
    }

    fn bounds(p: &BatteryPart) -> (Vec3f, Vec3f) {
        let mut low = [f32::INFINITY; 3];
        let mut high = [f32::NEG_INFINITY; 3];
        for pt in &p.positions {
            for i in 0..3 {
                low[i] = low[i].min(pt[i]);
                high[i] = high[i].max(pt[i]);
            }
        }
        (low, high)
    }

    fn xy(p: &BatteryPart) -> [f32; 4] {
        let (low, high) = bounds(p);
        [low[0], low[1], high[0], high[1]]
    }

    fn bits(ps: &[Vec3f]) -> Vec<[u32; 3]> {
        ps.iter().map(|p| p.map(f32::to_bits)).collect()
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

    fn near(a: Vec3f, e: Vec3f) {
        for (x, y) in a.iter().zip(e) {
            assert!((x - y).abs() < 1e-3, "expected {e:?}, got {a:?}");
        }
    }

    #[test]
    fn zero_yaw_preserves_axis_aligned_pouch_seal_and_plug() {
        let parts = build(&battery([20.0, 0.0], 0.0), None);
        assert_eq!(parts.len(), 4);
        assert_eq!(xy(&parts[0]), [-15.0, -6.0, 15.0, 6.0]);
        assert_eq!(xy(&parts[1]), [13.0, -5.5, 15.0, 5.5]);
        assert_eq!(xy(&parts[3]), [17.75, -3.0, 22.25, 3.0]);
        assert_eq!(bounds(&parts[0]), ([-15.0, -6.0, -3.0], [15.0, 6.0, 0.0]));
        assert_eq!(
            bits(&parts[0].normals),
            bits(&box_part([30.0, 12.0, 3.0], POUCH_RGB).normals)
        );
    }

    #[test]
    fn yaw_turns_pouch_and_tracks_rotated_exit() {
        let parts = build(&battery([0.0, 20.0], 90.0), None);
        let b = xy(&parts[0]);
        assert!((b[0] + 6.0).abs() < 1e-2 && (b[2] - 6.0).abs() < 1e-2);
        assert!((b[1] + 15.0).abs() < 1e-2 && (b[3] - 15.0).abs() < 1e-2);
        let s = xy(&parts[1]);
        assert!((s[0] + 5.5).abs() < 1e-2 && (s[2] - 5.5).abs() < 1e-2);
        assert!((s[1] - 13.0).abs() < 1e-2 && (s[3] - 15.0).abs() < 1e-2);
        let plug = xy(&parts[3]);
        assert!((plug[0] + plug[2]).abs() < 2e-2 && (plug[1] + plug[3] - 40.0).abs() < 2e-2);
        let d = std::f64::consts::FRAC_1_SQRT_2;
        let exit = [20.0 * d, 20.0 * d];
        let parts = build(&battery(exit, 45.0), None);
        let e = (15.0 * d + 6.0 * d) as f32;
        let b = xy(&parts[0]);
        assert!((b[0] + e).abs() < 1e-2 && (b[2] - e).abs() < 1e-2);
        let plug = xy(&parts[3]);
        let (cx, cy) = ((plug[0] + plug[2]) / 2.0, (plug[1] + plug[3]) / 2.0);
        assert!((cx - exit[0] as f32).abs() < 1e-2 && (cy - exit[1] as f32).abs() < 1e-2);
    }

    #[test]
    fn posed_battery_maps_parts_onto_tilted_plane() {
        let parts = build(&battery([20.0, 0.0], 0.0), Some(tilt([0.0, 0.0, 0.0])));
        assert_eq!(parts.len(), 4);
        let (low, high) = bounds(&parts[0]);
        assert!((low[0] + 15.0).abs() < 1e-3 && (high[0] - 15.0).abs() < 1e-3);
        assert!((low[1] + 1.5).abs() < 1e-3 && (high[1] - 1.5).abs() < 1e-3);
        assert!((low[2] + 6.0).abs() < 1e-3 && (high[2] - 6.0).abs() < 1e-3);
        let ns = &parts[0].normals;
        assert!(ns.iter().all(|n| (dot(*n, *n).sqrt() - 1.0).abs() < 1e-4));
        assert!(
            ns.iter()
                .any(|n| n[0].abs() < 1e-4 && (n[1] - 1.0).abs() < 1e-4)
        );
        let (slow, shigh) = bounds(&parts[1]);
        near(
            [
                (slow[0] + shigh[0]) / 2.0,
                (slow[1] + shigh[1]) / 2.0,
                (slow[2] + shigh[2]) / 2.0,
            ],
            [14.0, 0.0, 0.0],
        );
        assert!(parts[2].positions.iter().all(|p| p[1].abs() < 1e-3));
        let (plow, phigh) = bounds(&parts[3]);
        near(
            [
                (plow[0] + phigh[0]) / 2.0,
                (plow[1] + phigh[1]) / 2.0,
                (plow[2] + phigh[2]) / 2.0,
            ],
            [20.0, 0.0, 0.0],
        );
    }

    #[test]
    fn posed_ignores_z_center_and_bad_pose_falls_back() {
        let cell = battery([20.0, 0.0], 0.0);
        let low = battery_parts(&cell, -40.0, Some(tilt([0.0, 0.0, -3.1])), POUCH).expect("posed");
        let high = battery_parts(&cell, 40.0, Some(tilt([0.0, 0.0, -3.1])), POUCH).expect("posed");
        assert_eq!(low, high);
        let legacy = build(&cell, None);
        let v = |x, y, z| Vec3 { x, y, z };
        let bad = [
            Pose3 {
                origin: v(f64::NAN, 0.0, 0.0),
                ..tilt([0.0, 0.0, 0.0])
            },
            Pose3 {
                origin: v(0.0, 0.0, 0.0),
                x_axis: v(0.0, 0.0, 0.0),
                y_axis: v(0.0, 0.0, 0.0),
                z_axis: v(0.0, 0.0, 0.0),
            },
            Pose3 {
                x_axis: v(2.0, 0.0, 0.0),
                ..tilt([0.0, 0.0, 0.0])
            },
            Pose3 {
                z_axis: v(0.0, 0.0, -1.0),
                ..tilt([0.0, 0.0, 0.0])
            },
        ];
        for pose in bad {
            let posed = build(&cell, Some(pose));
            assert_eq!(legacy.len(), posed.len());
            for (e, a) in legacy.iter().zip(&posed) {
                assert_eq!(bits(&e.positions), bits(&a.positions));
                assert_eq!(bits(&e.normals), bits(&a.normals));
            }
        }
    }

    #[test]
    fn mesh_entry_is_one_vertex_coloured_body_and_edge_drops_cable() {
        let cell = battery([20.0, 0.0], 30.0);
        let parts = build(&cell, None);
        let entry = build_battery_mesh(&cell, -1.5, None, POUCH).expect("entry");
        assert_eq!(entry.id, "battery");
        assert_eq!(entry.explosion_group.as_deref(), Some("battery"));
        assert_eq!(entry.color, None);
        let verts: usize = parts.iter().map(|p| p.positions.len()).sum();
        assert_eq!(entry.positions.len(), verts * 3);
        assert!(entry.positions.len().is_multiple_of(9));
        let colors = entry.colors.as_deref().expect("colours");
        assert_eq!(&colors[..3], &POUCH_RGB);
        assert_eq!(&colors[colors.len() - 3..], &PLUG_COLOR);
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
