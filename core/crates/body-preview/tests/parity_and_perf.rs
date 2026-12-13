//! Parity, M-2 structural digest, and release-mode speed tests for
//! `boardstudio-body-preview`.
//!
//! ## Regenerating committed fixtures
//! 1. Export the demo mechanical inputs once:
//!    ```sh
//!    BOARDSTUDIO_MECH_BENCH_DIR=/tmp/bs-bench cargo test -p boardstudio-web-workspaces \
//!      export_case_demo_mechanical_bench_inputs -- --ignored
//!    ```
//! 2. Regenerate the compact `CaseBody` JSONs and M-2 matrix digest:
//!    ```sh
//!    BOARDSTUDIO_MECH_BENCH_DIR=/tmp/bs-bench cargo test -p boardstudio-body-preview \
//!      --test parity_and_perf regenerate_fixtures_from_bench_inputs -- --ignored --nocapture
//!    ```

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use boardstudio_body_preview::{PreviewMesh, PreviewOptions, mesh_body};
use boardstudio_contracts::{BodyOp, CaseBody, ExactRing, RingSegment, Vec2, Vec3};
use serde::{Deserialize, Serialize};

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
}

fn load_bodies(name: &str) -> Vec<CaseBody> {
    let path = fixtures_dir().join(format!("{name}.json"));
    let bytes = std::fs::read(&path)
        .unwrap_or_else(|e| panic!("failed to read fixture {}: {e}", path.display()));
    serde_json::from_slice(&bytes)
        .unwrap_or_else(|e| panic!("failed to parse fixture {}: {e}", path.display()))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct MatrixDigestDoc {
    entries: BTreeMap<String, Vec<BodyDigest>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct BodyDigest {
    id: String,
    role: String,
    ops: Vec<OpDigest>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct OpDigest {
    kind: String,
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    z_span_um: Option<[i64; 2]>,
    ring_hash: String,
}

#[inline]
fn fnv1a_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

#[inline]
fn hash_f64_um(hash: u64, v: f64) -> u64 {
    let q = (v * 1_000_000.0).round() as i64;
    fnv1a_update(hash, &q.to_le_bytes())
}

fn hash_vec2(hash: u64, p: Vec2) -> u64 {
    let h = hash_f64_um(hash, p.x);
    hash_f64_um(h, p.y)
}

fn hash_vec3(hash: u64, p: Vec3) -> u64 {
    let h = hash_f64_um(hash, p.x);
    let h = hash_f64_um(h, p.y);
    hash_f64_um(h, p.z)
}

fn hash_ring(mut hash: u64, ring: &ExactRing) -> u64 {
    hash = hash_vec2(hash, ring.start);
    hash = fnv1a_update(hash, &(ring.segments.len() as u64).to_le_bytes());
    for seg in &ring.segments {
        match *seg {
            RingSegment::Line { end } => {
                hash = fnv1a_update(hash, b"L");
                hash = hash_vec2(hash, end);
            }
            RingSegment::Arc { end, center, ccw } => {
                hash = fnv1a_update(hash, b"A");
                hash = hash_vec2(hash, end);
                hash = hash_vec2(hash, center);
                hash = fnv1a_update(hash, &[u8::from(ccw)]);
            }
        }
    }
    hash
}

fn op_kind_name(op: &BodyOp) -> &'static str {
    match op {
        BodyOp::Extrude { .. } => "extrude",
        BodyOp::UnionPrism { .. } => "union-prism",
        BodyOp::SubtractPrism { .. } => "subtract-prism",
        BodyOp::UnionCylinder { .. } => "union-cylinder",
        BodyOp::SubtractCylinder { .. } => "subtract-cylinder",
        BodyOp::SubtractCone { .. } => "subtract-cone",
        BodyOp::StepRabbet { .. } => "step-rabbet",
        BodyOp::ClipPlane { .. } => "clip-plane",
        BodyOp::CrossBore { .. } => "cross-bore",
        BodyOp::PerimeterChamfer { .. } => "perimeter-chamfer",
        BodyOp::SubtractSlopedPocket { .. } => "subtract-sloped-pocket",
    }
}

fn digest_op(op: &BodyOp) -> OpDigest {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    let z_span_um = match op {
        BodyOp::Extrude {
            outer,
            holes,
            z_min,
            z_max,
            ..
        } => {
            h = hash_ring(h, outer);
            h = fnv1a_update(h, &(holes.len() as u64).to_le_bytes());
            for hole in holes {
                h = hash_ring(h, hole);
            }
            Some([
                (*z_min * 1_000.0).round() as i64,
                (*z_max * 1_000.0).round() as i64,
            ])
        }
        BodyOp::UnionPrism {
            ring,
            z_min,
            z_max,
            allow_exterior,
            ..
        } => {
            h = hash_ring(h, ring);
            h = fnv1a_update(h, &[u8::from(*allow_exterior)]);
            Some([
                (*z_min * 1_000.0).round() as i64,
                (*z_max * 1_000.0).round() as i64,
            ])
        }
        BodyOp::SubtractPrism {
            ring, z_min, z_max, ..
        } => {
            h = hash_ring(h, ring);
            Some([
                (*z_min * 1_000.0).round() as i64,
                (*z_max * 1_000.0).round() as i64,
            ])
        }
        BodyOp::UnionCylinder {
            at,
            radius,
            z_min,
            z_max,
            ..
        }
        | BodyOp::SubtractCylinder {
            at,
            radius,
            z_min,
            z_max,
            ..
        } => {
            h = hash_vec2(h, *at);
            h = hash_f64_um(h, *radius);
            Some([
                (*z_min * 1_000.0).round() as i64,
                (*z_max * 1_000.0).round() as i64,
            ])
        }
        BodyOp::SubtractCone {
            at,
            r_bottom,
            r_top,
            z_min,
            z_max,
            ..
        } => {
            h = hash_vec2(h, *at);
            h = hash_f64_um(h, *r_bottom);
            h = hash_f64_um(h, *r_top);
            Some([
                (*z_min * 1_000.0).round() as i64,
                (*z_max * 1_000.0).round() as i64,
            ])
        }
        BodyOp::StepRabbet {
            ring,
            z_min,
            z_max,
            inset,
            ..
        } => {
            h = hash_ring(h, ring);
            h = hash_f64_um(h, *inset);
            Some([
                (*z_min * 1_000.0).round() as i64,
                (*z_max * 1_000.0).round() as i64,
            ])
        }
        BodyOp::ClipPlane { origin, normal, .. } => {
            h = hash_vec3(h, *origin);
            h = hash_vec3(h, *normal);
            None
        }
        BodyOp::CrossBore {
            origin,
            axis,
            radius,
            depth,
            ..
        } => {
            h = hash_vec3(h, *origin);
            h = hash_vec3(h, *axis);
            h = hash_f64_um(h, *radius);
            h = hash_f64_um(h, *depth);
            None
        }
        BodyOp::PerimeterChamfer { size, top, .. } => {
            h = hash_f64_um(h, *size);
            h = fnv1a_update(h, &[u8::from(*top)]);
            None
        }
        BodyOp::SubtractSlopedPocket {
            ring,
            z_max,
            floor_origin,
            floor_normal,
            ..
        } => {
            h = hash_ring(h, ring);
            h = hash_vec3(h, *floor_origin);
            h = hash_vec3(h, *floor_normal);
            Some([0, (*z_max * 1_000.0).round() as i64])
        }
    };
    OpDigest {
        kind: op_kind_name(op).to_string(),
        id: op.id().to_string(),
        z_span_um,
        ring_hash: format!("{h:016x}"),
    }
}

fn digest_bodies(bodies: &[CaseBody]) -> Vec<BodyDigest> {
    bodies
        .iter()
        .map(|b| BodyDigest {
            id: b.id.clone(),
            role: format!("{:?}", b.role),
            ops: b.ops.iter().map(digest_op).collect(),
        })
        .collect()
}

fn collect_ring_points(ring: &ExactRing, out: &mut Vec<Vec2>) {
    let mut cur = ring.start;
    out.push(cur);
    for seg in &ring.segments {
        match *seg {
            RingSegment::Line { end } => {
                out.push(end);
                cur = end;
            }
            RingSegment::Arc { end, center, ccw } => {
                let r = (cur.x - center.x).hypot(cur.y - center.y);
                let a0 = (cur.y - center.y).atan2(cur.x - center.x);
                let a1 = (end.y - center.y).atan2(end.x - center.x);
                let sweep = if ccw {
                    let mut d = a1 - a0;
                    if d <= 0.0 {
                        d += std::f64::consts::TAU;
                    }
                    d
                } else {
                    let mut d = a1 - a0;
                    if d >= 0.0 {
                        d -= std::f64::consts::TAU;
                    }
                    d
                };
                for step in 1..=16 {
                    let a = a0 + sweep * (step as f64 / 16.0);
                    out.push(Vec2 {
                        x: center.x + r * a.cos(),
                        y: center.y + r * a.sin(),
                    });
                }
                cur = end;
            }
        }
    }
}

fn posed_op_extents(body: &CaseBody) -> ([f64; 3], [f64; 3]) {
    let clips: Vec<(Vec3, Vec3)> = body
        .ops
        .iter()
        .filter_map(|op| match op {
            BodyOp::ClipPlane { origin, normal, .. } => {
                let len = (normal.x * normal.x + normal.y * normal.y + normal.z * normal.z).sqrt();
                (len > 1e-12).then_some((
                    *origin,
                    Vec3 {
                        x: normal.x / len,
                        y: normal.y / len,
                        z: normal.z / len,
                    },
                ))
            }
            _ => None,
        })
        .collect();

    let mut w_lo = [f64::INFINITY; 3];
    let mut w_hi = [f64::NEG_INFINITY; 3];
    let mut record_pt = |p: Vec3| {
        let wp = body.pose.transform_point(p);
        w_lo[0] = w_lo[0].min(wp.x);
        w_lo[1] = w_lo[1].min(wp.y);
        w_lo[2] = w_lo[2].min(wp.z);
        w_hi[0] = w_hi[0].max(wp.x);
        w_hi[1] = w_hi[1].max(wp.y);
        w_hi[2] = w_hi[2].max(wp.z);
    };

    for op in &body.ops {
        let (pts, z_min, z_max) = match op {
            BodyOp::Extrude {
                outer,
                z_min,
                z_max,
                ..
            } => {
                let mut pts = Vec::new();
                collect_ring_points(outer, &mut pts);
                (pts, *z_min, *z_max)
            }
            // `allow_exterior == false` only keeps the ring inside the stock
            // footprint in XY; the prism may still reach past the stock in Z
            // (e.g. closure bosses hanging below a top case).
            BodyOp::UnionPrism {
                ring, z_min, z_max, ..
            } => {
                let mut pts = Vec::new();
                collect_ring_points(ring, &mut pts);
                (pts, *z_min, *z_max)
            }
            BodyOp::UnionCylinder {
                at,
                radius,
                z_min,
                z_max,
                ..
            } => {
                let mut pts = Vec::with_capacity(16);
                for k in 0..16 {
                    let a = std::f64::consts::TAU * (k as f64) / 16.0;
                    pts.push(Vec2 {
                        x: at.x + radius * a.cos(),
                        y: at.y + radius * a.sin(),
                    });
                }
                (pts, *z_min, *z_max)
            }
            _ => continue,
        };

        for p2 in pts {
            let mut seg_a = Vec3 {
                x: p2.x,
                y: p2.y,
                z: z_min,
            };
            let mut seg_b = Vec3 {
                x: p2.x,
                y: p2.y,
                z: z_max,
            };
            let mut kept = true;
            for &(co, cn) in &clips {
                let da =
                    (seg_a.x - co.x) * cn.x + (seg_a.y - co.y) * cn.y + (seg_a.z - co.z) * cn.z;
                let db =
                    (seg_b.x - co.x) * cn.x + (seg_b.y - co.y) * cn.y + (seg_b.z - co.z) * cn.z;
                if da > 1e-6 && db > 1e-6 {
                    kept = false;
                    break;
                }
                if da > 1e-6 && db <= 1e-6 {
                    let t = da / (da - db);
                    seg_a = Vec3 {
                        x: seg_a.x + (seg_b.x - seg_a.x) * t,
                        y: seg_a.y + (seg_b.y - seg_a.y) * t,
                        z: seg_a.z + (seg_b.z - seg_a.z) * t,
                    };
                } else if db > 1e-6 && da <= 1e-6 {
                    let t = da / (da - db);
                    seg_b = Vec3 {
                        x: seg_a.x + (seg_b.x - seg_a.x) * t,
                        y: seg_a.y + (seg_b.y - seg_a.y) * t,
                        z: seg_a.z + (seg_b.z - seg_a.z) * t,
                    };
                }
            }
            if kept {
                record_pt(seg_a);
                record_pt(seg_b);
            }
        }
    }
    (w_lo, w_hi)
}

fn assert_triangle_mesh_closed_and_positive_volume(body_id: &str, mesh: &PreviewMesh) -> f64 {
    assert!(
        !mesh.positions.is_empty() && mesh.positions.len().is_multiple_of(9),
        "body {body_id}: invalid position buffer len {}",
        mesh.positions.len()
    );
    assert_eq!(mesh.normals.len(), mesh.positions.len());
    assert!(
        mesh.positions.iter().all(|v| v.is_finite()) && mesh.normals.iter().all(|v| v.is_finite()),
        "body {body_id}: non-finite vertex/normal"
    );

    const TOL: f64 = 1e-3;
    let tol2 = TOL * TOL;
    let mut verts: Vec<[f64; 3]> = Vec::new();
    let mut grid: BTreeMap<(i64, i64, i64), Vec<usize>> = BTreeMap::new();
    let cell = 2.0 * TOL;
    let mut intern = |p: [f64; 3]| -> usize {
        let kx = (p[0] / cell).floor() as i64;
        let ky = (p[1] / cell).floor() as i64;
        let kz = (p[2] / cell).floor() as i64;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(bucket) = grid.get(&(kx + dx, ky + dy, kz + dz)) {
                        for &idx in bucket {
                            let q = verts[idx];
                            let d2 = (p[0] - q[0]).powi(2)
                                + (p[1] - q[1]).powi(2)
                                + (p[2] - q[2]).powi(2);
                            if d2 <= tol2 {
                                return idx;
                            }
                        }
                    }
                }
            }
        }
        let idx = verts.len();
        verts.push(p);
        grid.entry((kx, ky, kz)).or_default().push(idx);
        idx
    };

    let mut tris = Vec::with_capacity(mesh.positions.len() / 9);
    let mut volume = 0.0_f64;
    for chunk in mesh.positions.as_chunks::<9>().0 {
        let a = [
            f64::from(chunk[0]),
            f64::from(chunk[1]),
            f64::from(chunk[2]),
        ];
        let b = [
            f64::from(chunk[3]),
            f64::from(chunk[4]),
            f64::from(chunk[5]),
        ];
        let c = [
            f64::from(chunk[6]),
            f64::from(chunk[7]),
            f64::from(chunk[8]),
        ];
        let cx = b[1] * c[2] - b[2] * c[1];
        let cy = b[2] * c[0] - b[0] * c[2];
        let cz = b[0] * c[1] - b[1] * c[0];
        volume += a[0] * cx + a[1] * cy + a[2] * cz;
        let ia = intern(a);
        let ib = intern(b);
        let ic = intern(c);
        if ia != ib && ib != ic && ic != ia {
            tris.push([ia, ib, ic]);
        }
    }
    volume /= 6.0;
    assert!(
        volume > 0.0,
        "body {body_id}: non-positive signed volume {volume}"
    );

    // Allow T-junction splits along triangle edges.
    let mut net: BTreeMap<(usize, usize), i32> = BTreeMap::new();
    for [ia, ib, ic] in tris {
        for (u, v) in [(ia, ib), (ib, ic), (ic, ia)] {
            let a = verts[u];
            let b = verts[v];
            let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let len2 = ab[0] * ab[0] + ab[1] * ab[1] + ab[2] * ab[2];
            let min_x = a[0].min(b[0]) - TOL;
            let max_x = a[0].max(b[0]) + TOL;
            let min_y = a[1].min(b[1]) - TOL;
            let max_y = a[1].max(b[1]) + TOL;
            let min_z = a[2].min(b[2]) - TOL;
            let max_z = a[2].max(b[2]) + TOL;
            let mut splits = Vec::new();
            for (k, &p) in verts.iter().enumerate() {
                if k == u || k == v {
                    continue;
                }
                if p[0] < min_x
                    || p[0] > max_x
                    || p[1] < min_y
                    || p[1] > max_y
                    || p[2] < min_z
                    || p[2] > max_z
                {
                    continue;
                }
                let ap = [p[0] - a[0], p[1] - a[1], p[2] - a[2]];
                let t = (ap[0] * ab[0] + ap[1] * ab[1] + ap[2] * ab[2]) / len2;
                if t <= 0.0 || t >= 1.0 {
                    continue;
                }
                let perp2 = (p[0] - (a[0] + t * ab[0])).powi(2)
                    + (p[1] - (a[1] + t * ab[1])).powi(2)
                    + (p[2] - (a[2] + t * ab[2])).powi(2);
                let ap2 = ap[0] * ap[0] + ap[1] * ap[1] + ap[2] * ap[2];
                let bp2 = (p[0] - b[0]).powi(2) + (p[1] - b[1]).powi(2) + (p[2] - b[2]).powi(2);
                if perp2 <= tol2 && ap2 > tol2 && bp2 > tol2 {
                    splits.push((t, k));
                }
            }
            splits.sort_by(|x, y| x.0.total_cmp(&y.0));
            let mut prev = u;
            for (_, mid) in splits {
                if prev != mid {
                    record_edge(&mut net, prev, mid);
                    prev = mid;
                }
            }
            if prev != v {
                record_edge(&mut net, prev, v);
            }
        }
    }
    let unmatched: Vec<_> = net.into_iter().filter(|&(_, c)| c != 0).collect();
    assert!(
        unmatched.is_empty(),
        "body {body_id}: mesh not closed ({} unmatched edges)",
        unmatched.len()
    );
    volume
}

fn record_edge(net: &mut BTreeMap<(usize, usize), i32>, u: usize, v: usize) {
    if u < v {
        *net.entry((u, v)).or_default() += 1;
    } else if v < u {
        *net.entry((v, u)).or_default() -= 1;
    }
}

/// A `PerimeterChamfer` after a `ClipPlane`/`CrossBore` (typing wedge then
/// bottom chamfer) is order-dependent, so `mesh_body` must fall back.
fn chamfer_follows_cut(body: &CaseBody) -> bool {
    let first_cut = body
        .ops
        .iter()
        .position(|op| matches!(op, BodyOp::ClipPlane { .. } | BodyOp::CrossBore { .. }));
    first_cut.is_some_and(|cut| {
        body.ops[cut..]
            .iter()
            .any(|op| matches!(op, BodyOp::PerimeterChamfer { .. }))
    })
}

/// Checks every body and returns how many fell back on an order-dependent
/// chamfer.
fn verify_fixture_parity(fixture_name: &str) -> usize {
    let bodies = load_bodies(fixture_name);
    assert!(!bodies.is_empty(), "{fixture_name} has no bodies");
    let opts = PreviewOptions::default();
    let mut fallbacks = 0;

    for body in &bodies {
        if chamfer_follows_cut(body) {
            let err = mesh_body(body, &opts).expect_err("chamfer after a cut must fall back");
            assert!(
                err.contains("PerimeterChamfer"),
                "{fixture_name} / {}: {err}",
                body.id
            );
            fallbacks += 1;
            continue;
        }
        let mesh = mesh_body(body, &opts)
            .unwrap_or_else(|e| panic!("{fixture_name} / {} failed: {e}", body.id));
        let vol = assert_triangle_mesh_closed_and_positive_volume(&body.id, &mesh);
        assert!(
            !mesh.edge_starts.is_empty() && mesh.edge_starts.len() == mesh.edge_ends.len(),
            "{fixture_name} / {}: missing or mismatched feature edges",
            body.id
        );

        let mut m_lo = [f64::INFINITY; 3];
        let mut m_hi = [f64::NEG_INFINITY; 3];
        for chunk in mesh.positions.as_chunks::<3>().0 {
            m_lo[0] = m_lo[0].min(f64::from(chunk[0]));
            m_lo[1] = m_lo[1].min(f64::from(chunk[1]));
            m_lo[2] = m_lo[2].min(f64::from(chunk[2]));
            m_hi[0] = m_hi[0].max(f64::from(chunk[0]));
            m_hi[1] = m_hi[1].max(f64::from(chunk[1]));
            m_hi[2] = m_hi[2].max(f64::from(chunk[2]));
        }

        let (op_lo, op_hi) = posed_op_extents(body);
        let eps = 0.25;
        for axis in 0..3 {
            assert!(
                (m_lo[axis] - op_lo[axis]).abs() <= eps && (m_hi[axis] - op_hi[axis]).abs() <= eps,
                "{fixture_name} / {} axis {axis} mesh [{:.3}, {:.3}] vs posed op extents [{:.3}, {:.3}]",
                body.id,
                m_lo[axis],
                m_hi[axis],
                op_lo[axis],
                op_hi[axis]
            );
        }
        let max_box_vol = (op_hi[0] - op_lo[0]) * (op_hi[1] - op_lo[1]) * (op_hi[2] - op_lo[2]);
        assert!(
            vol <= max_box_vol + 1.0,
            "{fixture_name} / {}: volume {vol} exceeds outer bounds {max_box_vol}",
            body.id
        );
    }
    fallbacks
}

#[test]
fn fixture_digests_and_matrix_pin() {
    let digest_path = fixtures_dir().join("demo-matrix-digest.json");
    let bytes = std::fs::read(&digest_path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", digest_path.display()));
    let pinned: MatrixDigestDoc = serde_json::from_slice(&bytes)
        .unwrap_or_else(|e| panic!("failed to parse {}: {e}", digest_path.display()));

    let fixture_names = [
        "macro-12",
        "studio-60",
        "split-42",
        "wedged-battery",
        "cross-bored",
        "gasket-magnetic-rails",
    ];
    let mut seen_op_kinds = BTreeSet::new();
    for name in fixture_names {
        let bodies = load_bodies(name);
        assert!(!bodies.is_empty(), "fixture {name} must not be empty");
        for b in &bodies {
            for op in &b.ops {
                seen_op_kinds.insert(op_kind_name(op));
            }
        }
        let actual = digest_bodies(&bodies);
        let key = if ["macro-12", "studio-60", "split-42"].contains(&name) {
            format!("{name}::default")
        } else {
            name.to_string()
        };
        let expected = pinned
            .entries
            .get(&key)
            .unwrap_or_else(|| panic!("missing pinned digest key {key}"));
        assert_eq!(&actual, expected, "M-2 digest mismatch for {key}");
    }

    for demo in ["macro-12", "studio-60", "split-42"] {
        for arch in [
            "default",
            "tray-recessed",
            "gasket-poron",
            "top-mount",
            "sandwich",
        ] {
            let key = format!("{demo}::{arch}");
            assert!(
                pinned.entries.contains_key(&key),
                "missing M-2 matrix cell {key}"
            );
        }
    }
    for demo in ["macro-12", "studio-60"] {
        for arch in ["rigid-shell", "two-piece-lip"] {
            let key = format!("{demo}::{arch}");
            assert!(
                pinned.entries.contains_key(&key),
                "missing M-2 matrix cell {key}"
            );
        }
    }

    for required in [
        "extrude",
        "union-prism",
        "subtract-prism",
        "union-cylinder",
        "subtract-cylinder",
        "subtract-cone",
        "step-rabbet",
        "clip-plane",
        "perimeter-chamfer",
        "subtract-sloped-pocket",
        "cross-bore",
    ] {
        assert!(
            seen_op_kinds.contains(required),
            "missing BodyOp variant '{required}' across committed fixtures (found: {seen_op_kinds:?})"
        );
    }
}

#[test]
fn parity_macro_12() {
    verify_fixture_parity("macro-12");
}

#[test]
fn parity_studio_60() {
    verify_fixture_parity("studio-60");
}

#[test]
fn parity_split_42() {
    verify_fixture_parity("split-42");
}

#[test]
fn parity_wedged_battery() {
    // The wedged bottom case lists its bottom chamfer after the typing-wedge
    // clip; it must take the fallback rather than bevel the unclipped stock.
    assert!(verify_fixture_parity("wedged-battery") >= 1);
}

#[test]
fn parity_cross_bored() {
    verify_fixture_parity("cross-bored");
}

#[test]
fn parity_gasket_magnetic_rails() {
    verify_fixture_parity("gasket-magnetic-rails");
}

fn measure_assembly_median_ms(name: &str) -> f64 {
    let bodies = load_bodies(name);
    let opts = PreviewOptions::default();
    // Warm up once, then take median of 11 runs.
    for body in &bodies {
        mesh_body(body, &opts).unwrap_or_else(|e| panic!("{name}/{}: {e}", body.id));
    }
    let mut times_ms = Vec::with_capacity(11);
    for _ in 0..11 {
        let start = Instant::now();
        for body in &bodies {
            std::hint::black_box(
                mesh_body(body, &opts).unwrap_or_else(|e| panic!("{name}/{}: {e}", body.id)),
            );
        }
        times_ms.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    times_ms.sort_by(f64::total_cmp);
    times_ms[times_ms.len() / 2]
}

#[test]
fn perf_macro_12_and_studio_60_under_5ms() {
    let macro_ms = measure_assembly_median_ms("macro-12");
    let studio_ms = measure_assembly_median_ms("studio-60");
    #[cfg(not(debug_assertions))]
    {
        assert!(macro_ms < 5.0, "macro-12 median {macro_ms:.3} ms >= 5.0 ms");
        assert!(
            studio_ms < 5.0,
            "studio-60 median {studio_ms:.3} ms >= 5.0 ms"
        );
    }
    let _ = (macro_ms, studio_ms);
}

#[test]
fn perf_split_42_under_15ms() {
    let split_ms = measure_assembly_median_ms("split-42");
    #[cfg(not(debug_assertions))]
    {
        assert!(
            split_ms < 15.0,
            "split-42 median {split_ms:.3} ms >= 15.0 ms"
        );
    }
    let _ = split_ms;
}

#[test]
#[ignore = "manual fixture generator; requires BOARDSTUDIO_MECH_BENCH_DIR from export_case_demo_mechanical_bench_inputs"]
fn regenerate_fixtures_from_bench_inputs() {
    use boardstudio_core_mechanical::mechanical::{
        ClosureProposalCache, MechanicalChange, MechanicalEdit, MechanicalTarget,
        change::BatteryChange, edit::apply, resolve_accepted_timed,
    };
    use boardstudio_model::model::{
        AlignmentLipSpec, AttachmentSide, BoardContours, CaseClosureSpec, Contour,
        EnclosureArchitecture, ExteriorProfileSpec, GasketCarrier, GasketCompressionSpec,
        GasketPadSpec, GasketStyle, GasketTuningSpec, MechanicalBottomStyle, PlateMode, ProjectDoc,
        SidePanelSpec, StackLayerKind, StackLayerSpec, TrayProfile, TwoPieceSpec,
    };

    let bench_dir = std::env::var("BOARDSTUDIO_MECH_BENCH_DIR")
        .expect("set BOARDSTUDIO_MECH_BENCH_DIR to the exported demo bench dir");
    let out_dir = fixtures_dir();
    std::fs::create_dir_all(&out_dir).expect("create fixtures dir");

    let read_demo = |name: &str| -> (ProjectDoc, Vec<Contour>) {
        let path = Path::new(&bench_dir).join(format!("{name}.json"));
        let val: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).expect("read bench json"))
                .expect("parse bench json");
        (
            serde_json::from_value(val["document"].clone()).expect("doc"),
            serde_json::from_value(val["contours"].clone()).expect("contours"),
        )
    };

    let compile_bodies = |doc: &ProjectDoc, contours: &[Contour]| -> Vec<CaseBody> {
        let mut proposals = ClosureProposalCache::default();
        let origin = Instant::now();
        let now = || origin.elapsed().as_secs_f64() * 1000.0;
        let (assembly, _prepared, _) =
            resolve_accepted_timed(doc, contours, None, &mut proposals, now);
        assert!(
            !assembly.generation_blocked,
            "generation blocked: {:?}",
            assembly.diagnostics
        );
        assembly
            .case
            .bodies
            .into_iter()
            .map(|ir| ir.body)
            .filter(|b| !b.ops.is_empty())
            .collect()
    };

    let write_fixture = |name: &str, bodies: &[CaseBody]| {
        let path = out_dir.join(format!("{name}.json"));
        let data = serde_json::to_vec(bodies).expect("serialize bodies");
        std::fs::write(&path, data).expect("write fixture");
        eprintln!(
            "wrote {} ({} bodies, {} bytes)",
            path.display(),
            bodies.len(),
            std::fs::metadata(&path).unwrap().len()
        );
    };

    let mut matrix_entries: BTreeMap<String, Vec<BodyDigest>> = BTreeMap::new();

    // 1. Default demo boards + architecture matrix (M-2).
    let two_piece = |lip: Option<AlignmentLipSpec>| TwoPieceSpec {
        bezel_top_height: 6.0,
        bezel_margin: 1.0,
        bezel_overhang: 0.5,
        parting_seam_z: None,
        lip,
        blocker: None,
    };
    let lip = AlignmentLipSpec {
        width: 0.8,
        height: 1.0,
        radial_clearance: 0.15,
        vertical_clearance: 0.2,
    };
    let sandwich_layers = vec![
        StackLayerSpec {
            id: "base".into(),
            name: "Base".into(),
            kind: StackLayerKind::ClosedPlate,
            thickness: 3.0,
            inset: None,
        },
        StackLayerSpec {
            id: "mid".into(),
            name: "Mid".into(),
            kind: StackLayerKind::OpenMidFrame,
            thickness: 8.1,
            inset: Some(2.0),
        },
        StackLayerSpec {
            id: "plate".into(),
            name: "Plate".into(),
            kind: StackLayerKind::SwitchPlate,
            thickness: 1.5,
            inset: None,
        },
        StackLayerSpec {
            id: "bezel".into(),
            name: "Bezel".into(),
            kind: StackLayerKind::OpenMidFrame,
            thickness: 3.0,
            inset: Some(2.0),
        },
    ];

    for demo in ["macro-12", "studio-60", "split-42"] {
        let (base_doc, contours) = read_demo(demo);
        let default_bodies = compile_bodies(&base_doc, &contours);
        write_fixture(demo, &default_bodies);
        matrix_entries.insert(format!("{demo}::default"), digest_bodies(&default_bodies));

        let archs: [(&str, EnclosureArchitecture); 6] = [
            (
                "tray-recessed",
                EnclosureArchitecture::Tray {
                    profile: TrayProfile::Recessed,
                    rim_height_mm: None,
                },
            ),
            (
                "rigid-shell",
                EnclosureArchitecture::Rigid {
                    integrated_plate_frame: false,
                    bottom_style: MechanicalBottomStyle::Shell,
                    middle_frame: false,
                },
            ),
            (
                "gasket-poron",
                EnclosureArchitecture::Gasket {
                    style: GasketStyle::PoronStrip,
                    carrier: GasketCarrier::Plate,
                    plate_mode: PlateMode::Plated,
                    compression: GasketCompressionSpec::poron_default(),
                    closure: CaseClosureSpec::default_screws(),
                    tuning: GasketTuningSpec::default(),
                    pad: GasketPadSpec::default(),
                    two_piece: None,
                },
            ),
            (
                "two-piece-lip",
                EnclosureArchitecture::TwoPiece {
                    spec: two_piece(Some(lip.clone())),
                },
            ),
            (
                "top-mount",
                EnclosureArchitecture::TopMount {
                    two_piece: two_piece(None),
                },
            ),
            (
                "sandwich",
                EnclosureArchitecture::Sandwich {
                    layers: sandwich_layers.clone(),
                },
            ),
        ];
        for (arch_name, arch) in archs {
            let mut doc = base_doc.clone();
            let target = MechanicalTarget::Board {
                board_id: doc.boards[0].id.clone(),
            };
            let bc = [BoardContours {
                board_id: doc.boards[0].id.clone(),
                contours: contours.clone(),
            }];
            if apply(
                &mut doc,
                &bc,
                &MechanicalEdit {
                    target,
                    change: MechanicalChange::SetArchitecture(arch),
                    mounting_hole: None,
                },
            )
            .is_ok()
            {
                let mut proposals = ClosureProposalCache::default();
                let origin = Instant::now();
                let now = || origin.elapsed().as_secs_f64() * 1000.0;
                let (assembly, _, _) =
                    resolve_accepted_timed(&doc, &contours, None, &mut proposals, now);
                if !assembly.generation_blocked {
                    let bodies: Vec<CaseBody> = assembly
                        .case
                        .bodies
                        .into_iter()
                        .map(|ir| ir.body)
                        .filter(|b| !b.ops.is_empty())
                        .collect();
                    matrix_entries.insert(format!("{demo}::{arch_name}"), digest_bodies(&bodies));
                }
            }
        }
    }

    // 2. Wedged-battery case (SubtractSlopedPocket + wedge ClipPlane + PerimeterChamfer).
    {
        let (mut doc, contours) = read_demo("studio-60");
        let target = MechanicalTarget::Board {
            board_id: doc.boards[0].id.clone(),
        };
        let bc = [BoardContours {
            board_id: doc.boards[0].id.clone(),
            contours: contours.clone(),
        }];
        apply(
            &mut doc,
            &bc,
            &MechanicalEdit {
                target: target.clone(),
                change: MechanicalChange::SetExteriorProfile(ExteriorProfileSpec {
                    typing_angle_deg: 7.0,
                    top_chamfer_mm: 0.6,
                    bottom_chamfer_mm: 0.6,
                    ..ExteriorProfileSpec::default()
                }),
                mounting_hole: None,
            },
        )
        .expect("set exterior profile");
        apply(
            &mut doc,
            &bc,
            &MechanicalEdit {
                target: target.clone(),
                change: MechanicalChange::Battery(BatteryChange::SetEnabled(true)),
                mounting_hole: None,
            },
        )
        .expect("enable battery");
        apply(
            &mut doc,
            &bc,
            &MechanicalEdit {
                target,
                change: MechanicalChange::Battery(BatteryChange::SetFollowUnderside(true)),
                mounting_hole: None,
            },
        )
        .expect("follow underside");
        let bodies = compile_bodies(&doc, &contours);
        assert!(
            bodies.iter().any(|b| b
                .ops
                .iter()
                .any(|op| matches!(op, BodyOp::SubtractSlopedPocket { .. }))),
            "wedged-battery fixture must contain SubtractSlopedPocket"
        );
        assert!(
            bodies.iter().any(|b| b
                .ops
                .iter()
                .any(|op| matches!(op, BodyOp::ClipPlane { .. }))),
            "wedged-battery fixture must contain ClipPlane"
        );
        assert!(
            bodies.iter().any(|b| b
                .ops
                .iter()
                .any(|op| matches!(op, BodyOp::PerimeterChamfer { .. }))),
            "wedged-battery fixture must contain PerimeterChamfer"
        );
        write_fixture("wedged-battery", &bodies);
        matrix_entries.insert("wedged-battery".into(), digest_bodies(&bodies));
    }

    // 3. Cross-bored case (CrossBore).
    {
        let (mut doc, contours) = read_demo("macro-12");
        let cfg = doc.mechanical.as_mut().unwrap();
        cfg.architecture = EnclosureArchitecture::Rigid {
            integrated_plate_frame: false,
            bottom_style: MechanicalBottomStyle::Shell,
            middle_frame: false,
        };
        cfg.wall_thickness = 3.0;
        cfg.attachments.side_panels = vec![SidePanelSpec {
            id: "sp-left".into(),
            name: "Left Panel".into(),
            side: AttachmentSide::Left,
            thickness: 1.5,
            inset: 1.0,
        }];
        let bodies = compile_bodies(&doc, &contours);
        assert!(
            bodies.iter().any(|b| b
                .ops
                .iter()
                .any(|op| matches!(op, BodyOp::CrossBore { .. }))),
            "cross-bored fixture must contain CrossBore"
        );
        write_fixture("cross-bored", &bodies);
        matrix_entries.insert("cross-bored".into(), digest_bodies(&bodies));
    }

    // 4. Gasket + magnetic rails case.
    {
        let (mut doc, contours) = read_demo("studio-60");
        let cfg = doc.mechanical.as_mut().unwrap();
        cfg.architecture = EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: GasketCompressionSpec::poron_default(),
            closure: CaseClosureSpec::default_magnetic_rails(),
            tuning: GasketTuningSpec::default(),
            pad: GasketPadSpec::default(),
            two_piece: None,
        };
        let bodies = compile_bodies(&doc, &contours);
        assert!(
            bodies.iter().any(|b| b
                .ops
                .iter()
                .any(|op| matches!(op, BodyOp::StepRabbet { .. }))),
            "gasket-magnetic-rails fixture must contain StepRabbet"
        );
        write_fixture("gasket-magnetic-rails", &bodies);
        matrix_entries.insert("gasket-magnetic-rails".into(), digest_bodies(&bodies));
    }

    let digest_doc = MatrixDigestDoc {
        entries: matrix_entries,
    };
    let digest_path = out_dir.join("demo-matrix-digest.json");
    std::fs::write(
        &digest_path,
        serde_json::to_vec_pretty(&digest_doc).expect("serialize digest"),
    )
    .expect("write digest");
    eprintln!(
        "wrote {} ({} matrix entries)",
        digest_path.display(),
        digest_doc.entries.len()
    );
}
