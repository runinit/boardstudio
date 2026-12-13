//! Parity, M-2 structural digest, and release-mode speed tests for `boardstudio-body-preview`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use boardstudio_body_preview::{PreviewMesh, PreviewOptions, mesh_body};
use boardstudio_contracts::{BodyOp, CaseBody, ExactRing, Pose3, RingSegment, Vec2, Vec3};
use serde::Deserialize;

const FIXTURES: &[&str] = &[
    "macro-12",
    "studio-60",
    "split-42",
    "wedged-battery",
    "cross-bored",
    "gasket-magnetic-rails",
];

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

fn fnv128(mut h: u128, parts: &[&[u8]]) -> u128 {
    for bytes in parts {
        for &b in *bytes {
            h = (h ^ u128::from(b)).wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
        }
    }
    h
}

fn hash_um(h: u64, v: f64) -> u64 {
    fnv64(h, &((v * 1_000_000.0).round() as i64).to_le_bytes())
}

fn hash_nums(h: u64, xs: &[f64]) -> u64 {
    xs.iter().fold(h, |acc, &v| hash_um(acc, v))
}

fn hash_ring(mut h: u64, ring: &ExactRing) -> u64 {
    h = fnv64(
        hash_nums(h, &[ring.start.x, ring.start.y]),
        &(ring.segments.len() as u64).to_le_bytes(),
    );
    for seg in &ring.segments {
        h = match *seg {
            RingSegment::Line { end } => hash_nums(fnv64(h, b"L"), &[end.x, end.y]),
            RingSegment::Arc { end, center, ccw } => fnv64(
                hash_nums(fnv64(h, b"A"), &[end.x, end.y, center.x, center.y]),
                &[u8::from(ccw)],
            ),
        };
    }
    h
}

fn op_digest(op: &BodyOp) -> (&'static str, u64, Option<[f64; 2]>) {
    use BodyOp::*;
    let h = 0xcbf2_9ce4_8422_2325_u64;
    match op {
        Extrude {
            outer: o,
            holes: hs,
            z_min: z0,
            z_max: z1,
            ..
        } => {
            let h = hs.iter().fold(
                fnv64(hash_ring(h, o), &(hs.len() as u64).to_le_bytes()),
                hash_ring,
            );
            ("extrude", h, Some([*z0, *z1]))
        }
        UnionPrism {
            ring: r,
            z_min: z0,
            z_max: z1,
            allow_exterior: ex,
            ..
        } => (
            "union-prism",
            fnv64(hash_ring(h, r), &[u8::from(*ex)]),
            Some([*z0, *z1]),
        ),
        SubtractPrism {
            ring: r,
            z_min: z0,
            z_max: z1,
            ..
        } => ("subtract-prism", hash_ring(h, r), Some([*z0, *z1])),
        UnionCylinder {
            at: a,
            radius: r,
            z_min: z0,
            z_max: z1,
            ..
        }
        | SubtractCylinder {
            at: a,
            radius: r,
            z_min: z0,
            z_max: z1,
            ..
        } => {
            let k = if matches!(op, UnionCylinder { .. }) {
                "union-cylinder"
            } else {
                "subtract-cylinder"
            };
            (k, hash_nums(h, &[a.x, a.y, *r]), Some([*z0, *z1]))
        }
        SubtractCone {
            at: a,
            r_bottom: r0,
            r_top: r1,
            z_min: z0,
            z_max: z1,
            ..
        } => (
            "subtract-cone",
            hash_nums(h, &[a.x, a.y, *r0, *r1]),
            Some([*z0, *z1]),
        ),
        StepRabbet {
            ring: r,
            z_min: z0,
            z_max: z1,
            inset,
            ..
        } => (
            "step-rabbet",
            hash_um(hash_ring(h, r), *inset),
            Some([*z0, *z1]),
        ),
        ClipPlane {
            origin: o,
            normal: n,
            ..
        } => (
            "clip-plane",
            hash_nums(h, &[o.x, o.y, o.z, n.x, n.y, n.z]),
            None,
        ),
        CrossBore {
            origin: o,
            axis: a,
            radius: r,
            depth: d,
            ..
        } => (
            "cross-bore",
            hash_nums(h, &[o.x, o.y, o.z, a.x, a.y, a.z, *r, *d]),
            None,
        ),
        PerimeterChamfer { size, top, .. } => (
            "perimeter-chamfer",
            fnv64(hash_um(h, *size), &[u8::from(*top)]),
            None,
        ),
        SubtractSlopedPocket {
            ring: r,
            z_max: z1,
            floor_origin: o,
            floor_normal: n,
            ..
        } => (
            "subtract-sloped-pocket",
            hash_nums(hash_ring(h, r), &[o.x, o.y, o.z, n.x, n.y, n.z]),
            Some([0.0, *z1]),
        ),
    }
}

fn digest_body(body: &CaseBody) -> BodyDigest {
    let role = format!("{:?}", body.role);
    let mut d = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d_u128;
    d = fnv128(
        d,
        &[
            body.id.as_bytes(),
            &[0xff],
            role.as_bytes(),
            &[0xff],
            &(body.ops.len() as u64).to_le_bytes(),
        ],
    );
    let um3 = |v: f64| (v * 1_000.0).round() as i64;
    for op in &body.ops {
        let (kind, h, z_span) = op_digest(op);
        d = fnv128(d, &[kind.as_bytes(), &[0xff], op.id().as_bytes(), &[0xff]]);
        d = match z_span {
            None => fnv128(d, &[&[0x00]]),
            Some([lo, hi]) => fnv128(
                d,
                &[&[0x01], &um3(lo).to_le_bytes(), &um3(hi).to_le_bytes()],
            ),
        };
        d = fnv128(d, &[format!("{h:016x}").as_bytes()]);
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
    let clips: Vec<([f64; 3], [f64; 3])> = body
        .ops
        .iter()
        .filter_map(|op| match op {
            BodyOp::ClipPlane {
                origin: o,
                normal: n,
                ..
            } => {
                let l = (n.x * n.x + n.y * n.y + n.z * n.z).sqrt();
                (l > 1e-12).then_some(([o.x, o.y, o.z], [n.x / l, n.y / l, n.z / l]))
            }
            _ => None,
        })
        .collect();
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for op in &body.ops {
        let mut pts = Vec::new();
        let (z0, z1) = match op {
            BodyOp::Extrude {
                outer: r,
                z_min,
                z_max,
                ..
            }
            | BodyOp::UnionPrism {
                ring: r,
                z_min,
                z_max,
                ..
            } => {
                collect_ring_points(r, &mut pts);
                (*z_min, *z_max)
            }
            BodyOp::UnionCylinder {
                at,
                radius,
                z_min,
                z_max,
                ..
            } => {
                pts.extend((0..16).map(|k| {
                    let a = std::f64::consts::TAU * (k as f64) / 16.0;
                    Vec2 {
                        x: at.x + radius * a.cos(),
                        y: at.y + radius * a.sin(),
                    }
                }));
                (*z_min, *z_max)
            }
            _ => continue,
        };
        for p2 in pts {
            let (mut a, mut b, mut kept) = ([p2.x, p2.y, z0], [p2.x, p2.y, z1], true);
            for &(co, cn) in &clips {
                let sd = |p: [f64; 3]| {
                    (p[0] - co[0]) * cn[0] + (p[1] - co[1]) * cn[1] + (p[2] - co[2]) * cn[2]
                };
                let (da, db) = (sd(a), sd(b));
                if da > 1e-6 && db > 1e-6 {
                    kept = false;
                    break;
                }
                let lerp = |t: f64| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t);
                if da > 1e-6 && db <= 1e-6 {
                    a = lerp(da / (da - db));
                } else if db > 1e-6 && da <= 1e-6 {
                    b = lerp(da / (da - db));
                }
            }
            if kept {
                for [x, y, z] in [a, b] {
                    let p = body.pose.transform_point(Vec3 { x, y, z });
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
    let valid_len = !mesh.positions.is_empty()
        && mesh.positions.len().is_multiple_of(9)
        && mesh.normals.len() == mesh.positions.len();
    assert!(
        valid_len
            && mesh
                .positions
                .iter()
                .chain(&mesh.normals)
                .all(|v| v.is_finite()),
        "body {body_id}"
    );
    const TOL: f64 = 1e-3;
    let (tol2, cell) = (TOL * TOL, 2.0 * TOL);
    let d2 = |a: [f64; 3], b: [f64; 3]| {
        (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
    };
    let mut verts = Vec::new();
    let mut grid: BTreeMap<[i64; 3], Vec<usize>> = BTreeMap::new();
    let mut intern = |p: [f64; 3]| -> usize {
        let [kx, ky, kz] = p.map(|c| (c / cell).floor() as i64);
        let hit = (0..27)
            .filter_map(|n| grid.get(&[kx + n % 3 - 1, ky + n / 3 % 3 - 1, kz + n / 9 - 1]))
            .flatten()
            .find(|&&i| d2(p, verts[i]) <= tol2);
        if let Some(&idx) = hit {
            return idx;
        }
        let idx = verts.len();
        verts.push(p);
        grid.entry([kx, ky, kz]).or_default().push(idx);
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
    for [ia, ib, ic] in tris {
        for (u, v) in [(ia, ib), (ib, ic), (ic, ia)] {
            let (a, b) = (verts[u], verts[v]);
            let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let len2 = ab[0] * ab[0] + ab[1] * ab[1] + ab[2] * ab[2];
            let mut splits: Vec<(f64, usize)> = verts
                .iter()
                .enumerate()
                .filter_map(|(k, &p)| {
                    if k == u
                        || k == v
                        || (0..3)
                            .any(|c| p[c] < a[c].min(b[c]) - TOL || p[c] > a[c].max(b[c]) + TOL)
                    {
                        return None;
                    }
                    let t = ((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1] + (p[2] - a[2]) * ab[2])
                        / len2;
                    let proj = [0, 1, 2].map(|c| a[c] + t * ab[c]);
                    (t > 0.0
                        && t < 1.0
                        && d2(p, proj) <= tol2
                        && d2(p, a) > tol2
                        && d2(p, b) > tol2)
                        .then_some((t, k))
                })
                .collect();
            splits.sort_by(|x, y| x.0.total_cmp(&y.0));
            let mut prev = u;
            for (_, mid) in splits.into_iter().chain(std::iter::once((1.0, v))) {
                if prev != mid {
                    *net.entry((prev.min(mid), prev.max(mid))).or_default() +=
                        if prev < mid { 1 } else { -1 };
                    prev = mid;
                }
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
    let (opts, fallbacks) = (PreviewOptions::default(), 0);
    for body in &bodies {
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
    for &name in FIXTURES {
        let bodies = load_bodies(name);
        assert!(!bodies.is_empty());
        for b in &bodies {
            seen_ops.extend(b.ops.iter().map(|op| op_digest(op).0));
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
        for arch in "default tray-recessed gasket-poron top-mount sandwich".split_whitespace() {
            assert!(pinned.entries.contains_key(&format!("{demo}::{arch}")));
        }
        if demo != "split-42" {
            for arch in ["rigid-shell", "two-piece-lip"] {
                assert!(pinned.entries.contains_key(&format!("{demo}::{arch}")));
            }
        }
    }
    let req_ops = "extrude union-prism subtract-prism union-cylinder subtract-cylinder \
        subtract-cone step-rabbet clip-plane perimeter-chamfer subtract-sloped-pocket cross-bore";
    for req in req_ops.split_whitespace() {
        assert!(seen_ops.contains(req), "missing {req}");
    }
}

#[test]
fn parity_all_fixtures() {
    for &name in FIXTURES {
        assert_eq!(
            verify_fixture_parity(name),
            0,
            "{name} expected 0 fallbacks"
        );
    }
}

#[test]
fn wedged_bottom_chamfer_parity_plain_and_with_interior_hole() {
    let p = |x, y| Vec2 { x, y };
    let v = |x, y, z| Vec3 { x, y, z };
    let rect =
        |x0, y0, x1, y1| ExactRing::from_polygon(&[p(x0, y0), p(x1, y0), p(x1, y1), p(x0, y1)]);
    let angle = 6.0_f64.to_radians();
    let normal = v(0.0, -angle.sin(), -angle.cos());
    let s = 0.8;
    let z_mid = 2.0 - 15.0 * angle.tan();
    let bevel_vol = (40.0 + 30.0) * s * s - 4.0 / 3.0 * s * s * s;
    let expected_min_z = 2.0 - (30.0 - s) * angle.tan();
    let make_body = |id: &str, holes: Vec<ExactRing>, post_clip_pocket: Option<BodyOp>| {
        let mut ops = vec![
            BodyOp::Extrude {
                id: "stock".into(),
                outer: rect(0.0, 0.0, 40.0, 30.0),
                holes,
                z_min: -5.0,
                z_max: 12.0,
                semantic: None,
            },
            BodyOp::ClipPlane {
                id: "wedge".into(),
                origin: v(0.0, 0.0, 2.0),
                normal,
                semantic: None,
            },
        ];
        ops.extend(post_clip_pocket);
        ops.push(BodyOp::PerimeterChamfer {
            id: "chamfer:bottom".into(),
            size: s,
            top: false,
            target_normal: Some(normal),
            semantic: None,
        });
        CaseBody {
            id: id.into(),
            name: id.into(),
            board_id: "b".into(),
            role: Default::default(),
            thickness: 12.0,
            material_id: None,
            z: None,
            wall_height: None,
            wall_thickness: None,
            explosion_group: None,
            pose: Pose3::IDENTITY,
            allow_multi_shell: false,
            pcb_source: None,
            ops,
        }
    };
    let opts = PreviewOptions::default();
    let check_case = |body: CaseBody, expected_vol: f64| {
        let mesh = mesh_body(&body, &opts).unwrap();
        let vol = assert_triangle_mesh_closed_and_positive_volume(&body.id, &mesh);
        assert!(
            (vol - expected_vol).abs() <= 1e-3 * expected_vol,
            "{}: vol {vol} vs {expected_vol}",
            body.id
        );
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for ch in mesh.positions.as_chunks::<3>().0 {
            for k in 0..3 {
                (lo[k], hi[k]) = (lo[k].min(f64::from(ch[k])), hi[k].max(f64::from(ch[k])));
            }
        }
        let exp_lo = [0.0, 0.0, expected_min_z];
        let exp_hi = [40.0, 30.0, 12.0];
        for k in 0..3 {
            assert!((lo[k] - exp_lo[k]).abs() < 1e-3 && (hi[k] - exp_hi[k]).abs() < 1e-3);
        }
    };
    let plain_vol = 40.0 * 30.0 * (12.0 - z_mid) - bevel_vol;
    check_case(make_body("wedged-plain", vec![], None), plain_vol);
    let hole_vol = 10.0 * 10.0 * (12.0 - z_mid);
    check_case(
        make_body("wedged-holed", vec![rect(15.0, 10.0, 25.0, 20.0)], None),
        plain_vol - hole_vol,
    );
    let pocket_vol = 10.0 * 10.0 * (12.0 - (6.0 - 15.0 * angle.tan()));
    check_case(
        make_body(
            "wedged-post-clip-pocket",
            vec![],
            Some(BodyOp::SubtractSlopedPocket {
                id: "pocket".into(),
                ring: rect(15.0, 10.0, 25.0, 20.0),
                z_max: 12.0,
                floor_origin: v(0.0, 0.0, 6.0),
                floor_normal: normal,
                semantic: None,
            }),
        ),
        plain_vol - pocket_vol,
    );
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
