//! Parity, M-2 structural digest, and release-mode speed tests for `boardstudio-body-preview`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use boardstudio_body_preview::{PreviewMesh, PreviewOptions, mesh_body};
use boardstudio_contracts::{BodyOp, CaseBody, ExactRing, RingSegment, Vec2, Vec3};
use serde::Deserialize;

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
}

fn load_bodies(name: &str) -> Vec<CaseBody> {
    let p = fixtures_dir().join(format!("{name}.json"));
    serde_json::from_slice(
        &std::fs::read(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display())),
    )
    .unwrap_or_else(|e| panic!("parse {}: {e}", p.display()))
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
struct MatrixDigestDoc {
    entries: BTreeMap<String, Vec<BodyDigest>>,
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
struct BodyDigest {
    id: String,
    role: String,
    ops: usize,
    digest: String,
}

fn fnv64(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn fnv128(mut h: u128, bytes: &[u8]) -> u128 {
    for &b in bytes {
        h = (h ^ u128::from(b)).wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
    }
    h
}

fn hash_um(h: u64, v: f64) -> u64 {
    fnv64(h, &((v * 1_000_000.0).round() as i64).to_le_bytes())
}
fn hash_v2(h: u64, p: Vec2) -> u64 {
    hash_um(hash_um(h, p.x), p.y)
}
fn hash_v3(h: u64, p: Vec3) -> u64 {
    hash_um(hash_um(hash_um(h, p.x), p.y), p.z)
}

fn hash_ring(mut h: u64, ring: &ExactRing) -> u64 {
    h = fnv64(
        hash_v2(h, ring.start),
        &(ring.segments.len() as u64).to_le_bytes(),
    );
    for seg in &ring.segments {
        h = match *seg {
            RingSegment::Line { end } => hash_v2(fnv64(h, b"L"), end),
            RingSegment::Arc { end, center, ccw } => fnv64(
                hash_v2(hash_v2(fnv64(h, b"A"), end), center),
                &[u8::from(ccw)],
            ),
        };
    }
    h
}

fn op_kind(op: &BodyOp) -> &'static str {
    use BodyOp::*;
    match op {
        Extrude { .. } => "extrude",
        UnionPrism { .. } => "union-prism",
        SubtractPrism { .. } => "subtract-prism",
        UnionCylinder { .. } => "union-cylinder",
        SubtractCylinder { .. } => "subtract-cylinder",
        SubtractCone { .. } => "subtract-cone",
        StepRabbet { .. } => "step-rabbet",
        ClipPlane { .. } => "clip-plane",
        CrossBore { .. } => "cross-bore",
        PerimeterChamfer { .. } => "perimeter-chamfer",
        SubtractSlopedPocket { .. } => "subtract-sloped-pocket",
    }
}

fn digest_body(body: &CaseBody) -> BodyDigest {
    use BodyOp::*;
    let role = format!("{:?}", body.role);
    let mut d = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d_u128;
    d = fnv128(
        fnv128(fnv128(d, body.id.as_bytes()), &[0xff]),
        role.as_bytes(),
    );
    d = fnv128(fnv128(d, &[0xff]), &(body.ops.len() as u64).to_le_bytes());
    let sp = |a: f64, b: f64| Some([(a * 1_000.0).round() as i64, (b * 1_000.0).round() as i64]);
    for op in &body.ops {
        let mut h = 0xcbf2_9ce4_8422_2325_u64;
        let z_span = match op {
            Extrude {
                outer,
                holes,
                z_min,
                z_max,
                ..
            } => {
                h = fnv64(hash_ring(h, outer), &(holes.len() as u64).to_le_bytes());
                for hole in holes {
                    h = hash_ring(h, hole);
                }
                sp(*z_min, *z_max)
            }
            UnionPrism {
                ring,
                z_min,
                z_max,
                allow_exterior,
                ..
            } => {
                h = fnv64(hash_ring(h, ring), &[u8::from(*allow_exterior)]);
                sp(*z_min, *z_max)
            }
            SubtractPrism {
                ring, z_min, z_max, ..
            } => {
                h = hash_ring(h, ring);
                sp(*z_min, *z_max)
            }
            UnionCylinder {
                at,
                radius,
                z_min,
                z_max,
                ..
            }
            | SubtractCylinder {
                at,
                radius,
                z_min,
                z_max,
                ..
            } => {
                h = hash_um(hash_v2(h, *at), *radius);
                sp(*z_min, *z_max)
            }
            SubtractCone {
                at,
                r_bottom,
                r_top,
                z_min,
                z_max,
                ..
            } => {
                h = hash_um(hash_um(hash_v2(h, *at), *r_bottom), *r_top);
                sp(*z_min, *z_max)
            }
            StepRabbet {
                ring,
                z_min,
                z_max,
                inset,
                ..
            } => {
                h = hash_um(hash_ring(h, ring), *inset);
                sp(*z_min, *z_max)
            }
            ClipPlane { origin, normal, .. } => {
                h = hash_v3(hash_v3(h, *origin), *normal);
                None
            }
            CrossBore {
                origin,
                axis,
                radius,
                depth,
                ..
            } => {
                h = hash_um(
                    hash_um(hash_v3(hash_v3(h, *origin), *axis), *radius),
                    *depth,
                );
                None
            }
            PerimeterChamfer { size, top, .. } => {
                h = fnv64(hash_um(h, *size), &[u8::from(*top)]);
                None
            }
            SubtractSlopedPocket {
                ring,
                z_max,
                floor_origin,
                floor_normal,
                ..
            } => {
                h = hash_v3(hash_v3(hash_ring(h, ring), *floor_origin), *floor_normal);
                sp(0.0, *z_max)
            }
        };
        d = fnv128(
            fnv128(
                fnv128(fnv128(d, op_kind(op).as_bytes()), &[0xff]),
                op.id().as_bytes(),
            ),
            &[0xff],
        );
        d = match z_span {
            None => fnv128(d, &[0x00]),
            Some([lo, hi]) => fnv128(
                fnv128(fnv128(d, &[0x01]), &lo.to_le_bytes()),
                &hi.to_le_bytes(),
            ),
        };
        d = fnv128(d, format!("{h:016x}").as_bytes());
    }
    BodyDigest {
        id: body.id.clone(),
        role,
        ops: body.ops.len(),
        digest: format!("{d:032x}"),
    }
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
                let (r, a0, a1) = (
                    (cur.x - center.x).hypot(cur.y - center.y),
                    (cur.y - center.y).atan2(cur.x - center.x),
                    (end.y - center.y).atan2(end.x - center.x),
                );
                let mut sw = a1 - a0;
                while ccw && sw <= 0.0 {
                    sw += std::f64::consts::TAU;
                }
                while !ccw && sw >= 0.0 {
                    sw -= std::f64::consts::TAU;
                }
                for s in 1..=16 {
                    let a = a0 + sw * (s as f64 / 16.0);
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
    use BodyOp::*;
    let clips: Vec<(Vec3, Vec3)> = body
        .ops
        .iter()
        .filter_map(|op| match op {
            ClipPlane { origin, normal, .. } => {
                let l = (normal.x * normal.x + normal.y * normal.y + normal.z * normal.z).sqrt();
                (l > 1e-12).then_some((
                    *origin,
                    Vec3 {
                        x: normal.x / l,
                        y: normal.y / l,
                        z: normal.z / l,
                    },
                ))
            }
            _ => None,
        })
        .collect();
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for op in &body.ops {
        let mut pts = Vec::new();
        let (z0, z1) = match op {
            Extrude {
                outer,
                z_min,
                z_max,
                ..
            } => {
                collect_ring_points(outer, &mut pts);
                (*z_min, *z_max)
            }
            UnionPrism {
                ring, z_min, z_max, ..
            } => {
                collect_ring_points(ring, &mut pts);
                (*z_min, *z_max)
            }
            UnionCylinder {
                at,
                radius,
                z_min,
                z_max,
                ..
            } => {
                for k in 0..16 {
                    let a = std::f64::consts::TAU * (k as f64) / 16.0;
                    pts.push(Vec2 {
                        x: at.x + radius * a.cos(),
                        y: at.y + radius * a.sin(),
                    });
                }
                (*z_min, *z_max)
            }
            _ => continue,
        };
        for p2 in pts {
            let (mut a, mut b, mut kept) = (
                Vec3 {
                    x: p2.x,
                    y: p2.y,
                    z: z0,
                },
                Vec3 {
                    x: p2.x,
                    y: p2.y,
                    z: z1,
                },
                true,
            );
            for &(co, cn) in &clips {
                let (da, db) = (
                    (a.x - co.x) * cn.x + (a.y - co.y) * cn.y + (a.z - co.z) * cn.z,
                    (b.x - co.x) * cn.x + (b.y - co.y) * cn.y + (b.z - co.z) * cn.z,
                );
                if da > 1e-6 && db > 1e-6 {
                    kept = false;
                    break;
                }
                let lerp = |t: f64| Vec3 {
                    x: a.x + (b.x - a.x) * t,
                    y: a.y + (b.y - a.y) * t,
                    z: a.z + (b.z - a.z) * t,
                };
                if da > 1e-6 && db <= 1e-6 {
                    a = lerp(da / (da - db));
                } else if db > 1e-6 && da <= 1e-6 {
                    b = lerp(da / (da - db));
                }
            }
            if kept {
                for p in [body.pose.transform_point(a), body.pose.transform_point(b)] {
                    for (i, c) in [p.x, p.y, p.z].into_iter().enumerate() {
                        (lo[i], hi[i]) = (lo[i].min(c), hi[i].max(c));
                    }
                }
            }
        }
    }
    (lo, hi)
}

fn assert_triangle_mesh_closed_and_positive_volume(body_id: &str, mesh: &PreviewMesh) -> f64 {
    assert!(
        !mesh.positions.is_empty()
            && mesh.positions.len().is_multiple_of(9)
            && mesh.normals.len() == mesh.positions.len(),
        "body {body_id}"
    );
    assert!(
        mesh.positions
            .iter()
            .chain(&mesh.normals)
            .all(|v| v.is_finite())
    );
    const TOL: f64 = 1e-3;
    let (tol2, cell) = (TOL * TOL, 2.0 * TOL);
    let mut verts: Vec<[f64; 3]> = Vec::new();
    let mut grid: BTreeMap<(i64, i64, i64), Vec<usize>> = BTreeMap::new();
    let mut intern = |p: [f64; 3]| -> usize {
        let [kx, ky, kz] = p.map(|c| (c / cell).floor() as i64);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    for &idx in grid.get(&(kx + dx, ky + dy, kz + dz)).into_iter().flatten() {
                        let q = verts[idx];
                        if (p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)
                            <= tol2
                        {
                            return idx;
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
    let (mut tris, mut volume) = (Vec::with_capacity(mesh.positions.len() / 9), 0.0_f64);
    for ch in mesh.positions.as_chunks::<9>().0 {
        let [a, b, c] = [[0, 1, 2], [3, 4, 5], [6, 7, 8]].map(|k| k.map(|i| f64::from(ch[i])));
        volume += a[0] * (b[1] * c[2] - b[2] * c[1])
            + a[1] * (b[2] * c[0] - b[0] * c[2])
            + a[2] * (b[0] * c[1] - b[1] * c[0]);
        let (ia, ib, ic) = (intern(a), intern(b), intern(c));
        if ia != ib && ib != ic && ic != ia {
            tris.push([ia, ib, ic]);
        }
    }
    volume /= 6.0;
    assert!(volume > 0.0, "body {body_id}: non-positive volume {volume}");
    let mut net: BTreeMap<(usize, usize), i32> = BTreeMap::new();
    let rec = |net: &mut BTreeMap<(usize, usize), i32>, u: usize, v: usize| {
        if u < v {
            *net.entry((u, v)).or_default() += 1;
        } else if v < u {
            *net.entry((v, u)).or_default() -= 1;
        }
    };
    for [ia, ib, ic] in tris {
        for (u, v) in [(ia, ib), (ib, ic), (ic, ia)] {
            let (a, b) = (verts[u], verts[v]);
            let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let len2 = ab[0] * ab[0] + ab[1] * ab[1] + ab[2] * ab[2];
            let mut splits = Vec::new();
            for (k, &p) in verts.iter().enumerate() {
                if k == u
                    || k == v
                    || p[0] < a[0].min(b[0]) - TOL
                    || p[0] > a[0].max(b[0]) + TOL
                    || p[1] < a[1].min(b[1]) - TOL
                    || p[1] > a[1].max(b[1]) + TOL
                    || p[2] < a[2].min(b[2]) - TOL
                    || p[2] > a[2].max(b[2]) + TOL
                {
                    continue;
                }
                let ap = [p[0] - a[0], p[1] - a[1], p[2] - a[2]];
                let t = (ap[0] * ab[0] + ap[1] * ab[1] + ap[2] * ab[2]) / len2;
                let perp2 = (p[0] - (a[0] + t * ab[0])).powi(2)
                    + (p[1] - (a[1] + t * ab[1])).powi(2)
                    + (p[2] - (a[2] + t * ab[2])).powi(2);
                if t > 0.0
                    && t < 1.0
                    && perp2 <= tol2
                    && ap[0] * ap[0] + ap[1] * ap[1] + ap[2] * ap[2] > tol2
                    && (p[0] - b[0]).powi(2) + (p[1] - b[1]).powi(2) + (p[2] - b[2]).powi(2) > tol2
                {
                    splits.push((t, k));
                }
            }
            splits.sort_by(|x, y| x.0.total_cmp(&y.0));
            let mut prev = u;
            for (_, mid) in splits {
                if prev != mid {
                    rec(&mut net, prev, mid);
                    prev = mid;
                }
            }
            if prev != v {
                rec(&mut net, prev, v);
            }
        }
    }
    let unmatched = net.into_values().filter(|&c| c != 0).count();
    assert_eq!(
        unmatched, 0,
        "body {body_id}: mesh not closed ({unmatched} unmatched edges)"
    );
    volume
}

fn verify_fixture_parity(name: &str) -> usize {
    let bodies = load_bodies(name);
    assert!(!bodies.is_empty());
    let (opts, mut fallbacks) = (PreviewOptions::default(), 0);
    for body in &bodies {
        let chamfer_after_cut = body
            .ops
            .iter()
            .position(|op| matches!(op, BodyOp::ClipPlane { .. } | BodyOp::CrossBore { .. }))
            .is_some_and(|cut| {
                body.ops[cut..]
                    .iter()
                    .any(|op| matches!(op, BodyOp::PerimeterChamfer { .. }))
            });
        if chamfer_after_cut {
            assert!(
                mesh_body(body, &opts)
                    .unwrap_err()
                    .contains("PerimeterChamfer")
            );
            fallbacks += 1;
            continue;
        }
        let mesh = mesh_body(body, &opts).unwrap_or_else(|e| panic!("{name}/{}: {e}", body.id));
        let vol = assert_triangle_mesh_closed_and_positive_volume(&body.id, &mesh);
        assert!(!mesh.edge_starts.is_empty() && mesh.edge_starts.len() == mesh.edge_ends.len());
        let (mut m_lo, mut m_hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for ch in mesh.positions.as_chunks::<3>().0 {
            for i in 0..3 {
                (m_lo[i], m_hi[i]) = (m_lo[i].min(f64::from(ch[i])), m_hi[i].max(f64::from(ch[i])));
            }
        }
        let (op_lo, op_hi) = posed_op_extents(body);
        for axis in 0..3 {
            assert!(
                (m_lo[axis] - op_lo[axis]).abs() <= 0.25
                    && (m_hi[axis] - op_hi[axis]).abs() <= 0.25,
                "{name}/{} axis {axis}",
                body.id
            );
        }
        let max_vol = (op_hi[0] - op_lo[0]) * (op_hi[1] - op_lo[1]) * (op_hi[2] - op_lo[2]);
        assert!(
            vol <= max_vol + 1.0,
            "{name}/{}: vol {vol} > {max_vol}",
            body.id
        );
    }
    fallbacks
}

#[test]
fn fixture_digests_and_matrix_pin() {
    let pinned: MatrixDigestDoc = serde_json::from_slice(
        &std::fs::read(fixtures_dir().join("demo-matrix-digest.json")).expect("read"),
    )
    .expect("parse");
    let mut seen_ops = BTreeSet::new();
    for name in [
        "macro-12",
        "studio-60",
        "split-42",
        "wedged-battery",
        "cross-bored",
        "gasket-magnetic-rails",
    ] {
        let bodies = load_bodies(name);
        assert!(!bodies.is_empty());
        for b in &bodies {
            for op in &b.ops {
                seen_ops.insert(op_kind(op));
            }
        }
        let actual: Vec<_> = bodies.iter().map(digest_body).collect();
        let key = if ["macro-12", "studio-60", "split-42"].contains(&name) {
            format!("{name}::default")
        } else {
            name.into()
        };
        assert_eq!(
            &actual,
            pinned
                .entries
                .get(&key)
                .unwrap_or_else(|| panic!("missing {key}")),
            "digest mismatch {key}"
        );
    }
    for demo in ["macro-12", "studio-60", "split-42"] {
        for arch in [
            "default",
            "tray-recessed",
            "gasket-poron",
            "top-mount",
            "sandwich",
        ] {
            assert!(pinned.entries.contains_key(&format!("{demo}::{arch}")));
        }
    }
    for demo in ["macro-12", "studio-60"] {
        for arch in ["rigid-shell", "two-piece-lip"] {
            assert!(pinned.entries.contains_key(&format!("{demo}::{arch}")));
        }
    }
    for req in [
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
        assert!(seen_ops.contains(req), "missing {req}");
    }
}

#[test]
fn parity_all_fixtures() {
    for (name, min_fb) in [
        ("macro-12", 0),
        ("studio-60", 0),
        ("split-42", 0),
        ("wedged-battery", 1),
        ("cross-bored", 0),
        ("gasket-magnetic-rails", 0),
    ] {
        assert!(verify_fixture_parity(name) >= min_fb, "{name}");
    }
}

#[test]
fn perf_release_latency_budgets() {
    let opts = PreviewOptions::default();
    for (name, budget_ms) in [("macro-12", 5.0), ("studio-60", 5.0), ("split-42", 15.0)] {
        let bodies = load_bodies(name);
        for body in &bodies {
            mesh_body(body, &opts).unwrap();
        }
        let mut times: Vec<f64> = (0..11)
            .map(|_| {
                let start = Instant::now();
                for body in &bodies {
                    std::hint::black_box(mesh_body(body, &opts).unwrap());
                }
                start.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        times.sort_by(f64::total_cmp);
        let median = times[times.len() / 2];
        eprintln!("[perf] {name} median: {median:.3} ms (budget < {budget_ms:.1} ms)");
        #[cfg(not(debug_assertions))]
        assert!(
            median < budget_ms,
            "{name} median {median:.3} ms >= {budget_ms} ms"
        );
    }
}
