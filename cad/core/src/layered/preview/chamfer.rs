//! Fast triangle-mesh perimeter beveling (`BodyOp::PerimeterChamfer`) for layered preview.

use super::super::{
    bands::canonical_f64_bits,
    brep3d::{B_REP_EPS, geom::point_in_poly_2d},
    chamfer_geom::inset_ccw_polygon,
    tessellation::triangulate_planar_rings,
};
use super::ring::Triangle;
use super::surface::Components;
use crate::mesh::{Point3, Vector3};
use cgmath::{EuclideanSpace, InnerSpace};
use spade::Point2;
use std::collections::{BTreeMap, HashMap, HashSet};

type Key = [u64; 3];

fn key(p: Point3) -> Key {
    [p.x, p.y, p.z].map(canonical_f64_bits)
}

fn tri_normal(tri: &Triangle) -> Option<Vector3> {
    let n = (tri[1] - tri[0]).cross(tri[2] - tri[0]);
    let len = n.magnitude();
    (len.is_finite() && len > 1e-12).then(|| n / len)
}

fn z_on_plane(origin: Point3, unit_n: Vector3, x: f64, y: f64) -> f64 {
    if unit_n.x == 0.0 && unit_n.y == 0.0 {
        origin.z
    } else {
        (origin.to_vec().dot(unit_n) - x * unit_n.x - y * unit_n.y) / unit_n.z
    }
}

fn orthonormal_frame(unit_n: Vector3) -> (Vector3, Vector3) {
    let basis = if unit_n.x.abs() <= unit_n.y.abs() && unit_n.x.abs() <= unit_n.z.abs() {
        Vector3::unit_x()
    } else if unit_n.y.abs() <= unit_n.z.abs() {
        Vector3::unit_y()
    } else {
        Vector3::unit_z()
    };
    let u = basis.cross(unit_n).normalize();
    let v = unit_n.cross(u);
    (u, v)
}

fn split_shells(triangles: &[Triangle]) -> Vec<Vec<Triangle>> {
    let mut components = Components::default();
    let mut edge_owner: HashMap<(Key, Key), usize> = HashMap::with_capacity(triangles.len() * 2);
    for tri in triangles {
        let id = components.add();
        let keys = tri.map(key);
        for (a, b) in [(keys[0], keys[1]), (keys[1], keys[2]), (keys[2], keys[0])] {
            let edge_key = if a <= b { (a, b) } else { (b, a) };
            match edge_owner.get(&edge_key) {
                Some(&owner) => components.join(id, owner),
                None => {
                    edge_owner.insert(edge_key, id);
                }
            }
        }
    }
    let mut grouped: BTreeMap<usize, Vec<Triangle>> = BTreeMap::new();
    for (idx, &tri) in triangles.iter().enumerate() {
        grouped.entry(components.root(idx)).or_default().push(tri);
    }
    grouped.into_values().collect()
}

fn select_target_plane(shell: &[Triangle], top: bool) -> Option<(Point3, Vector3)> {
    let mut min_z = f64::INFINITY;
    let mut max_z = f64::NEG_INFINITY;
    for tri in shell {
        for p in tri {
            min_z = min_z.min(p.z);
            max_z = max_z.max(p.z);
        }
    }
    if top {
        return Some((Point3::new(0.0, 0.0, max_z), Vector3::unit_z()));
    }
    for tri in shell {
        let Some(n) = tri_normal(tri) else {
            continue;
        };
        if n.z < -0.5 && n.x.hypot(n.y) > 1e-4 {
            let tri_min = tri.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
            if (tri_min - min_z).abs() <= B_REP_EPS {
                return Some((tri[0], n));
            }
        }
    }
    Some((Point3::new(0.0, 0.0, min_z), -Vector3::unit_z()))
}

fn chain_boundary_loops(boundary_edges: Vec<(Key, Key, Point3)>) -> Option<Vec<Vec<Point3>>> {
    let mut next_map: HashMap<Key, Vec<(Key, Point3)>> = HashMap::new();
    let mut pos_map: HashMap<Key, Point3> = HashMap::new();
    for (ka, kb, pa) in boundary_edges {
        pos_map.insert(ka, pa);
        next_map.entry(ka).or_default().push((kb, pa));
    }
    let mut loops = Vec::new();
    while let Some(&start) = next_map.keys().min() {
        let mut pts = Vec::new();
        let mut cur = start;
        loop {
            let candidates = next_map.get_mut(&cur)?;
            if candidates.len() != 1 {
                return None;
            }
            let (nxt, p_cur) = candidates.pop()?;
            next_map.remove(&cur);
            pts.push(p_cur);
            cur = nxt;
            if cur == start {
                break;
            }
        }
        if pts.len() < 3 {
            return None;
        }
        loops.push(pts);
    }
    Some(loops)
}

fn signed_xy_area2(pts: &[Point3]) -> f64 {
    let mut sum = 0.0;
    for i in 0..pts.len() {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        sum += a.x * b.y - a.y * b.x;
    }
    sum
}

pub(super) fn chamfer_triangles(triangles: &mut Vec<Triangle>, size: f64, top: bool) -> Option<()> {
    if !size.is_finite() || size <= B_REP_EPS || triangles.is_empty() {
        return None;
    }
    let shells = split_shells(triangles);
    let mut next_all = Vec::with_capacity(triangles.len() + 256);
    for shell in shells {
        next_all.extend(chamfer_shell(shell, size, top)?);
    }
    *triangles = next_all;
    Some(())
}

fn chamfer_shell(shell: Vec<Triangle>, size: f64, top: bool) -> Option<Vec<Triangle>> {
    let (origin, unit_n) = select_target_plane(&shell, top)?;
    let mut cap_indices = HashSet::new();
    for (idx, tri) in shell.iter().enumerate() {
        let n = tri_normal(tri)?;
        if n.dot(unit_n) > 1.0 - 1e-5 && tri.iter().all(|&p| (p - origin).dot(unit_n).abs() <= 1e-5)
        {
            cap_indices.insert(idx);
        }
    }
    if cap_indices.is_empty() {
        return None;
    }

    let mut directed_cap: HashMap<(Key, Key), Point3> = HashMap::new();
    for &idx in &cap_indices {
        let tri = shell[idx];
        let ks = tri.map(key);
        for (e, pa) in [
            ((ks[0], ks[1]), tri[0]),
            ((ks[1], ks[2]), tri[1]),
            ((ks[2], ks[0]), tri[2]),
        ] {
            if directed_cap.contains_key(&(e.1, e.0)) {
                directed_cap.remove(&(e.1, e.0));
            } else {
                directed_cap.insert(e, pa);
            }
        }
    }
    let boundary: Vec<(Key, Key, Point3)> = directed_cap
        .into_iter()
        .map(|((ka, kb), pa)| (ka, kb, pa))
        .collect();
    let loops = chain_boundary_loops(boundary)?;

    let mut outer_loops: Vec<Vec<Point3>> = Vec::new();
    let mut hole_loops: Vec<Vec<Point3>> = Vec::new();
    for mut loop_pts in loops {
        let area2 = signed_xy_area2(&loop_pts);
        let is_outer = if unit_n.z > 0.0 {
            area2 > 0.0
        } else {
            area2 < 0.0
        };
        if is_outer {
            if unit_n.z < 0.0 {
                loop_pts.reverse();
            }
            outer_loops.push(loop_pts);
        } else {
            hole_loops.push(loop_pts);
        }
    }
    let [first_loop, ..] = outer_loops.as_slice() else {
        return None;
    };
    let _ = first_loop;

    let dz = if top { -size } else { size };
    let mut outer_keys: HashSet<Key> = HashSet::new();
    for loop_pts in &outer_loops {
        for &p in loop_pts {
            outer_keys.insert(key(p));
        }
    }

    // Ensure every non-cap triangle edge leaving the chamfer boundary has headroom > size.
    for (idx, tri) in shell.iter().enumerate() {
        if cap_indices.contains(&idx) {
            continue;
        }
        let ks = tri.map(key);
        for (i, &k) in ks.iter().enumerate() {
            if !outer_keys.contains(&k) {
                continue;
            }
            let p_k = tri[i];
            for (j, &ok) in ks.iter().enumerate() {
                if j == i || outer_keys.contains(&ok) {
                    continue;
                }
                let p_other = tri[j];
                if (p_other.z - p_k.z) * dz.signum() <= size + 1e-5 {
                    return None;
                }
            }
        }
    }

    // Shift wall boundary vertices vertically on all non-cap triangles.
    let mut out = Vec::with_capacity(shell.len() + 64);
    for (idx, mut tri) in shell.into_iter().enumerate() {
        if cap_indices.contains(&idx) {
            continue;
        }
        for p in &mut tri {
            if outer_keys.contains(&key(*p)) {
                p.z += dz;
            }
        }
        out.push(tri);
    }

    let (u_hat, v_hat) = orthonormal_frame(unit_n);
    let proj_cap = |p: Point3| -> [f64; 2] {
        let d = p - origin;
        [d.dot(u_hat), d.dot(v_hat)]
    };

    let mut outer_data = Vec::with_capacity(outer_loops.len());
    for loop_pts in &outer_loops {
        let orig_2d: Vec<[f64; 2]> = loop_pts.iter().map(|p| [p.x, p.y]).collect();
        let inset = inset_ccw_polygon(&orig_2d, size).ok()?;
        let t_pts: Vec<Point3> = inset
            .points
            .iter()
            .map(|&[x, y]| Point3::new(x, y, z_on_plane(origin, unit_n, x, y)))
            .collect();
        let t_proj: Vec<[f64; 2]> = t_pts.iter().map(|&p| proj_cap(p)).collect();
        outer_data.push((loop_pts, inset, t_pts, t_proj, Vec::<&[Point3]>::new()));
    }

    for hole in &hole_loops {
        let h_pt = proj_cap(*hole.first()?);
        let owner = outer_data
            .iter_mut()
            .filter(|(_, _, _, poly, _)| point_in_poly_2d(h_pt, poly))
            .min_by_key(|(_, inset, _, _, _)| inset.points.len())?;
        for &p in hole {
            if !point_in_poly_2d(proj_cap(p), &owner.3) {
                return None;
            }
        }
        owner.4.push(hole.as_slice());
    }

    for (orig_pts, inset, t_pts, _, holes) in outer_data {
        let mut ring_2d = Vec::with_capacity(1 + holes.len());
        let mut pts_3d = Vec::new();

        // Cap outer ring: CCW around unit_n (when top == true, t_pts is already CCW around +Z;
        // when top == false, unit_n.z < 0, so reverse t_pts to be CCW around unit_n).
        let cap_outer: Vec<Point3> = if top {
            t_pts.clone()
        } else {
            let mut rev = t_pts.clone();
            rev.reverse();
            rev
        };
        let mut outer_2d = Vec::with_capacity(cap_outer.len());
        for &p in &cap_outer {
            let pr = proj_cap(p);
            outer_2d.push(Point2::new(pr[0], pr[1]));
            pts_3d.push(p);
        }
        ring_2d.push(outer_2d);
        for hole in holes {
            let mut hole_2d = Vec::with_capacity(hole.len());
            for &p in hole {
                let pr = proj_cap(p);
                hole_2d.push(Point2::new(pr[0], pr[1]));
                pts_3d.push(p);
            }
            ring_2d.push(hole_2d);
        }
        let faces = triangulate_planar_rings(ring_2d).ok()?;
        if faces.is_empty() {
            return None;
        }
        for indices in faces {
            out.push(indices.map(|i| pts_3d[i]));
        }

        // Bevel quads / fan triangles connecting shifted B_i to T_j.
        let m = orig_pts.len();
        for i in 0..m {
            let mut b0 = orig_pts[i];
            let mut b1 = orig_pts[(i + 1) % m];
            b0.z += dz;
            b1.z += dz;
            let (s_idx, e_idx) = inset.edge_spans[i];
            if s_idx == e_idx {
                let t = t_pts[s_idx];
                if top {
                    out.push([b0, b1, t]);
                } else {
                    out.push([b1, b0, t]);
                }
            } else {
                let t0 = t_pts[s_idx];
                let t1 = t_pts[e_idx];
                if top {
                    out.push([b0, b1, t1]);
                    out.push([b0, t1, t0]);
                } else {
                    out.push([b1, b0, t0]);
                    out.push([b1, t0, t1]);
                }
            }
        }
    }

    Some(out)
}
