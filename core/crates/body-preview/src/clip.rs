//! Half-space planar clipping (`BodyOp::ClipPlane`) and shared planar
//! cross-section / polygon helpers reused by `cross_bore`.

use std::collections::BTreeMap;
use std::f64::consts::PI;

use boardstudio_contracts::Vec3;
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::single::SingleFloatOverlay;
use i_overlay::i_shape::source::float::resource::ShapeResource;

use crate::PreviewOptions;
use crate::face::{Face, FaceLoop, FaceMesh};

pub(crate) const PLANE_EPS: f64 = 1e-6;
pub(crate) const WELD_EPS: f64 = 1e-5;
const AREA_EPS: f64 = 1e-12;

#[inline]
pub(crate) fn v_add(a: Vec3, b: Vec3) -> Vec3 {
    Vec3 {
        x: a.x + b.x,
        y: a.y + b.y,
        z: a.z + b.z,
    }
}

#[inline]
pub(crate) fn v_sub(a: Vec3, b: Vec3) -> Vec3 {
    Vec3 {
        x: a.x - b.x,
        y: a.y - b.y,
        z: a.z - b.z,
    }
}

#[inline]
pub(crate) fn v_scale(a: Vec3, s: f64) -> Vec3 {
    Vec3 {
        x: a.x * s,
        y: a.y * s,
        z: a.z * s,
    }
}

#[inline]
pub(crate) fn v_dot(a: Vec3, b: Vec3) -> f64 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

#[inline]
pub(crate) fn v_cross(a: Vec3, b: Vec3) -> Vec3 {
    Vec3 {
        x: a.y * b.z - a.z * b.y,
        y: a.z * b.x - a.x * b.z,
        z: a.x * b.y - a.y * b.x,
    }
}

#[inline]
pub(crate) fn v_len(a: Vec3) -> f64 {
    v_dot(a, a).sqrt()
}

#[inline]
pub(crate) fn v_lerp(a: Vec3, b: Vec3, t: f64) -> Vec3 {
    Vec3 {
        x: a.x + (b.x - a.x) * t,
        y: a.y + (b.y - a.y) * t,
        z: a.z + (b.z - a.z) * t,
    }
}

#[inline]
pub(crate) fn v_is_finite(a: Vec3) -> bool {
    a.x.is_finite() && a.y.is_finite() && a.z.is_finite()
}

#[inline]
pub(crate) fn v_try_normalize(a: Vec3) -> Option<Vec3> {
    let len = v_len(a);
    if !len.is_finite() || len <= 1e-12 {
        return None;
    }
    Some(v_scale(a, 1.0 / len))
}

/// Builds a right-handed orthonormal frame `(u, v)` in the plane perpendicular
/// to unit vector `n`, satisfying `u × v = n`.
pub(crate) fn orthonormal_frame(unit_n: Vec3) -> (Vec3, Vec3) {
    let seed = if unit_n.x.abs() < 0.9 {
        Vec3 {
            x: 1.0,
            y: 0.0,
            z: 0.0,
        }
    } else {
        Vec3 {
            x: 0.0,
            y: 1.0,
            z: 0.0,
        }
    };
    let u = v_try_normalize(v_cross(seed, unit_n)).unwrap_or(Vec3 {
        x: 1.0,
        y: 0.0,
        z: 0.0,
    });
    let v = v_cross(unit_n, u);
    (u, v)
}

#[inline]
pub(crate) fn project_2d(p: Vec3, origin: Vec3, u: Vec3, v: Vec3) -> [f64; 2] {
    let d = v_sub(p, origin);
    [v_dot(d, u), v_dot(d, v)]
}

#[inline]
pub(crate) fn lift_2d(uv: [f64; 2], origin: Vec3, u: Vec3, v: Vec3) -> Vec3 {
    Vec3 {
        x: origin.x + u.x * uv[0] + v.x * uv[1],
        y: origin.y + u.y * uv[0] + v.y * uv[1],
        z: origin.z + u.z * uv[0] + v.z * uv[1],
    }
}

pub(crate) fn signed_area_2d(pts: &[[f64; 2]]) -> f64 {
    if pts.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    let p0 = pts[0];
    for i in 1..(pts.len() - 1) {
        let a = [pts[i][0] - p0[0], pts[i][1] - p0[1]];
        let b = [pts[i + 1][0] - p0[0], pts[i + 1][1] - p0[1]];
        sum += a[0] * b[1] - a[1] * b[0];
    }
    0.5 * sum
}

pub(crate) fn point_in_poly_2d(p: [f64; 2], poly: &[[f64; 2]]) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let a = poly[i];
        let b = poly[j];
        if ((a[1] > p[1]) != (b[1] > p[1]))
            && (p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0])
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}

pub(crate) fn point_in_face_2d(p: [f64; 2], outer: &[[f64; 2]], holes: &[Vec<[f64; 2]>]) -> bool {
    point_in_poly_2d(p, outer) && holes.iter().all(|h| !point_in_poly_2d(p, h))
}

pub(crate) fn face_aabb(face: &Face) -> (Vec3, Vec3) {
    let mut lo = Vec3 {
        x: f64::INFINITY,
        y: f64::INFINITY,
        z: f64::INFINITY,
    };
    let mut hi = Vec3 {
        x: f64::NEG_INFINITY,
        y: f64::NEG_INFINITY,
        z: f64::NEG_INFINITY,
    };
    for p in face
        .outer
        .points
        .iter()
        .chain(face.holes.iter().flat_map(|h| h.points.iter()))
    {
        lo.x = lo.x.min(p.x);
        lo.y = lo.y.min(p.y);
        lo.z = lo.z.min(p.z);
        hi.x = hi.x.max(p.x);
        hi.y = hi.y.max(p.y);
        hi.z = hi.z.max(p.z);
    }
    (lo, hi)
}

#[inline]
pub(crate) fn aabbs_overlap_3d(a_lo: Vec3, a_hi: Vec3, b_lo: Vec3, b_hi: Vec3, eps: f64) -> bool {
    a_lo.x <= b_hi.x + eps
        && b_lo.x <= a_hi.x + eps
        && a_lo.y <= b_hi.y + eps
        && b_lo.y <= a_hi.y + eps
        && a_lo.z <= b_hi.z + eps
        && b_lo.z <= a_hi.z + eps
}

/// Ensures a 2D polygon winds CCW (when `ccw == true`) or CW (`ccw == false`).
pub(crate) fn orient_2d_ring(ring: &mut [[f64; 2]], ccw: bool) {
    let area = signed_area_2d(ring);
    if (ccw && area < 0.0) || (!ccw && area > 0.0) {
        ring.reverse();
    }
}

/// Keeps `dot(p - origin, normal) <= 0`: clips every face against the
/// half-space and caps the cut with planar faces in the plane.
pub(crate) fn clip_plane(
    mesh: &mut FaceMesh,
    origin: Vec3,
    normal: Vec3,
    _options: &PreviewOptions,
) -> Result<(), String> {
    if !v_is_finite(origin) || !v_is_finite(normal) {
        return Err("ClipPlane has non-finite origin or normal".into());
    }
    let unit_n = v_try_normalize(normal)
        .ok_or_else(|| "ClipPlane has zero or degenerate normal".to_string())?;
    if mesh.faces.is_empty() {
        return Ok(());
    }

    let mut min_sd = f64::INFINITY;
    let mut max_sd = f64::NEG_INFINITY;
    for face in &mesh.faces {
        for p in face
            .outer
            .points
            .iter()
            .chain(face.holes.iter().flat_map(|h| h.points.iter()))
        {
            let sd = v_dot(v_sub(*p, origin), unit_n);
            min_sd = min_sd.min(sd);
            max_sd = max_sd.max(sd);
        }
    }
    if min_sd >= -PLANE_EPS {
        mesh.faces.clear();
        return Ok(());
    }
    if max_sd <= PLANE_EPS {
        return Ok(());
    }

    let mut kept_faces = Vec::with_capacity(mesh.faces.len());
    for face in &mesh.faces {
        match clip_face_against_plane(face, origin, unit_n)? {
            FaceClip::Drop => {}
            FaceClip::KeepUnchanged => kept_faces.push(face.clone()),
            FaceClip::Clipped(mut pieces) => kept_faces.append(&mut pieces),
        }
    }

    if kept_faces.is_empty() {
        mesh.faces.clear();
        return Ok(());
    }

    let mut on_plane_segments = Vec::new();
    for face in &kept_faces {
        collect_on_plane_loop_segments(&face.outer, origin, unit_n, &mut on_plane_segments);
        for hole in &face.holes {
            collect_on_plane_loop_segments(hole, origin, unit_n, &mut on_plane_segments);
        }
    }
    let mut cap_faces = assemble_cap_faces_from_segments(&on_plane_segments, origin, unit_n)?;
    kept_faces.append(&mut cap_faces);
    mesh.faces = kept_faces;
    Ok(())
}

/// Computes the planar cross-section `Face`s of `faces` lying on `(origin, unit_n)`
/// with outward normal `+unit_n`, formed by the interior region on the `sd <= 0`
/// side (excluding any coincident faces with `dot(face.normal, unit_n) > 0`).
pub(crate) fn slice_mesh_cap_faces(
    faces: &[Face],
    face_aabbs: &[(Vec3, Vec3)],
    origin: Vec3,
    unit_n: Vec3,
) -> Result<Vec<Face>, String> {
    let mut on_plane_segments = Vec::new();
    for (face, &(lo, hi)) in faces.iter().zip(face_aabbs.iter()) {
        let (aabb_min_sd, aabb_max_sd) = aabb_sd_extrema(lo, hi, origin, unit_n);
        if aabb_min_sd > PLANE_EPS || aabb_max_sd < -PLANE_EPS {
            continue;
        }
        let (min_sd, max_sd) = face_sd_extrema(face, origin, unit_n);
        if min_sd >= -PLANE_EPS && max_sd <= PLANE_EPS {
            if v_dot(face.normal, unit_n) > 0.0 {
                push_loop_segments(&face.outer, &mut on_plane_segments);
                for hole in &face.holes {
                    push_loop_segments(hole, &mut on_plane_segments);
                }
            }
            continue;
        }
        if max_sd <= PLANE_EPS {
            collect_on_plane_loop_segments(&face.outer, origin, unit_n, &mut on_plane_segments);
            for hole in &face.holes {
                collect_on_plane_loop_segments(hole, origin, unit_n, &mut on_plane_segments);
            }
            continue;
        }
        if min_sd >= -PLANE_EPS {
            continue;
        }
        collect_cut_segments_from_crossing_face(face, origin, unit_n, &mut on_plane_segments)?;
    }
    assemble_cap_faces_from_segments(&on_plane_segments, origin, unit_n)
}

fn aabb_sd_extrema(lo: Vec3, hi: Vec3, origin: Vec3, unit_n: Vec3) -> (f64, f64) {
    let min_corner = Vec3 {
        x: if unit_n.x >= 0.0 { lo.x } else { hi.x },
        y: if unit_n.y >= 0.0 { lo.y } else { hi.y },
        z: if unit_n.z >= 0.0 { lo.z } else { hi.z },
    };
    let max_corner = Vec3 {
        x: if unit_n.x >= 0.0 { hi.x } else { lo.x },
        y: if unit_n.y >= 0.0 { hi.y } else { lo.y },
        z: if unit_n.z >= 0.0 { hi.z } else { lo.z },
    };
    (
        v_dot(v_sub(min_corner, origin), unit_n),
        v_dot(v_sub(max_corner, origin), unit_n),
    )
}

fn push_loop_segments(lp: &FaceLoop, out: &mut Vec<(Vec3, Vec3)>) {
    let n = lp.points.len();
    for i in 0..n {
        out.push((lp.points[i], lp.points[(i + 1) % n]));
    }
}

fn collect_on_plane_loop_segments(
    lp: &FaceLoop,
    origin: Vec3,
    unit_n: Vec3,
    out: &mut Vec<(Vec3, Vec3)>,
) {
    let n = lp.points.len();
    for i in 0..n {
        let a = lp.points[i];
        let b = lp.points[(i + 1) % n];
        if v_dot(v_sub(a, origin), unit_n).abs() <= PLANE_EPS
            && v_dot(v_sub(b, origin), unit_n).abs() <= PLANE_EPS
        {
            out.push((a, b));
        }
    }
}

enum FaceClip {
    Drop,
    KeepUnchanged,
    Clipped(Vec<Face>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SdClass {
    Inside,
    On,
    Outside,
}

#[inline]
fn classify_sd(sd: f64) -> SdClass {
    if sd < -PLANE_EPS {
        SdClass::Inside
    } else if sd > PLANE_EPS {
        SdClass::Outside
    } else {
        SdClass::On
    }
}

struct KeptChain {
    points: Vec<Vec3>,
    normals: Vec<Vec3>,
    feature: Vec<bool>,
}

enum LoopClip {
    Empty,
    Closed(FaceLoop),
    Open(Vec<KeptChain>),
}

#[derive(Clone, Copy)]
struct LineEndpoint {
    u: f64,
    chain_idx: usize,
    is_exit: bool,
}

fn face_sd_extrema(face: &Face, origin: Vec3, unit_n: Vec3) -> (f64, f64) {
    let mut min_sd = f64::INFINITY;
    let mut max_sd = f64::NEG_INFINITY;
    for p in face
        .outer
        .points
        .iter()
        .chain(face.holes.iter().flat_map(|h| h.points.iter()))
    {
        let sd = v_dot(v_sub(*p, origin), unit_n);
        min_sd = min_sd.min(sd);
        max_sd = max_sd.max(sd);
    }
    (min_sd, max_sd)
}

fn face_clip_line_basis(face: &Face, origin: Vec3, unit_n: Vec3) -> Option<(Vec3, Vec3, Vec3)> {
    let p0 = *face.outer.points.first()?;
    let v_proj = v_sub(unit_n, v_scale(face.normal, v_dot(unit_n, face.normal)));
    let v_dir = v_try_normalize(v_proj)?;
    let u_dir = v_cross(v_dir, face.normal);
    let denom = v_dot(v_dir, unit_n);
    if denom.abs() <= 1e-12 {
        return None;
    }
    let sd0 = v_dot(v_sub(p0, origin), unit_n);
    let p_line = v_sub(p0, v_scale(v_dir, sd0 / denom));
    Some((p_line, u_dir, v_dir))
}

fn clip_face_against_plane(face: &Face, origin: Vec3, unit_n: Vec3) -> Result<FaceClip, String> {
    let (min_sd, max_sd) = face_sd_extrema(face, origin, unit_n);
    if min_sd >= -PLANE_EPS && max_sd <= PLANE_EPS {
        return Ok(if v_dot(face.normal, unit_n) > 0.0 {
            FaceClip::KeepUnchanged
        } else {
            FaceClip::Drop
        });
    }
    if max_sd <= PLANE_EPS {
        return Ok(FaceClip::KeepUnchanged);
    }
    if min_sd >= -PLANE_EPS {
        return Ok(FaceClip::Drop);
    }

    let Some((p_line, u_dir, v_dir)) = face_clip_line_basis(face, origin, unit_n) else {
        return Ok(if v_dot(face.normal, unit_n) > 0.0 {
            FaceClip::KeepUnchanged
        } else {
            FaceClip::Drop
        });
    };

    let has_normals =
        !face.outer.normals.is_empty() || face.holes.iter().any(|h| !h.normals.is_empty());

    let mut open_chains = Vec::new();
    let mut unclipped_holes = Vec::new();

    match clip_single_loop(
        &face.outer,
        origin,
        unit_n,
        p_line,
        u_dir,
        has_normals,
        face.normal,
    ) {
        LoopClip::Empty => return Ok(FaceClip::Drop),
        LoopClip::Closed(kept_outer) => {
            let mut out_face = face.clone();
            out_face.outer = kept_outer;
            return Ok(FaceClip::Clipped(vec![out_face]));
        }
        LoopClip::Open(mut chains) => open_chains.append(&mut chains),
    }

    for hole in &face.holes {
        match clip_single_loop(
            hole,
            origin,
            unit_n,
            p_line,
            u_dir,
            has_normals,
            face.normal,
        ) {
            LoopClip::Empty => {}
            LoopClip::Closed(kept_hole) => unclipped_holes.push(kept_hole),
            LoopClip::Open(mut chains) => open_chains.append(&mut chains),
        }
    }

    if open_chains.is_empty() {
        return Ok(FaceClip::Drop);
    }

    let paired = pair_open_chains(&open_chains, p_line, u_dir)?;
    let stitched_outers = stitch_chain_cycles(open_chains, &paired, p_line, u_dir, v_dir)?;
    if stitched_outers.is_empty() {
        return Ok(FaceClip::Drop);
    }

    let mut out_faces: Vec<Face> = stitched_outers
        .into_iter()
        .map(|(outer, _area)| Face {
            normal: face.normal,
            outer,
            holes: Vec::new(),
        })
        .collect();

    if !unclipped_holes.is_empty() {
        let outers_2d: Vec<(Vec<[f64; 2]>, f64)> = out_faces
            .iter()
            .map(|f| {
                let pts2: Vec<[f64; 2]> = f
                    .outer
                    .points
                    .iter()
                    .map(|&p| project_2d(p, p_line, u_dir, v_dir))
                    .collect();
                let area = signed_area_2d(&pts2);
                (pts2, area)
            })
            .collect();

        for hole in unclipped_holes {
            if let Some(&p_test) = hole.points.first() {
                let q = project_2d(p_test, p_line, u_dir, v_dir);
                if let Some((best_idx, _)) = outers_2d
                    .iter()
                    .enumerate()
                    .filter(|(_, (poly, _))| point_in_poly_2d(q, poly))
                    .min_by(|(_, (_, a0)), (_, (_, a1))| a0.total_cmp(a1))
                {
                    out_faces[best_idx].holes.push(hole);
                }
            }
        }
    }

    Ok(FaceClip::Clipped(out_faces))
}

fn collect_cut_segments_from_crossing_face(
    face: &Face,
    origin: Vec3,
    unit_n: Vec3,
    out: &mut Vec<(Vec3, Vec3)>,
) -> Result<(), String> {
    let Some((p_line, u_dir, _)) = face_clip_line_basis(face, origin, unit_n) else {
        return Ok(());
    };
    let mut open_chains = Vec::new();
    match clip_single_loop(
        &face.outer,
        origin,
        unit_n,
        p_line,
        u_dir,
        false,
        face.normal,
    ) {
        LoopClip::Empty | LoopClip::Closed(_) => return Ok(()),
        LoopClip::Open(mut chains) => open_chains.append(&mut chains),
    }
    for hole in &face.holes {
        if let LoopClip::Open(mut chains) =
            clip_single_loop(hole, origin, unit_n, p_line, u_dir, false, face.normal)
        {
            open_chains.append(&mut chains);
        }
    }
    if open_chains.is_empty() {
        return Ok(());
    }
    for chain in &open_chains {
        for w in chain.points.windows(2) {
            if v_dot(v_sub(w[0], origin), unit_n).abs() <= PLANE_EPS
                && v_dot(v_sub(w[1], origin), unit_n).abs() <= PLANE_EPS
            {
                out.push((w[0], w[1]));
            }
        }
    }
    let paired = pair_open_chains(&open_chains, p_line, u_dir)?;
    for &(exit_idx, entry_idx) in &paired {
        if let (Some(&p_exit), Some(&p_entry)) = (
            open_chains[exit_idx].points.last(),
            open_chains[entry_idx].points.first(),
        ) && v_len(v_sub(p_exit, p_entry)) > 1e-7
        {
            out.push((p_exit, p_entry));
        }
    }
    Ok(())
}

fn clip_single_loop(
    lp: &FaceLoop,
    origin: Vec3,
    unit_n: Vec3,
    p_line: Vec3,
    u_dir: Vec3,
    has_normals: bool,
    fallback_n: Vec3,
) -> LoopClip {
    let n = lp.points.len();
    if n < 3 {
        return LoopClip::Empty;
    }

    let get_normal = |idx: usize| -> Vec3 {
        if has_normals {
            lp.normals.get(idx).copied().unwrap_or(fallback_n)
        } else {
            fallback_n
        }
    };

    // Subdivide edges that strictly cross the plane.
    let mut sub_pts = Vec::with_capacity(n + 4);
    let mut sub_norms = Vec::with_capacity(if has_normals { n + 4 } else { 0 });
    let mut sub_feats = Vec::with_capacity(n + 4);
    let mut sub_sds = Vec::with_capacity(n + 4);

    for i in 0..n {
        let j = (i + 1) % n;
        let a = lp.points[i];
        let b = lp.points[j];
        let sd_a = v_dot(v_sub(a, origin), unit_n);
        let sd_b = v_dot(v_sub(b, origin), unit_n);
        let feat = lp.feature.get(i).copied().unwrap_or(true);
        let na = get_normal(i);

        sub_pts.push(a);
        if has_normals {
            sub_norms.push(na);
        }
        sub_feats.push(feat);
        sub_sds.push(sd_a);

        let ca = classify_sd(sd_a);
        let cb = classify_sd(sd_b);
        if (ca == SdClass::Inside && cb == SdClass::Outside)
            || (ca == SdClass::Outside && cb == SdClass::Inside)
        {
            let t = sd_a / (sd_a - sd_b);
            let p_cut = v_lerp(a, b, t);
            sub_pts.push(p_cut);
            if has_normals {
                let nb = get_normal(j);
                let n_cut = v_try_normalize(v_lerp(na, nb, t)).unwrap_or(fallback_n);
                sub_norms.push(n_cut);
            }
            sub_feats.push(feat);
            sub_sds.push(0.0);
        }
    }

    let m = sub_pts.len();
    let mut edge_kept = Vec::with_capacity(m);
    let mut kept_count = 0usize;
    for i in 0..m {
        let j = (i + 1) % m;
        let ca = classify_sd(sub_sds[i]);
        let cb = classify_sd(sub_sds[j]);
        let keep = match (ca, cb) {
            (SdClass::Inside, SdClass::Inside)
            | (SdClass::Inside, SdClass::On)
            | (SdClass::On, SdClass::Inside) => true,
            (SdClass::On, SdClass::On) => {
                let ua = v_dot(v_sub(sub_pts[i], p_line), u_dir);
                let ub = v_dot(v_sub(sub_pts[j], p_line), u_dir);
                ub - ua <= 1e-9
            }
            _ => false,
        };
        if keep {
            kept_count += 1;
        }
        edge_kept.push(keep);
    }

    if kept_count == 0 {
        return LoopClip::Empty;
    }
    if kept_count == m {
        return LoopClip::Closed(FaceLoop {
            points: sub_pts,
            normals: sub_norms,
            feature: sub_feats,
        });
    }

    // Find a dropped -> kept transition to start extracting maximal kept chains.
    let first_start = (0..m)
        .find(|&i| edge_kept[i] && !edge_kept[(i + m - 1) % m])
        .unwrap_or(0);

    let mut chains = Vec::new();
    let mut idx = 0usize;
    while idx < m {
        let cur = (first_start + idx) % m;
        if !edge_kept[cur] {
            idx += 1;
            continue;
        }
        let mut pts = vec![sub_pts[cur]];
        let mut norms = if has_normals {
            vec![sub_norms[cur]]
        } else {
            Vec::new()
        };
        let mut feats = Vec::new();
        while idx < m {
            let e = (first_start + idx) % m;
            if !edge_kept[e] {
                break;
            }
            let next_v = (e + 1) % m;
            pts.push(sub_pts[next_v]);
            if has_normals {
                norms.push(sub_norms[next_v]);
            }
            feats.push(sub_feats[e]);
            idx += 1;
        }
        chains.push(KeptChain {
            points: pts,
            normals: norms,
            feature: feats,
        });
    }

    LoopClip::Open(chains)
}

/// Pairs each EXIT chain end with the next ENTRY chain start along `-u_dir`.
/// Returns `(exit_chain_idx, entry_chain_idx)` pairs.
fn pair_open_chains(
    chains: &[KeptChain],
    p_line: Vec3,
    u_dir: Vec3,
) -> Result<Vec<(usize, usize)>, String> {
    let mut endpoints = Vec::with_capacity(chains.len() * 2);
    for (idx, chain) in chains.iter().enumerate() {
        let p_entry = chain
            .points
            .first()
            .ok_or_else(|| "empty kept chain during clip".to_string())?;
        let p_exit = chain
            .points
            .last()
            .ok_or_else(|| "empty kept chain during clip".to_string())?;
        endpoints.push(LineEndpoint {
            u: v_dot(v_sub(*p_exit, p_line), u_dir),
            chain_idx: idx,
            is_exit: true,
        });
        endpoints.push(LineEndpoint {
            u: v_dot(v_sub(*p_entry, p_line), u_dir),
            chain_idx: idx,
            is_exit: false,
        });
    }
    endpoints.sort_by(|a, b| b.u.total_cmp(&a.u).then_with(|| b.is_exit.cmp(&a.is_exit)));

    let mut pairs = Vec::with_capacity(chains.len());
    for &[mut first, mut second] in endpoints.as_chunks::<2>().0 {
        if !first.is_exit && second.is_exit && (first.u - second.u).abs() <= 1e-5 {
            std::mem::swap(&mut first, &mut second);
        }
        if !first.is_exit || second.is_exit {
            return Err("non-alternating clip line crossings on planar face".into());
        }
        pairs.push((first.chain_idx, second.chain_idx));
    }
    Ok(pairs)
}

fn stitch_chain_cycles(
    chains: Vec<KeptChain>,
    pairs: &[(usize, usize)],
    p_line: Vec3,
    u_dir: Vec3,
    v_dir: Vec3,
) -> Result<Vec<(FaceLoop, f64)>, String> {
    let k = chains.len();
    let mut next_chain = vec![usize::MAX; k];
    for &(exit_idx, entry_idx) in pairs {
        next_chain[exit_idx] = entry_idx;
    }

    let mut visited = vec![false; k];
    let mut out = Vec::new();
    for start in 0..k {
        if visited[start] {
            continue;
        }
        let mut pts = Vec::new();
        let mut norms = Vec::new();
        let mut feats = Vec::new();
        let has_normals = !chains[start].normals.is_empty();

        let mut cur = start;
        let mut steps = 0usize;
        while !visited[cur] {
            if steps > k {
                return Err("cycle overflow while stitching clipped face loops".into());
            }
            steps += 1;
            visited[cur] = true;
            let chain = &chains[cur];
            // Append all interior segments of `chain`.
            if pts.is_empty() {
                pts.extend_from_slice(&chain.points);
                if has_normals {
                    norms.extend_from_slice(&chain.normals);
                }
                feats.extend_from_slice(&chain.feature);
            } else if let Some(&prev_end) = pts.last() {
                let first_pt = chain.points[0];
                if v_len(v_sub(prev_end, first_pt)) > 1e-7 {
                    // Cut segment from previous chain's exit to this chain's entry.
                    feats.push(true);
                    pts.extend_from_slice(&chain.points);
                    if has_normals {
                        norms.extend_from_slice(&chain.normals);
                    }
                    feats.extend_from_slice(&chain.feature);
                } else {
                    pts.extend_from_slice(&chain.points[1..]);
                    if has_normals {
                        norms.extend_from_slice(&chain.normals[1..]);
                    }
                    feats.extend_from_slice(&chain.feature);
                }
            }
            cur = next_chain[cur];
            if cur == usize::MAX {
                return Err("broken chain link while stitching clipped face loops".into());
            }
        }

        // Close back to start: cut segment from last point to pts[0] if non-zero.
        if let (Some(&last_p), Some(&first_p)) = (pts.last(), pts.first()) {
            if v_len(v_sub(last_p, first_p)) > 1e-7 {
                feats.push(true);
            } else {
                pts.pop();
                if has_normals {
                    norms.pop();
                }
            }
        }

        if pts.len() >= 3 && feats.len() == pts.len() {
            let pts2: Vec<[f64; 2]> = pts
                .iter()
                .map(|&p| project_2d(p, p_line, u_dir, v_dir))
                .collect();
            let area = signed_area_2d(&pts2);
            if area > AREA_EPS {
                out.push((
                    FaceLoop {
                        points: pts,
                        normals: norms,
                        feature: feats,
                    },
                    area,
                ));
            }
        }
    }
    Ok(out)
}

struct VertexWelder {
    cell: f64,
    pts_2d: Vec<[f64; 2]>,
    grid: BTreeMap<(i64, i64), Vec<usize>>,
}

impl VertexWelder {
    fn new(tol: f64) -> Self {
        Self {
            cell: (tol * 2.0).max(1e-7),
            pts_2d: Vec::new(),
            grid: BTreeMap::new(),
        }
    }

    fn key(&self, p: [f64; 2]) -> (i64, i64) {
        (
            (p[0] / self.cell).floor() as i64,
            (p[1] / self.cell).floor() as i64,
        )
    }

    fn intern(&mut self, p: [f64; 2], tol: f64) -> usize {
        let (kx, ky) = self.key(p);
        let tol2 = tol * tol;
        let mut best: Option<(usize, f64)> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(bucket) = self.grid.get(&(kx + dx, ky + dy)) {
                    for &idx in bucket {
                        let q = self.pts_2d[idx];
                        let d2 = (p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2);
                        if d2 <= tol2 && best.is_none_or(|(_, bd2)| d2 < bd2) {
                            best = Some((idx, d2));
                        }
                    }
                }
            }
        }
        if let Some((idx, _)) = best {
            return idx;
        }
        let idx = self.pts_2d.len();
        self.pts_2d.push(p);
        self.grid.entry((kx, ky)).or_default().push(idx);
        idx
    }
}

/// Splits T-junctions, cancels opposite half-edges, and chains unmatched
/// half-edges (reversed) into closed planar `Face`s with outward normal `unit_n`.
pub(crate) fn assemble_cap_faces_from_segments(
    segments: &[(Vec3, Vec3)],
    origin: Vec3,
    unit_n: Vec3,
) -> Result<Vec<Face>, String> {
    if segments.is_empty() {
        return Ok(Vec::new());
    }
    let (u_cap, v_cap) = orthonormal_frame(unit_n);
    let mut welder = VertexWelder::new(WELD_EPS);
    let mut raw_edges = Vec::with_capacity(segments.len());
    for &(a, b) in segments {
        let ia = welder.intern(project_2d(a, origin, u_cap, v_cap), WELD_EPS);
        let ib = welder.intern(project_2d(b, origin, u_cap, v_cap), WELD_EPS);
        if ia != ib {
            raw_edges.push((ia, ib));
        }
    }
    if raw_edges.is_empty() {
        return Ok(Vec::new());
    }

    let pts = &welder.pts_2d;
    let weld2 = WELD_EPS * WELD_EPS;
    // Split every segment at any welded vertex lying strictly in its interior.
    let mut net: BTreeMap<(usize, usize), i32> = BTreeMap::new();
    for &(ia, ib) in &raw_edges {
        let a = pts[ia];
        let b = pts[ib];
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let len2 = dx * dx + dy * dy;
        if len2 <= weld2 {
            continue;
        }
        let min_x = a[0].min(b[0]) - WELD_EPS;
        let max_x = a[0].max(b[0]) + WELD_EPS;
        let min_y = a[1].min(b[1]) - WELD_EPS;
        let max_y = a[1].max(b[1]) + WELD_EPS;

        let mut splits: Vec<(f64, usize)> = Vec::new();
        for (k, &p) in pts.iter().enumerate() {
            if k == ia || k == ib {
                continue;
            }
            if p[0] < min_x || p[0] > max_x || p[1] < min_y || p[1] > max_y {
                continue;
            }
            let px = p[0] - a[0];
            let py = p[1] - a[1];
            let t = (px * dx + py * dy) / len2;
            if t <= 0.0 || t >= 1.0 {
                continue;
            }
            let proj_x = a[0] + t * dx;
            let proj_y = a[1] + t * dy;
            let perp2 = (p[0] - proj_x).powi(2) + (p[1] - proj_y).powi(2);
            if perp2 <= weld2
                && (px * px + py * py) > weld2
                && ((p[0] - b[0]).powi(2) + (p[1] - b[1]).powi(2)) > weld2
            {
                splits.push((t, k));
            }
        }
        if splits.is_empty() {
            record_directed_edge(&mut net, ia, ib);
        } else {
            splits.sort_by(|x, y| x.0.total_cmp(&y.0));
            let mut prev = ia;
            for (_, mid) in splits {
                if prev != mid {
                    record_directed_edge(&mut net, prev, mid);
                    prev = mid;
                }
            }
            if prev != ib {
                record_directed_edge(&mut net, prev, ib);
            }
        }
    }

    // Reversed unmatched edges form the cap boundary.
    let mut outgoing: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut total_cap_edges = 0usize;
    for ((u, v), count) in net {
        if count > 0 {
            for _ in 0..count {
                outgoing.entry(v).or_default().push(u);
                total_cap_edges += 1;
            }
        } else if count < 0 {
            for _ in 0..(-count) {
                outgoing.entry(u).or_default().push(v);
                total_cap_edges += 1;
            }
        }
    }
    if total_cap_edges == 0 {
        return Ok(Vec::new());
    }

    let loops = chain_2d_loops(outgoing, pts, total_cap_edges)?;
    let mut outers: Vec<(Vec<[f64; 2]>, f64)> = Vec::new();
    let mut holes: Vec<Vec<[f64; 2]>> = Vec::new();
    for loop_ids in loops {
        let loop_2d: Vec<[f64; 2]> = loop_ids.into_iter().map(|idx| pts[idx]).collect();
        let area = signed_area_2d(&loop_2d);
        if area > AREA_EPS {
            outers.push((loop_2d, area));
        } else if area < -AREA_EPS {
            holes.push(loop_2d);
        }
    }
    if outers.is_empty() {
        return Ok(Vec::new());
    }

    let mut faces: Vec<Face> = outers
        .iter()
        .map(|(outer_2d, _)| Face {
            normal: unit_n,
            outer: FaceLoop {
                points: outer_2d
                    .iter()
                    .map(|&uv| lift_2d(uv, origin, u_cap, v_cap))
                    .collect(),
                normals: Vec::new(),
                feature: vec![true; outer_2d.len()],
            },
            holes: Vec::new(),
        })
        .collect();

    for hole_2d in holes {
        let probe = loop_probe_point(&hole_2d);
        if let Some((best_idx, _)) = outers
            .iter()
            .enumerate()
            .filter(|(_, (outer_2d, _))| point_in_poly_2d(probe, outer_2d))
            .min_by(|(_, (_, a0)), (_, (_, a1))| a0.total_cmp(a1))
        {
            let hole_loop = FaceLoop {
                points: hole_2d
                    .iter()
                    .map(|&uv| lift_2d(uv, origin, u_cap, v_cap))
                    .collect(),
                normals: Vec::new(),
                feature: vec![true; hole_2d.len()],
            };
            faces[best_idx].holes.push(hole_loop);
        }
    }

    Ok(faces)
}

fn loop_probe_point(ring: &[[f64; 2]]) -> [f64; 2] {
    if ring.len() >= 2 {
        [
            0.5 * (ring[0][0] + ring[1][0]),
            0.5 * (ring[0][1] + ring[1][1]),
        ]
    } else {
        ring[0]
    }
}

#[inline]
fn record_directed_edge(net: &mut BTreeMap<(usize, usize), i32>, u: usize, v: usize) {
    if u < v {
        *net.entry((u, v)).or_default() += 1;
    } else if v < u {
        *net.entry((v, u)).or_default() -= 1;
    }
}

fn dir_2d(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len = dx.hypot(dy);
    if len <= 1e-12 {
        [1.0, 0.0]
    } else {
        [dx / len, dy / len]
    }
}

fn chain_2d_loops(
    mut outgoing: BTreeMap<usize, Vec<usize>>,
    pts: &[[f64; 2]],
    max_edges: usize,
) -> Result<Vec<Vec<usize>>, String> {
    let mut loops = Vec::new();
    while let Some(&start_v) = outgoing.keys().next() {
        let next_v = {
            let list = outgoing
                .get_mut(&start_v)
                .ok_or_else(|| "missing start vertex during cap loop chaining".to_string())?;
            let v = list.remove(0);
            if list.is_empty() {
                outgoing.remove(&start_v);
            }
            v
        };
        let mut ring = vec![start_v];
        let mut prev_dir = dir_2d(pts[start_v], pts[next_v]);
        let mut cur_v = next_v;
        while cur_v != start_v {
            if ring.len() > max_edges {
                return Err("loop overflow during cap chaining".into());
            }
            ring.push(cur_v);
            let candidates = outgoing
                .get_mut(&cur_v)
                .ok_or_else(|| "open edge chain during cap loop assembly".to_string())?;
            let pick = if candidates.len() == 1 {
                0
            } else {
                let mut best_i = 0;
                let mut best_score = f64::INFINITY;
                for (i, &cand) in candidates.iter().enumerate() {
                    let next_dir = dir_2d(pts[cur_v], pts[cand]);
                    let sin = prev_dir[0] * next_dir[1] - prev_dir[1] * next_dir[0];
                    let cos = prev_dir[0] * next_dir[0] + prev_dir[1] * next_dir[1];
                    let score = if sin.abs() < 1e-12 && cos < 0.0 {
                        PI
                    } else {
                        sin.atan2(cos)
                    };
                    if score < best_score {
                        best_score = score;
                        best_i = i;
                    }
                }
                best_i
            };
            let picked = candidates.remove(pick);
            if candidates.is_empty() {
                outgoing.remove(&cur_v);
            }
            prev_dir = dir_2d(pts[cur_v], pts[picked]);
            cur_v = picked;
        }
        if ring.len() >= 3 {
            loops.push(ring);
        }
    }
    Ok(loops)
}

pub(crate) type Shape2d = (Vec<[f64; 2]>, Vec<Vec<[f64; 2]>>);

/// Runs an `i_overlay` boolean on 2D shapes in `(u, v)` and returns normalized
/// `(outer_ccw, holes_cw)` rings.
pub(crate) fn overlay_2d_shapes(
    subject: &impl ShapeResource<[f64; 2]>,
    clip: &impl ShapeResource<[f64; 2]>,
    rule: OverlayRule,
) -> Vec<Shape2d> {
    let raw = subject.overlay(clip, rule, FillRule::NonZero);
    let mut out = Vec::with_capacity(raw.len());
    for mut shape in raw {
        if shape.is_empty() {
            continue;
        }
        let mut outer = shape.remove(0);
        orient_2d_ring(&mut outer, true);
        if outer.len() < 3 || signed_area_2d(&outer) <= AREA_EPS {
            continue;
        }
        let mut holes = Vec::with_capacity(shape.len());
        for mut h in shape {
            orient_2d_ring(&mut h, false);
            if h.len() >= 3 && signed_area_2d(&h) < -AREA_EPS {
                holes.push(h);
            }
        }
        out.push((outer, holes));
    }
    out
}

#[cfg(test)]
pub(crate) mod test_helpers {
    use super::*;

    pub(crate) fn box_mesh(lo: Vec3, hi: Vec3) -> FaceMesh {
        let p000 = Vec3 {
            x: lo.x,
            y: lo.y,
            z: lo.z,
        };
        let p100 = Vec3 {
            x: hi.x,
            y: lo.y,
            z: lo.z,
        };
        let p110 = Vec3 {
            x: hi.x,
            y: hi.y,
            z: lo.z,
        };
        let p010 = Vec3 {
            x: lo.x,
            y: hi.y,
            z: lo.z,
        };
        let p001 = Vec3 {
            x: lo.x,
            y: lo.y,
            z: hi.z,
        };
        let p101 = Vec3 {
            x: hi.x,
            y: lo.y,
            z: hi.z,
        };
        let p111 = Vec3 {
            x: hi.x,
            y: hi.y,
            z: hi.z,
        };
        let p011 = Vec3 {
            x: lo.x,
            y: hi.y,
            z: hi.z,
        };

        let quad = |normal: Vec3, pts: [Vec3; 4]| Face {
            normal,
            outer: FaceLoop {
                points: pts.to_vec(),
                normals: Vec::new(),
                feature: vec![true; 4],
            },
            holes: Vec::new(),
        };

        FaceMesh {
            faces: vec![
                quad(
                    Vec3 {
                        x: 0.0,
                        y: 0.0,
                        z: -1.0,
                    },
                    [p000, p010, p110, p100],
                ),
                quad(
                    Vec3 {
                        x: 0.0,
                        y: 0.0,
                        z: 1.0,
                    },
                    [p001, p101, p111, p011],
                ),
                quad(
                    Vec3 {
                        x: 0.0,
                        y: -1.0,
                        z: 0.0,
                    },
                    [p000, p100, p101, p001],
                ),
                quad(
                    Vec3 {
                        x: 0.0,
                        y: 1.0,
                        z: 0.0,
                    },
                    [p110, p010, p011, p111],
                ),
                quad(
                    Vec3 {
                        x: -1.0,
                        y: 0.0,
                        z: 0.0,
                    },
                    [p010, p000, p001, p011],
                ),
                quad(
                    Vec3 {
                        x: 1.0,
                        y: 0.0,
                        z: 0.0,
                    },
                    [p100, p110, p111, p101],
                ),
            ],
        }
    }

    pub(crate) fn hollow_box_with_through_hole(
        lo: Vec3,
        hi: Vec3,
        hole_lo: [f64; 2],
        hole_hi: [f64; 2],
    ) -> FaceMesh {
        let mut mesh = box_mesh(lo, hi);
        let h00_b = Vec3 {
            x: hole_lo[0],
            y: hole_lo[1],
            z: lo.z,
        };
        let h10_b = Vec3 {
            x: hole_hi[0],
            y: hole_lo[1],
            z: lo.z,
        };
        let h11_b = Vec3 {
            x: hole_hi[0],
            y: hole_hi[1],
            z: lo.z,
        };
        let h01_b = Vec3 {
            x: hole_lo[0],
            y: hole_hi[1],
            z: lo.z,
        };
        let h00_t = Vec3 {
            x: hole_lo[0],
            y: hole_lo[1],
            z: hi.z,
        };
        let h10_t = Vec3 {
            x: hole_hi[0],
            y: hole_lo[1],
            z: hi.z,
        };
        let h11_t = Vec3 {
            x: hole_hi[0],
            y: hole_hi[1],
            z: hi.z,
        };
        let h01_t = Vec3 {
            x: hole_lo[0],
            y: hole_hi[1],
            z: hi.z,
        };

        // Bottom (normal -Z): CW seen from outside (-Z)
        mesh.faces[0].holes.push(FaceLoop {
            points: vec![h00_b, h10_b, h11_b, h01_b],
            normals: Vec::new(),
            feature: vec![true; 4],
        });
        // Top (normal +Z): CW seen from outside (+Z)
        mesh.faces[1].holes.push(FaceLoop {
            points: vec![h00_t, h01_t, h11_t, h10_t],
            normals: Vec::new(),
            feature: vec![true; 4],
        });

        let quad = |normal: Vec3, pts: [Vec3; 4]| Face {
            normal,
            outer: FaceLoop {
                points: pts.to_vec(),
                normals: Vec::new(),
                feature: vec![true; 4],
            },
            holes: Vec::new(),
        };
        // Inner walls face inward into the hole (CCW seen from inside the hole).
        mesh.faces.extend([
            quad(
                Vec3 {
                    x: 0.0,
                    y: 1.0,
                    z: 0.0,
                },
                [h10_b, h00_b, h00_t, h10_t],
            ),
            quad(
                Vec3 {
                    x: -1.0,
                    y: 0.0,
                    z: 0.0,
                },
                [h11_b, h10_b, h10_t, h11_t],
            ),
            quad(
                Vec3 {
                    x: 0.0,
                    y: -1.0,
                    z: 0.0,
                },
                [h01_b, h11_b, h11_t, h01_t],
            ),
            quad(
                Vec3 {
                    x: 1.0,
                    y: 0.0,
                    z: 0.0,
                },
                [h00_b, h01_b, h01_t, h00_t],
            ),
        ]);
        mesh
    }

    pub(crate) fn face_mesh_volume(mesh: &FaceMesh) -> f64 {
        let mut total = 0.0;
        for face in &mesh.faces {
            let Some(&p0) = face.outer.points.first() else {
                continue;
            };
            let mut face_area = 0.0;
            for lp in std::iter::once(&face.outer).chain(face.holes.iter()) {
                let n = lp.points.len();
                if n < 3 {
                    continue;
                }
                for i in 0..n {
                    let a = v_sub(lp.points[i], p0);
                    let b = v_sub(lp.points[(i + 1) % n], p0);
                    face_area += 0.5 * v_dot(face.normal, v_cross(a, b));
                }
            }
            total += v_dot(p0, face.normal) * face_area;
        }
        total / 3.0
    }

    pub(crate) fn assert_face_invariants_and_closed(mesh: &FaceMesh) {
        const TOL: f64 = 1e-4;
        let tol2 = TOL * TOL;

        for (fi, face) in mesh.faces.iter().enumerate() {
            assert!(
                (v_len(face.normal) - 1.0).abs() <= 1e-5,
                "face {fi} normal not unit"
            );
            let p0 = face.outer.points[0];
            let (u, v) = orthonormal_frame(face.normal);
            for (li, lp) in std::iter::once(&face.outer)
                .chain(face.holes.iter())
                .enumerate()
            {
                assert!(lp.points.len() >= 3, "face {fi} loop {li} < 3 pts");
                assert_eq!(lp.feature.len(), lp.points.len());
                if !lp.normals.is_empty() {
                    assert_eq!(lp.normals.len(), lp.points.len());
                }
                for &p in &lp.points {
                    let dist = v_dot(v_sub(p, p0), face.normal).abs();
                    assert!(dist <= 1e-5, "face {fi} loop {li} non-planar by {dist}");
                }
                let pts2: Vec<[f64; 2]> =
                    lp.points.iter().map(|&p| project_2d(p, p0, u, v)).collect();
                let area = signed_area_2d(&pts2);
                if li == 0 {
                    assert!(area > 1e-10, "face {fi} outer non-CCW area={area}");
                } else {
                    assert!(area < -1e-10, "face {fi} hole non-CW area={area}");
                }
            }
        }

        // Weld 3D vertices and verify closure up to T-junctions.
        let mut verts: Vec<Vec3> = Vec::new();
        let mut intern = |p: Vec3| -> usize {
            for (idx, &q) in verts.iter().enumerate() {
                if v_len(v_sub(p, q)) <= TOL {
                    return idx;
                }
            }
            verts.push(p);
            verts.len() - 1
        };

        let mut raw_segs = Vec::new();
        for face in &mesh.faces {
            for lp in std::iter::once(&face.outer).chain(face.holes.iter()) {
                let n = lp.points.len();
                for i in 0..n {
                    let ia = intern(lp.points[i]);
                    let ib = intern(lp.points[(i + 1) % n]);
                    if ia != ib {
                        raw_segs.push((ia, ib));
                    }
                }
            }
        }

        let mut net: BTreeMap<(usize, usize), i32> = BTreeMap::new();
        for (ia, ib) in raw_segs {
            let a = verts[ia];
            let b = verts[ib];
            let ab = v_sub(b, a);
            let len2 = v_dot(ab, ab);
            let mut splits = Vec::new();
            for (k, &p) in verts.iter().enumerate() {
                if k == ia || k == ib {
                    continue;
                }
                let ap = v_sub(p, a);
                let t = v_dot(ap, ab) / len2;
                if t <= 0.0 || t >= 1.0 {
                    continue;
                }
                let proj = v_add(a, v_scale(ab, t));
                let perp = v_sub(p, proj);
                if v_dot(perp, perp) <= tol2
                    && v_dot(ap, ap) > tol2
                    && v_dot(v_sub(p, b), v_sub(p, b)) > tol2
                {
                    splits.push((t, k));
                }
            }
            splits.sort_by(|x, y| x.0.total_cmp(&y.0));
            let mut prev = ia;
            for (_, mid) in splits {
                if prev != mid {
                    record_directed_edge(&mut net, prev, mid);
                    prev = mid;
                }
            }
            if prev != ib {
                record_directed_edge(&mut net, prev, ib);
            }
        }

        let unmatched: Vec<_> = net.into_iter().filter(|&(_, c)| c != 0).collect();
        assert!(
            unmatched.is_empty(),
            "mesh not closed: {} unmatched edge(s): {:?}",
            unmatched.len(),
            &unmatched[..unmatched.len().min(5)]
        );
    }
}

#[cfg(test)]
mod tests {
    use super::test_helpers::*;
    use super::*;

    #[test]
    fn oblique_clip_on_box_matches_analytic_volume_and_closure() {
        let mut mesh = box_mesh(
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            Vec3 {
                x: 10.0,
                y: 20.0,
                z: 10.0,
            },
        );
        // Plane passing through (0, 0, 4) with slope dz/dy = 0.25 -> normal = (0, 0.25, -1)
        //Wait: keep z >= 4 + 0.25*y (remove below) or keep z <= 4 + 0.25*y (remove above):
        //Keep z <= 4 + 0.25 * y: at y=0, z=4; at y=20, z=9 -> all in [0,10]!
        // Analytic volume = 10 * 20 * (4 + 9) / 2 = 1300.0
        let normal = v_try_normalize(Vec3 {
            x: 0.0,
            y: -0.25,
            z: 1.0,
        })
        .unwrap();
        clip_plane(
            &mut mesh,
            Vec3 {
                x: 5.0,
                y: 0.0,
                z: 4.0,
            },
            normal,
            &PreviewOptions::default(),
        )
        .unwrap();

        assert_face_invariants_and_closed(&mesh);
        let vol = face_mesh_volume(&mesh);
        assert!((vol - 1300.0).abs() <= 1300.0 * 0.005, "vol={vol}");
    }

    #[test]
    fn clip_through_vertex_and_coincident_face_and_noop_and_empty() {
        // 1. Plane slicing diagonally through vertices (0,0,0), (10,0,10), (0,10,0), (10,10,10)
        // Keeps x >= z -> triangular prism with half the cube volume = 500.0.
        let mut diag = box_mesh(
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            Vec3 {
                x: 10.0,
                y: 10.0,
                z: 10.0,
            },
        );
        let n_diag = v_try_normalize(Vec3 {
            x: -1.0,
            y: 0.0,
            z: 1.0,
        })
        .unwrap();
        clip_plane(
            &mut diag,
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            n_diag,
            &PreviewOptions::default(),
        )
        .unwrap();
        assert_face_invariants_and_closed(&diag);
        let vol = face_mesh_volume(&diag);
        assert!((vol - 500.0).abs() <= 500.0 * 0.005, "diag vol={vol}");

        // 2. Plane coincident with top face z = 10 (outward +Z): no-op.
        let mut coin = box_mesh(
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            Vec3 {
                x: 10.0,
                y: 10.0,
                z: 10.0,
            },
        );
        clip_plane(
            &mut coin,
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 10.0,
            },
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            },
            &PreviewOptions::default(),
        )
        .unwrap();
        assert_face_invariants_and_closed(&coin);
        assert!((face_mesh_volume(&coin) - 1000.0).abs() <= 1e-6);

        // 3. Plane missing the body completely (z = 25, normal +Z): no-op.
        clip_plane(
            &mut coin,
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 25.0,
            },
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            },
            &PreviewOptions::default(),
        )
        .unwrap();
        assert!((face_mesh_volume(&coin) - 1000.0).abs() <= 1e-6);

        // 4. Plane removing everything (z = -1, normal +Z): empty mesh, Ok(()).
        clip_plane(
            &mut coin,
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: -1.0,
            },
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            },
            &PreviewOptions::default(),
        )
        .unwrap();
        assert!(coin.faces.is_empty());

        // 5. Plane coincident with bottom face z = 0, normal +Z: removes everything.
        let mut coin_drop = box_mesh(
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            Vec3 {
                x: 10.0,
                y: 10.0,
                z: 10.0,
            },
        );
        clip_plane(
            &mut coin_drop,
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            },
            &PreviewOptions::default(),
        )
        .unwrap();
        assert!(coin_drop.faces.is_empty());
    }

    #[test]
    fn clip_cuts_through_box_with_hole_and_interpolates_normals() {
        let mut mesh = hollow_box_with_through_hole(
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            Vec3 {
                x: 10.0,
                y: 10.0,
                z: 10.0,
            },
            [3.0, 3.0],
            [7.0, 7.0],
        );
        // Add shading normals on one wall to verify interpolation.
        mesh.faces[2].outer.normals = vec![
            v_try_normalize(Vec3 {
                x: -0.2,
                y: -1.0,
                z: 0.0,
            })
            .unwrap(),
            v_try_normalize(Vec3 {
                x: 0.2,
                y: -1.0,
                z: 0.0,
            })
            .unwrap(),
            v_try_normalize(Vec3 {
                x: 0.2,
                y: -1.0,
                z: 0.0,
            })
            .unwrap(),
            v_try_normalize(Vec3 {
                x: -0.2,
                y: -1.0,
                z: 0.0,
            })
            .unwrap(),
        ];

        // Clip obliquely through the hole: at y=0, z=4; at y=10, z=8 -> avg z = 6.
        // Outer area = 100, hole area = 16 -> net area = 84 -> volume = 84 * 6 = 504.0.
        let normal = v_try_normalize(Vec3 {
            x: 0.0,
            y: -0.4,
            z: 1.0,
        })
        .unwrap();
        clip_plane(
            &mut mesh,
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 4.0,
            },
            normal,
            &PreviewOptions::default(),
        )
        .unwrap();

        assert_face_invariants_and_closed(&mesh);
        let vol = face_mesh_volume(&mesh);
        assert!((vol - 504.0).abs() <= 504.0 * 0.005, "vol={vol}");
        // Verify interpolated normals exist on the clipped wall.
        let wall = mesh
            .faces
            .iter()
            .find(|f| f.normal.y < -0.9)
            .expect("front wall");
        assert_eq!(wall.outer.normals.len(), wall.outer.points.len());
    }

    #[test]
    fn clip_coincident_with_step_ledge_closes_tower_cap() {
        // L-shaped stepped solid: bottom [0,10]x[0,10]x[0,5], tower [5,10]x[0,10]x[5,10].
        // Model as a closed FaceMesh with a step ledge at z=5 (x in [0,5]) and tower wall at x=5 (z in [5,10]).
        let quad = |normal: Vec3, pts: [Vec3; 4]| Face {
            normal,
            outer: FaceLoop {
                points: pts.to_vec(),
                normals: Vec::new(),
                feature: vec![true; 4],
            },
            holes: Vec::new(),
        };
        let p = |x, y, z| Vec3 { x, y, z };
        let mut mesh = FaceMesh {
            faces: vec![
                // Bottom z=0 (normal -Z)
                quad(
                    p(0., 0., -1.),
                    [
                        p(0., 0., 0.),
                        p(0., 10., 0.),
                        p(10., 10., 0.),
                        p(10., 0., 0.),
                    ],
                ),
                // Left x=0 (normal -X)
                quad(
                    p(-1., 0., 0.),
                    [p(0., 10., 0.), p(0., 0., 0.), p(0., 0., 5.), p(0., 10., 5.)],
                ),
                // Ledge top z=5, x in [0,5] (normal +Z)
                quad(
                    p(0., 0., 1.),
                    [p(0., 0., 5.), p(5., 0., 5.), p(5., 10., 5.), p(0., 10., 5.)],
                ),
                // Tower step wall x=5, z in [5,10] (normal -X)
                quad(
                    p(-1., 0., 0.),
                    [
                        p(5., 10., 5.),
                        p(5., 0., 5.),
                        p(5., 0., 10.),
                        p(5., 10., 10.),
                    ],
                ),
                // Tower top z=10, x in [5,10] (normal +Z)
                quad(
                    p(0., 0., 1.),
                    [
                        p(5., 0., 10.),
                        p(10., 0., 10.),
                        p(10., 10., 10.),
                        p(5., 10., 10.),
                    ],
                ),
                // Right x=10, z in [0,10] (normal +X)
                quad(
                    p(1., 0., 0.),
                    [
                        p(10., 0., 0.),
                        p(10., 10., 0.),
                        p(10., 10., 10.),
                        p(10., 0., 10.),
                    ],
                ),
                // Front L-polygon y=0 (normal -Y)
                Face {
                    normal: p(0., -1., 0.),
                    outer: FaceLoop {
                        points: vec![
                            p(0., 0., 0.),
                            p(10., 0., 0.),
                            p(10., 0., 10.),
                            p(5., 0., 10.),
                            p(5., 0., 5.),
                            p(0., 0., 5.),
                        ],
                        normals: Vec::new(),
                        feature: vec![true; 6],
                    },
                    holes: Vec::new(),
                },
                // Rear L-polygon y=10 (normal +Y)
                Face {
                    normal: p(0., 1., 0.),
                    outer: FaceLoop {
                        points: vec![
                            p(10., 10., 0.),
                            p(0., 10., 0.),
                            p(0., 10., 5.),
                            p(5., 10., 5.),
                            p(5., 10., 10.),
                            p(10., 10., 10.),
                        ],
                        normals: Vec::new(),
                        feature: vec![true; 6],
                    },
                    holes: Vec::new(),
                },
            ],
        };
        assert_face_invariants_and_closed(&mesh);
        // Clip at z = 5 with normal +Z (coincident with the ledge top face!).
        clip_plane(
            &mut mesh,
            p(0., 0., 5.),
            p(0., 0., 1.),
            &PreviewOptions::default(),
        )
        .unwrap();
        assert_face_invariants_and_closed(&mesh);
        let vol = face_mesh_volume(&mesh);
        assert!((vol - 500.0).abs() <= 1e-4, "stepped vol={vol}");
    }
}
