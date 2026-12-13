//! Cylindrical cross-bore subtraction (`BodyOp::CrossBore`).
//!
//! Subtracts a finite `options.cross_bore_segments`-gon cylinder starting at
//! `origin` and extending along `axis` for `depth` mm:
//! 1. Each planar face whose AABB overlaps the bore cylinder has the cylinder's
//!    planar cross-section cut out (as a hole when strictly interior, or via 2D
//!    boolean difference when crossing face boundaries/holes to form notches or
//!    slots).
//! 2. Internal bore-tube faces and end-cap discs are clipped against the solid's
//!    planar cross-sections so bores automatically open into cavities, exit
//!    through side walls, or terminate with a blind end cap inside material.
//! 3. **Graze fallback:** if an oblique bore grazes a curved facet run or
//!    produces a degenerate/unclosed grazing intersection, the affected face is
//!    left uncut (keeping any valid rim feature loops on adjacent faces/tubes)
//!    rather than failing the preview.

use std::f64::consts::{PI, TAU};

use boardstudio_contracts::Vec3;
use i_overlay::core::overlay_rule::OverlayRule;

use crate::PreviewOptions;
use crate::clip::{
    PLANE_EPS, WELD_EPS, aabbs_overlap_3d, face_aabb, lift_2d, orient_2d_ring, orthonormal_frame,
    overlay_2d_shapes, point_in_face_2d, project_2d, signed_area_2d, slice_mesh_cap_faces, v_add,
    v_cross, v_dot, v_is_finite, v_lerp, v_scale, v_sub, v_try_normalize,
};
use crate::face::{Face, FaceLoop, FaceMesh};

const BORE_AREA_EPS: f64 = 1e-8;

struct BoreFrame {
    origin: Vec3,
    unit_axis: Vec3,
    u_bore: Vec3,
    v_bore: Vec3,
    radius: f64,
    depth: f64,
    n_seg: usize,
    rays: Vec<Vec3>,
    side_normals: Vec<Vec3>,
    d_chord: f64,
    half_chord: f64,
}

impl BoreFrame {
    fn new(
        origin: Vec3,
        axis: Vec3,
        radius: f64,
        depth: f64,
        options: &PreviewOptions,
    ) -> Result<Self, String> {
        if !v_is_finite(origin) || !v_is_finite(axis) {
            return Err("CrossBore has non-finite origin or axis".into());
        }
        if !radius.is_finite() || radius <= 1e-6 {
            return Err("CrossBore radius must be finite and > 1e-6 mm".into());
        }
        if !depth.is_finite() || depth <= 1e-6 {
            return Err("CrossBore depth must be finite and > 1e-6 mm".into());
        }
        let unit_axis = v_try_normalize(axis)
            .ok_or_else(|| "CrossBore has zero or degenerate axis".to_string())?;
        let n_seg = (options.cross_bore_segments as usize).max(3);
        let (u_bore, v_bore) = orthonormal_frame(unit_axis);

        let mut rays = Vec::with_capacity(n_seg);
        for k in 0..n_seg {
            let angle = TAU * (k as f64) / (n_seg as f64);
            let (sin_a, cos_a) = angle.sin_cos();
            rays.push(v_add(v_scale(u_bore, cos_a), v_scale(v_bore, sin_a)));
        }

        let mut side_normals = Vec::with_capacity(n_seg);
        for k in 0..n_seg {
            let next = (k + 1) % n_seg;
            let mid = v_try_normalize(v_add(rays[k], rays[next]))
                .ok_or_else(|| "degenerate CrossBore polygon normal".to_string())?;
            side_normals.push(mid);
        }

        let half_angle = PI / (n_seg as f64);
        let d_chord = radius * half_angle.cos();
        let half_chord = radius * half_angle.sin();

        Ok(Self {
            origin,
            unit_axis,
            u_bore,
            v_bore,
            radius,
            depth,
            n_seg,
            rays,
            side_normals,
            d_chord,
            half_chord,
        })
    }

    fn aabb(&self) -> (Vec3, Vec3) {
        let p0 = self.origin;
        let p1 = v_add(self.origin, v_scale(self.unit_axis, self.depth));
        let rx = self.radius * (1.0 - self.unit_axis.x * self.unit_axis.x).max(0.0).sqrt();
        let ry = self.radius * (1.0 - self.unit_axis.y * self.unit_axis.y).max(0.0).sqrt();
        let rz = self.radius * (1.0 - self.unit_axis.z * self.unit_axis.z).max(0.0).sqrt();
        let pad = 1e-3;
        (
            Vec3 {
                x: p0.x.min(p1.x) - rx - pad,
                y: p0.y.min(p1.y) - ry - pad,
                z: p0.z.min(p1.z) - rz - pad,
            },
            Vec3 {
                x: p0.x.max(p1.x) + rx + pad,
                y: p0.y.max(p1.y) + ry + pad,
                z: p0.z.max(p1.z) + rz + pad,
            },
        )
    }

    fn half_spaces(&self) -> Vec<(Vec3, f64)> {
        let mut hs = Vec::with_capacity(self.n_seg + 2);
        hs.push((v_scale(self.unit_axis, -1.0), 0.0));
        hs.push((self.unit_axis, self.depth));
        for &n in &self.side_normals {
            hs.push((n, self.d_chord));
        }
        hs
    }
}

/// Subtracts a finite cylindrical bore from `origin` along `axis` for
/// `depth` mm.
pub(crate) fn cross_bore(
    mesh: &mut FaceMesh,
    origin: Vec3,
    axis: Vec3,
    radius: f64,
    depth: f64,
    options: &PreviewOptions,
) -> Result<(), String> {
    let bore = BoreFrame::new(origin, axis, radius, depth, options)?;
    if mesh.faces.is_empty() {
        return Ok(());
    }

    let (b_lo, b_hi) = bore.aabb();
    let orig_aabbs: Vec<(Vec3, Vec3)> = mesh.faces.iter().map(face_aabb).collect();
    if !orig_aabbs
        .iter()
        .any(|&(f_lo, f_hi)| aabbs_overlap_3d(f_lo, f_hi, b_lo, b_hi, PLANE_EPS))
    {
        return Ok(());
    }

    let orig_faces = mesh.faces.clone();
    let half_spaces = bore.half_spaces();

    // 1. Cut each overlapping face against the bore's planar intersection.
    let mut updated_faces = Vec::with_capacity(orig_faces.len() + 8);
    let mut any_face_cut = false;
    for (face, &(f_lo, f_hi)) in orig_faces.iter().zip(orig_aabbs.iter()) {
        if !aabbs_overlap_3d(f_lo, f_hi, b_lo, b_hi, PLANE_EPS) {
            updated_faces.push(face.clone());
            continue;
        }
        match cut_face_with_bore(face, &bore, &half_spaces) {
            FaceCutOutcome::Unchanged => updated_faces.push(face.clone()),
            FaceCutOutcome::Cut(mut replacements) => {
                any_face_cut = true;
                updated_faces.append(&mut replacements);
            }
            FaceCutOutcome::GrazeFallback => {
                // Leave grazing face uncut rather than failing preview.
                updated_faces.push(face.clone());
            }
        }
    }

    // 2. Emit internal bore-tube quad faces clipped to the solid cross-sections.
    let mut bore_faces = Vec::with_capacity(bore.n_seg + 2);
    for k in 0..bore.n_seg {
        match build_bore_tube_faces(&orig_faces, &orig_aabbs, &bore, k) {
            Ok(mut tube) => bore_faces.append(&mut tube),
            Err(_) => {
                // Grazing slice fallback: skip degenerate tube strip without failing preview.
            }
        }
    }

    // 3. Emit blind end cap (at t = depth) and partial start cap (at t = 0 if submerged).
    if let Ok(mut end_cap) = build_bore_cap_faces(
        &orig_faces,
        &orig_aabbs,
        &bore,
        v_add(bore.origin, v_scale(bore.unit_axis, bore.depth)),
        bore.unit_axis,
        v_scale(bore.unit_axis, -1.0),
        bore.u_bore,
        v_scale(bore.v_bore, -1.0),
    ) {
        bore_faces.append(&mut end_cap);
    }
    if let Ok(mut start_cap) = build_bore_cap_faces(
        &orig_faces,
        &orig_aabbs,
        &bore,
        bore.origin,
        v_scale(bore.unit_axis, -1.0),
        bore.unit_axis,
        bore.u_bore,
        bore.v_bore,
    ) {
        bore_faces.append(&mut start_cap);
    }

    if !any_face_cut && bore_faces.is_empty() {
        return Ok(());
    }

    updated_faces.append(&mut bore_faces);
    mesh.faces = updated_faces;
    Ok(())
}

enum FaceCutOutcome {
    Unchanged,
    Cut(Vec<Face>),
    GrazeFallback,
}

fn cut_face_with_bore(
    face: &Face,
    bore: &BoreFrame,
    half_spaces: &[(Vec3, f64)],
) -> FaceCutOutcome {
    let Some(&f_origin) = face.outer.points.first() else {
        return FaceCutOutcome::Unchanged;
    };

    // If the face is coplanar with a bounding plane of the bore and faces the
    // bore interior, the bore and solid lie on opposite sides (zero overlap).
    for &(h_n, h_d) in half_spaces {
        if v_dot(face.normal, h_n) < -1.0 + 1e-6
            && (v_dot(v_sub(f_origin, bore.origin), h_n) - h_d).abs() <= PLANE_EPS
        {
            return FaceCutOutcome::Unchanged;
        }
    }

    let (u_f, v_f) = orthonormal_frame(face.normal);
    let Some(mut k_poly) =
        bore_plane_section_2d(face, f_origin, u_f, v_f, bore.origin, half_spaces)
    else {
        return FaceCutOutcome::Unchanged;
    };
    orient_2d_ring(&mut k_poly, true);
    if k_poly.len() < 3 || signed_area_2d(&k_poly) <= BORE_AREA_EPS {
        return FaceCutOutcome::Unchanged;
    }

    let outer_2d: Vec<[f64; 2]> = face
        .outer
        .points
        .iter()
        .map(|&p| project_2d(p, f_origin, u_f, v_f))
        .collect();
    let holes_2d: Vec<Vec<[f64; 2]>> = face
        .holes
        .iter()
        .map(|h| {
            h.points
                .iter()
                .map(|&p| project_2d(p, f_origin, u_f, v_f))
                .collect()
        })
        .collect();

    // Fast path: bore polygon lies strictly inside `face` without touching any boundary.
    if is_ring_strictly_inside_face(&k_poly, &outer_2d, &holes_2d) {
        let mut out_face = face.clone();
        let mut hole_cw = k_poly;
        hole_cw.reverse();
        let hole_pts: Vec<Vec3> = hole_cw
            .iter()
            .map(|&uv| lift_2d(uv, f_origin, u_f, v_f))
            .collect();
        let hole_norms = if face.outer.normals.is_empty() {
            Vec::new()
        } else {
            hole_pts
                .iter()
                .map(|&p| interpolate_face_normal(face, p))
                .collect()
        };
        out_face.holes.push(FaceLoop {
            points: hole_pts,
            normals: hole_norms,
            feature: vec![true; hole_cw.len()],
        });
        return FaceCutOutcome::Cut(vec![out_face]);
    }

    // General path: check overlap area first, then subtract `k_poly`.
    let mut subj_shape = Vec::with_capacity(1 + holes_2d.len());
    let mut outer_ccw = outer_2d.clone();
    orient_2d_ring(&mut outer_ccw, true);
    subj_shape.push(outer_ccw);
    for mut h in holes_2d {
        orient_2d_ring(&mut h, false);
        subj_shape.push(h);
    }
    let subj = vec![subj_shape];
    let clip = vec![vec![k_poly]];

    let inter = overlay_2d_shapes(&subj, &clip, OverlayRule::Intersect);
    let inter_area: f64 = inter
        .iter()
        .map(|(o, hs)| signed_area_2d(o) + hs.iter().map(|h| signed_area_2d(h)).sum::<f64>())
        .sum();
    if inter_area <= BORE_AREA_EPS {
        return FaceCutOutcome::Unchanged;
    }

    let diff = overlay_2d_shapes(&subj, &clip, OverlayRule::Difference);
    if diff.is_empty() {
        return FaceCutOutcome::Cut(Vec::new());
    }

    let has_normals =
        !face.outer.normals.is_empty() || face.holes.iter().any(|h| !h.normals.is_empty());
    let orig_segs_2d = collect_face_segments_2d(face, f_origin, u_f, v_f);

    let mut out_faces = Vec::with_capacity(diff.len());
    for (res_outer, res_holes) in diff {
        if res_outer.len() < 3 || signed_area_2d(&res_outer) <= BORE_AREA_EPS {
            if has_normals {
                return FaceCutOutcome::GrazeFallback;
            }
            continue;
        }
        let outer_loop = rebuild_loop_from_2d(
            &res_outer,
            f_origin,
            u_f,
            v_f,
            face,
            &orig_segs_2d,
            has_normals,
        );
        let mut hole_loops = Vec::with_capacity(res_holes.len());
        for res_h in res_holes {
            if res_h.len() < 3 || signed_area_2d(&res_h) >= -BORE_AREA_EPS {
                continue;
            }
            hole_loops.push(rebuild_loop_from_2d(
                &res_h,
                f_origin,
                u_f,
                v_f,
                face,
                &orig_segs_2d,
                has_normals,
            ));
        }
        out_faces.push(Face {
            normal: face.normal,
            outer: outer_loop,
            holes: hole_loops,
        });
    }

    if out_faces.is_empty() && has_normals {
        return FaceCutOutcome::GrazeFallback;
    }

    FaceCutOutcome::Cut(out_faces)
}

fn bore_plane_section_2d(
    face: &Face,
    f_origin: Vec3,
    u_f: Vec3,
    v_f: Vec3,
    bore_origin: Vec3,
    half_spaces: &[(Vec3, f64)],
) -> Option<Vec<[f64; 2]>> {
    let mut min_u = f64::INFINITY;
    let mut max_u = f64::NEG_INFINITY;
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;
    for &p in &face.outer.points {
        let [u, v] = project_2d(p, f_origin, u_f, v_f);
        min_u = min_u.min(u);
        max_u = max_u.max(u);
        min_v = min_v.min(v);
        max_v = max_v.max(v);
    }
    if !min_u.is_finite() || !max_u.is_finite() {
        return None;
    }
    let pad = 2.0;
    let mut poly = vec![
        [min_u - pad, min_v - pad],
        [max_u + pad, min_v - pad],
        [max_u + pad, max_v + pad],
        [min_u - pad, max_v + pad],
    ];

    for &(h_n, h_d) in half_spaces {
        let a = v_dot(u_f, h_n);
        let b = v_dot(v_f, h_n);
        let c = v_dot(v_sub(f_origin, bore_origin), h_n) - h_d;
        if a.hypot(b) <= 1e-12 {
            if c > PLANE_EPS {
                return None;
            }
            continue;
        }
        poly = clip_poly_halfplane_2d(&poly, a, b, c);
        if poly.len() < 3 {
            return None;
        }
    }
    Some(poly)
}

fn clip_poly_halfplane_2d(poly: &[[f64; 2]], a: f64, b: f64, c: f64) -> Vec<[f64; 2]> {
    let n = poly.len();
    if n < 3 {
        return Vec::new();
    }
    let scale = a.hypot(b).max(1e-12);
    let eval = |p: [f64; 2]| (a * p[0] + b * p[1] + c) / scale;
    let mut out = Vec::with_capacity(n + 2);
    for i in 0..n {
        let p0 = poly[i];
        let p1 = poly[(i + 1) % n];
        let d0 = eval(p0);
        let d1 = eval(p1);
        let in0 = d0 <= 1e-9;
        let in1 = d1 <= 1e-9;
        match (in0, in1) {
            (true, true) => out.push(p1),
            (true, false) => {
                let t = d0 / (d0 - d1);
                out.push([p0[0] + (p1[0] - p0[0]) * t, p0[1] + (p1[1] - p0[1]) * t]);
            }
            (false, true) => {
                let t = d0 / (d0 - d1);
                out.push([p0[0] + (p1[0] - p0[0]) * t, p0[1] + (p1[1] - p0[1]) * t]);
                out.push(p1);
            }
            (false, false) => {}
        }
    }
    out
}

fn is_ring_strictly_inside_face(
    ring: &[[f64; 2]],
    outer: &[[f64; 2]],
    holes: &[Vec<[f64; 2]>],
) -> bool {
    let mut r_lo = [f64::INFINITY; 2];
    let mut r_hi = [f64::NEG_INFINITY; 2];
    for &p in ring {
        if !point_in_face_2d(p, outer, holes) {
            return false;
        }
        r_lo[0] = r_lo[0].min(p[0]);
        r_lo[1] = r_lo[1].min(p[1]);
        r_hi[0] = r_hi[0].max(p[0]);
        r_hi[1] = r_hi[1].max(p[1]);
    }

    let check_boundary = |boundary: &[[f64; 2]]| -> bool {
        let m = boundary.len();
        for i in 0..m {
            let a = boundary[i];
            let b = boundary[(i + 1) % m];
            if a[0].max(b[0]) + WELD_EPS < r_lo[0]
                || a[0].min(b[0]) - WELD_EPS > r_hi[0]
                || a[1].max(b[1]) + WELD_EPS < r_lo[1]
                || a[1].min(b[1]) - WELD_EPS > r_hi[1]
            {
                continue;
            }
            for j in 0..ring.len() {
                let c = ring[j];
                let d = ring[(j + 1) % ring.len()];
                if segments_min_dist_2d(a, b, c, d) <= WELD_EPS {
                    return false;
                }
            }
        }
        true
    };

    if !check_boundary(outer) {
        return false;
    }
    holes.iter().all(|h| check_boundary(h))
}

fn segments_min_dist_2d(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> f64 {
    if segments_intersect_2d(a, b, c, d) {
        return 0.0;
    }
    point_segment_dist_2d(a, c, d)
        .min(point_segment_dist_2d(b, c, d))
        .min(point_segment_dist_2d(c, a, b))
        .min(point_segment_dist_2d(d, a, b))
}

fn point_segment_dist_2d(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len2 = dx * dx + dy * dy;
    if len2 <= 1e-18 {
        return (p[0] - a[0]).hypot(p[1] - a[1]);
    }
    let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0);
    let px = a[0] + t * dx;
    let py = a[1] + t * dy;
    (p[0] - px).hypot(p[1] - py)
}

fn segments_intersect_2d(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let orient = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| {
        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
    };
    let o1 = orient(a, b, c);
    let o2 = orient(a, b, d);
    let o3 = orient(c, d, a);
    let o4 = orient(c, d, b);
    o1 * o2 < 0.0 && o3 * o4 < 0.0
}

struct OrigSeg2d {
    a: [f64; 2],
    b: [f64; 2],
    dir: [f64; 2],
    feature: bool,
}

fn collect_face_segments_2d(face: &Face, f_origin: Vec3, u_f: Vec3, v_f: Vec3) -> Vec<OrigSeg2d> {
    let mut segs = Vec::new();
    for lp in std::iter::once(&face.outer).chain(face.holes.iter()) {
        let n = lp.points.len();
        for i in 0..n {
            let a = project_2d(lp.points[i], f_origin, u_f, v_f);
            let b = project_2d(lp.points[(i + 1) % n], f_origin, u_f, v_f);
            let dx = b[0] - a[0];
            let dy = b[1] - a[1];
            let len = dx.hypot(dy);
            if len > 1e-9 {
                segs.push(OrigSeg2d {
                    a,
                    b,
                    dir: [dx / len, dy / len],
                    feature: lp.feature.get(i).copied().unwrap_or(true),
                });
            }
        }
    }
    segs
}

fn rebuild_loop_from_2d(
    pts_2d: &[[f64; 2]],
    f_origin: Vec3,
    u_f: Vec3,
    v_f: Vec3,
    face: &Face,
    orig_segs: &[OrigSeg2d],
    has_normals: bool,
) -> FaceLoop {
    let n = pts_2d.len();
    let mut points = Vec::with_capacity(n);
    let mut normals = Vec::with_capacity(if has_normals { n } else { 0 });
    let mut feature = Vec::with_capacity(n);

    for i in 0..n {
        let a = pts_2d[i];
        let b = pts_2d[(i + 1) % n];
        let p = lift_2d(a, f_origin, u_f, v_f);
        points.push(p);
        if has_normals {
            normals.push(interpolate_face_normal(face, p));
        }
        let mid = [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])];
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let len = dx.hypot(dy);
        let dir = if len > 1e-9 {
            [dx / len, dy / len]
        } else {
            [1.0, 0.0]
        };
        let mut seg_feat = true;
        for seg in orig_segs {
            if point_segment_dist_2d(mid, seg.a, seg.b) <= WELD_EPS
                && (dir[0] * seg.dir[0] + dir[1] * seg.dir[1]).abs() >= 0.999
            {
                seg_feat = seg.feature;
                break;
            }
        }
        feature.push(seg_feat);
    }

    FaceLoop {
        points,
        normals,
        feature,
    }
}

fn interpolate_face_normal(face: &Face, p: Vec3) -> Vec3 {
    let mut best_d2 = f64::INFINITY;
    let mut best_n = face.normal;
    let mut weight_sum = 0.0;
    let mut accum = Vec3::default();

    for lp in std::iter::once(&face.outer).chain(face.holes.iter()) {
        if lp.normals.len() != lp.points.len() {
            continue;
        }
        let n = lp.points.len();
        for i in 0..n {
            let a = lp.points[i];
            let b = lp.points[(i + 1) % n];
            let na = lp.normals[i];
            let nb = lp.normals[(i + 1) % n];
            let ab = v_sub(b, a);
            let len2 = v_dot(ab, ab);
            let t = if len2 > 1e-12 {
                (v_dot(v_sub(p, a), ab) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let proj = v_lerp(a, b, t);
            let d2 = v_dot(v_sub(p, proj), v_sub(p, proj));
            if d2 <= 1e-10 {
                return v_try_normalize(v_lerp(na, nb, t)).unwrap_or(face.normal);
            }
            if d2 < best_d2 {
                best_d2 = d2;
                best_n = v_lerp(na, nb, t);
            }
            let w = 1.0 / d2;
            let n_interp = v_lerp(na, nb, t);
            accum = v_add(accum, v_scale(n_interp, w));
            weight_sum += w;
        }
    }

    if weight_sum > 0.0 {
        v_try_normalize(accum).unwrap_or(best_n)
    } else {
        best_n
    }
}

fn build_bore_tube_faces(
    orig_faces: &[Face],
    orig_aabbs: &[(Vec3, Vec3)],
    bore: &BoreFrame,
    k: usize,
) -> Result<Vec<Face>, String> {
    let m_k = bore.side_normals[k];
    let p_k_mid = v_add(bore.origin, v_scale(m_k, bore.d_chord));
    let slice_faces = slice_mesh_cap_faces(orig_faces, orig_aabbs, p_k_mid, m_k)?;
    if slice_faces.is_empty() {
        return Ok(Vec::new());
    }

    let face_n = v_scale(m_k, -1.0);
    let v_k = bore.unit_axis;
    let u_k = v_cross(v_k, face_n); // u_k × v_k = face_n

    let subj = project_faces_to_2d(&slice_faces, p_k_mid, u_k, v_k);
    let hw = bore.half_chord;
    let quad = vec![vec![vec![
        [-hw, 0.0],
        [hw, 0.0],
        [hw, bore.depth],
        [-hw, bore.depth],
    ]]];

    let pieces = overlay_2d_shapes(&subj, &quad, OverlayRule::Intersect);
    let mut out = Vec::with_capacity(pieces.len());
    for (outer_2d, holes_2d) in pieces {
        if signed_area_2d(&outer_2d) <= BORE_AREA_EPS {
            continue;
        }
        let outer = lift_bore_tube_loop(&outer_2d, p_k_mid, u_k, v_k, bore, face_n);
        let holes = holes_2d
            .into_iter()
            .filter(|h| signed_area_2d(h) < -BORE_AREA_EPS)
            .map(|h| lift_bore_tube_loop(&h, p_k_mid, u_k, v_k, bore, face_n))
            .collect();
        out.push(Face {
            normal: face_n,
            outer,
            holes,
        });
    }
    Ok(out)
}

fn lift_bore_tube_loop(
    pts_2d: &[[f64; 2]],
    origin_2d: Vec3,
    u_k: Vec3,
    v_k: Vec3,
    bore: &BoreFrame,
    fallback_n: Vec3,
) -> FaceLoop {
    let n = pts_2d.len();
    let hw = bore.half_chord;
    let mut points = Vec::with_capacity(n);
    let mut normals = Vec::with_capacity(n);
    let mut feature = Vec::with_capacity(n);

    for i in 0..n {
        let a = pts_2d[i];
        let b = pts_2d[(i + 1) % n];
        let p = lift_2d(a, origin_2d, u_k, v_k);
        points.push(p);

        let axial = v_scale(bore.unit_axis, v_dot(v_sub(p, bore.origin), bore.unit_axis));
        let radial = v_sub(v_sub(p, bore.origin), axial);
        normals.push(v_try_normalize(v_scale(radial, -1.0)).unwrap_or(fallback_n));

        let on_left_chord = (a[0] + hw).abs() <= WELD_EPS && (b[0] + hw).abs() <= WELD_EPS;
        let on_right_chord = (a[0] - hw).abs() <= WELD_EPS && (b[0] - hw).abs() <= WELD_EPS;
        feature.push(!(on_left_chord || on_right_chord));
    }

    FaceLoop {
        points,
        normals,
        feature,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_bore_cap_faces(
    orig_faces: &[Face],
    orig_aabbs: &[(Vec3, Vec3)],
    bore: &BoreFrame,
    plane_origin: Vec3,
    slice_normal: Vec3,
    outward_normal: Vec3,
    u_cap: Vec3,
    v_cap: Vec3,
) -> Result<Vec<Face>, String> {
    let slice_faces = slice_mesh_cap_faces(orig_faces, orig_aabbs, plane_origin, slice_normal)?;
    if slice_faces.is_empty() {
        return Ok(Vec::new());
    }

    let subj = project_faces_to_2d(&slice_faces, plane_origin, u_cap, v_cap);
    let mut disc_2d: Vec<[f64; 2]> = bore
        .rays
        .iter()
        .map(|&r| {
            let p = v_add(plane_origin, v_scale(r, bore.radius));
            project_2d(p, plane_origin, u_cap, v_cap)
        })
        .collect();
    orient_2d_ring(&mut disc_2d, true);
    let clip = vec![vec![disc_2d]];

    let pieces = overlay_2d_shapes(&subj, &clip, OverlayRule::Intersect);
    let mut out = Vec::with_capacity(pieces.len());
    for (outer_2d, holes_2d) in pieces {
        if signed_area_2d(&outer_2d) <= BORE_AREA_EPS {
            continue;
        }
        let lift_flat = |ring: Vec<[f64; 2]>| FaceLoop {
            feature: vec![true; ring.len()],
            points: ring
                .into_iter()
                .map(|uv| lift_2d(uv, plane_origin, u_cap, v_cap))
                .collect(),
            normals: Vec::new(),
        };
        let outer = lift_flat(outer_2d);
        let holes = holes_2d
            .into_iter()
            .filter(|h| signed_area_2d(h) < -BORE_AREA_EPS)
            .map(lift_flat)
            .collect();
        out.push(Face {
            normal: outward_normal,
            outer,
            holes,
        });
    }
    Ok(out)
}

fn project_faces_to_2d(faces: &[Face], origin: Vec3, u: Vec3, v: Vec3) -> Vec<Vec<Vec<[f64; 2]>>> {
    faces
        .iter()
        .map(|f| {
            let mut shape = Vec::with_capacity(1 + f.holes.len());
            let mut outer: Vec<[f64; 2]> = f
                .outer
                .points
                .iter()
                .map(|&p| project_2d(p, origin, u, v))
                .collect();
            orient_2d_ring(&mut outer, true);
            shape.push(outer);
            for h in &f.holes {
                let mut h2: Vec<[f64; 2]> = h
                    .points
                    .iter()
                    .map(|&p| project_2d(p, origin, u, v))
                    .collect();
                orient_2d_ring(&mut h2, false);
                shape.push(h2);
            }
            shape
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clip::test_helpers::{
        assert_face_invariants_and_closed, box_mesh, face_mesh_volume,
    };

    fn faceted_cylinder_mesh(
        center: Vec3,
        radius: f64,
        z_min: f64,
        z_max: f64,
        segs: usize,
    ) -> FaceMesh {
        let mut ring_bot = Vec::with_capacity(segs);
        let mut ring_top = Vec::with_capacity(segs);
        let mut radials = Vec::with_capacity(segs);
        for k in 0..segs {
            let a = TAU * (k as f64) / (segs as f64);
            let (s, c) = a.sin_cos();
            let r = Vec3 { x: c, y: s, z: 0.0 };
            radials.push(r);
            ring_bot.push(Vec3 {
                x: center.x + radius * c,
                y: center.y + radius * s,
                z: z_min,
            });
            ring_top.push(Vec3 {
                x: center.x + radius * c,
                y: center.y + radius * s,
                z: z_max,
            });
        }
        let mut faces = Vec::with_capacity(segs + 2);
        faces.push(Face {
            normal: Vec3 {
                x: 0.0,
                y: 0.0,
                z: -1.0,
            },
            outer: FaceLoop {
                points: ring_bot.iter().copied().rev().collect(),
                normals: Vec::new(),
                feature: vec![true; segs],
            },
            holes: Vec::new(),
        });
        faces.push(Face {
            normal: Vec3 {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            },
            outer: FaceLoop {
                points: ring_top.clone(),
                normals: Vec::new(),
                feature: vec![true; segs],
            },
            holes: Vec::new(),
        });
        for k in 0..segs {
            let kn = (k + 1) % segs;
            let p00 = ring_bot[k];
            let p10 = ring_bot[kn];
            let p11 = ring_top[kn];
            let p01 = ring_top[k];
            let n = v_try_normalize(v_add(radials[k], radials[kn])).unwrap();
            faces.push(Face {
                normal: n,
                outer: FaceLoop {
                    points: vec![p00, p10, p11, p01],
                    normals: vec![radials[k], radials[kn], radials[kn], radials[k]],
                    feature: vec![true, false, true, false],
                },
                holes: Vec::new(),
            });
        }
        FaceMesh { faces }
    }

    #[test]
    fn through_bore_and_blind_bore_match_analytic_volume_and_closure() {
        let mut through = box_mesh(
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            Vec3 {
                x: 20.0,
                y: 4.0,
                z: 20.0,
            },
        );
        let opts = PreviewOptions::default();
        let r = 1.5;
        cross_bore(
            &mut through,
            Vec3 {
                x: 10.0,
                y: 0.0,
                z: 10.0,
            },
            Vec3 {
                x: 0.0,
                y: 1.0,
                z: 0.0,
            },
            r,
            6.0,
            &opts,
        )
        .unwrap();
        assert_face_invariants_and_closed(&through);
        let expected_through = 20.0 * 4.0 * 20.0 - PI * r * r * 4.0;
        let vol_through = face_mesh_volume(&through);
        assert!(
            (vol_through - expected_through).abs() <= expected_through * 0.005,
            "through vol={vol_through} expected={expected_through}"
        );
        // Verify bore tube chords have feature = false and rims have feature = true.
        let tube_faces: Vec<&Face> = through
            .faces
            .iter()
            .filter(|f| !f.outer.normals.is_empty())
            .collect();
        assert_eq!(tube_faces.len(), opts.cross_bore_segments as usize);
        assert!(
            tube_faces
                .iter()
                .all(|f| { f.outer.feature.contains(&false) && f.outer.feature.contains(&true) })
        );

        // Blind bore: depth 2.5 inside a 4.0 mm wall.
        let mut blind = box_mesh(
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            Vec3 {
                x: 20.0,
                y: 4.0,
                z: 20.0,
            },
        );
        cross_bore(
            &mut blind,
            Vec3 {
                x: 10.0,
                y: 0.0,
                z: 10.0,
            },
            Vec3 {
                x: 0.0,
                y: 1.0,
                z: 0.0,
            },
            r,
            2.5,
            &opts,
        )
        .unwrap();
        assert_face_invariants_and_closed(&blind);
        let expected_blind = 20.0 * 4.0 * 20.0 - PI * r * r * 2.5;
        let vol_blind = face_mesh_volume(&blind);
        assert!(
            (vol_blind - expected_blind).abs() <= expected_blind * 0.005,
            "blind vol={vol_blind} expected={expected_blind}"
        );
        // End-cap disc exists at y = 2.5 with normal -Y.
        assert!(blind.faces.iter().any(|f| {
            (f.normal.y + 1.0).abs() <= 1e-6
                && f.outer.points.iter().all(|p| (p.y - 2.5).abs() <= 1e-5)
        }));
    }

    #[test]
    fn oblique_30_deg_through_bore_matches_analytic_volume_and_closure() {
        let mut mesh = box_mesh(
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            Vec3 {
                x: 20.0,
                y: 4.0,
                z: 20.0,
            },
        );
        let angle = 30.0_f64.to_radians();
        // 30° from wall normal (+Y), tilted toward +X.
        let axis = Vec3 {
            x: angle.sin(),
            y: angle.cos(),
            z: 0.0,
        };
        let r = 1.2;
        // Start outside wall at y = -2.0 so full ellipse enters y = 0.0 and exits y = 4.0.
        let origin = Vec3 {
            x: 8.0 - 2.0 * axis.x / axis.y,
            y: -2.0,
            z: 10.0,
        };
        cross_bore(&mut mesh, origin, axis, r, 10.0, &PreviewOptions::default()).unwrap();
        assert_face_invariants_and_closed(&mesh);

        // Oblique cylinder crossing parallel slabs of thickness H has volume pi * r^2 * H / cos(theta)
        // Wait: slant length L = H / cos(theta), circular cross-section area = pi * r^2,
        // so volume = pi * r^2 * L = pi * r^2 * H / cos(30 deg)!
        let expected = 20.0 * 4.0 * 20.0 - PI * r * r * (4.0 / angle.cos());
        let vol = face_mesh_volume(&mesh);
        assert!(
            (vol - expected).abs() <= expected * 0.005,
            "30-deg bore vol={vol} expected={expected}"
        );
    }

    #[test]
    fn bore_exiting_through_side_face_creates_notch_and_stays_closed() {
        let mut mesh = box_mesh(
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            Vec3 {
                x: 20.0,
                y: 6.0,
                z: 10.0,
            },
        );
        // Bore centered near top edge z = 9.2 with radius 1.5 -> notches top face z = 10.
        let r = 1.5;
        let dz = 10.0 - 9.2; // 0.8 < 1.5
        cross_bore(
            &mut mesh,
            Vec3 {
                x: 10.0,
                y: 0.0,
                z: 9.2,
            },
            Vec3 {
                x: 0.0,
                y: 1.0,
                z: 0.0,
            },
            r,
            8.0,
            &PreviewOptions::default(),
        )
        .unwrap();
        assert_face_invariants_and_closed(&mesh);

        // Circular segment above z = 10 is outside box:
        // theta = 2 * acos(dz / r), A_seg = 0.5 * r^2 * (theta - sin(theta))
        let theta = 2.0 * (dz / r).acos();
        let a_inside = PI * r * r - 0.5 * r * r * (theta - theta.sin());
        let expected = 20.0 * 6.0 * 10.0 - a_inside * 6.0;
        let vol = face_mesh_volume(&mesh);
        assert!(
            (vol - expected).abs() <= expected * 0.005,
            "notch vol={vol} expected={expected}"
        );
    }

    #[test]
    fn oblique_bore_grazing_curved_facet_run_never_fails() {
        let mut cyl = faceted_cylinder_mesh(
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            8.0,
            0.0,
            10.0,
            32,
        );
        // Tangent/oblique graze right along radius x = 8.0.
        let res = cross_bore(
            &mut cyl,
            Vec3 {
                x: 8.0,
                y: -6.0,
                z: 5.0,
            },
            Vec3 {
                x: -0.05,
                y: 1.0,
                z: 0.2,
            },
            1.1,
            12.0,
            &PreviewOptions::default(),
        );
        assert!(res.is_ok(), "graze must never fail preview: {res:?}");
        assert!(!cyl.faces.is_empty());

        // Also verify a shallower 0.02 mm tangential graze on the outer cylinder surface.
        let mut skim = faceted_cylinder_mesh(
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            8.0,
            0.0,
            10.0,
            32,
        );
        let res_skim = cross_bore(
            &mut skim,
            Vec3 {
                x: 9.08,
                y: -6.0,
                z: 5.0,
            },
            Vec3 {
                x: 0.0,
                y: 1.0,
                z: 0.05,
            },
            1.1,
            12.0,
            &PreviewOptions::default(),
        );
        assert!(
            res_skim.is_ok(),
            "skim graze must never fail preview: {res_skim:?}"
        );
        assert!(!skim.faces.is_empty());
    }

    #[test]
    fn bore_spanning_cavity_cuts_both_walls_and_skips_gap() {
        // Two walls: [0,20] x [0,3] x [0,10] and [0,20] x [7,10] x [0,10].
        let mut wall_a = box_mesh(
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            Vec3 {
                x: 20.0,
                y: 3.0,
                z: 10.0,
            },
        );
        let wall_b = box_mesh(
            Vec3 {
                x: 0.0,
                y: 7.0,
                z: 0.0,
            },
            Vec3 {
                x: 20.0,
                y: 10.0,
                z: 10.0,
            },
        );
        wall_a.faces.extend(wall_b.faces);
        let r = 1.1;
        cross_bore(
            &mut wall_a,
            Vec3 {
                x: 10.0,
                y: 0.0,
                z: 5.0,
            },
            Vec3 {
                x: 0.0,
                y: 1.0,
                z: 0.0,
            },
            r,
            12.0,
            &PreviewOptions::default(),
        )
        .unwrap();
        assert_face_invariants_and_closed(&wall_a);
        let expected = 2.0 * (20.0 * 3.0 * 10.0 - PI * r * r * 3.0);
        let vol = face_mesh_volume(&wall_a);
        assert!(
            (vol - expected).abs() <= expected * 0.005,
            "two-wall bore vol={vol} expected={expected}"
        );
    }
}
