//! Exact planar-wall cylindrical cross-bore subtraction (`BodyOp::CrossBore`).

use super::geom::{
    B_REP_EPS, eval_edge_use_point, orthonormal_frame, plane_basis, point_in_poly_2d, project_2d,
    sample_ring_2d,
};
use crate::layered::brep::{
    self, Edge, EdgeCurve, EdgeUse, Face, Point3, Region, Strip, Support, Topology, Vector3,
    wrap_angle,
};
use cgmath::InnerSpace;
use std::f64::consts::PI;

struct BoreSpec<'a> {
    id: &'a str,
    origin: Point3,
    unit_axis: Vector3,
    u_bore: Vector3,
    v_bore: Vector3,
    radius: f64,
    depth: f64,
}

struct RoundFaceSpec {
    origin: Point3,
    axis: Vector3,
    ref_x: Vector3,
    t0: f64,
    t1: f64,
    r_max: f64,
}

struct PlaneFrame {
    origin: Point3,
    u_hat: Vector3,
    v_hat: Vector3,
}

struct CircleArc {
    center: Point3,
    normal: Vector3,
    ref_x: Vector3,
    radius: f64,
    sweep: f64,
}

pub(super) fn cross_bore_region(
    region: Region,
    id: &str,
    origin: Point3,
    axis: Vector3,
    radius: f64,
    depth: f64,
) -> Result<Region, String> {
    if !radius.is_finite() || radius <= 1e-6 {
        return Err(format!("CrossBore '{id}' radius must be > 1e-6 mm"));
    }
    if !depth.is_finite() || depth <= 1e-6 {
        return Err(format!("CrossBore '{id}' depth must be > 1e-6 mm"));
    }
    let axis_len = axis.magnitude();
    if !axis_len.is_finite() || axis_len <= 1e-12 {
        return Err(format!("CrossBore '{id}' has zero or non-finite axis"));
    }
    let unit_axis = axis / axis_len;
    let (u_bore, v_bore) = orthonormal_frame(unit_axis);
    let bore = BoreSpec {
        id,
        origin,
        unit_axis,
        u_bore,
        v_bore,
        radius,
        depth,
    };

    let mut topology = region.topology;
    let mut all_faces = Vec::new();
    let mut pierced_any_shell = false;

    for shell in region.shells {
        let (faces, pierced) = cross_bore_shell(&mut topology, shell, &bore)?;
        if pierced {
            pierced_any_shell = true;
        }
        all_faces.extend(faces);
    }

    if !pierced_any_shell {
        return Err(format!(
            "CrossBore '{id}' does not pierce any orthogonal planar wall"
        ));
    }

    Region::new(topology, all_faces)
}

fn cross_bore_shell(
    topology: &mut Topology,
    mut faces: Vec<Face>,
    bore: &BoreSpec<'_>,
) -> Result<(Vec<Face>, bool), String> {
    let &BoreSpec {
        id,
        origin,
        unit_axis,
        u_bore,
        v_bore,
        radius,
        depth,
    } = bore;
    let eps = 1e-6_f64;

    // 1. Reject if the bore cylinder intersects any non-planar Support::Round face.
    for face in &faces {
        if let Support::Round {
            origin: c_orig,
            axis: c_axis,
            ref_x,
            lower: [t0, r0],
            upper: [t1, r1],
            ..
        } = face.support
            && bore_hits_round_face(
                face,
                topology,
                RoundFaceSpec {
                    origin: c_orig,
                    axis: c_axis,
                    ref_x,
                    t0,
                    t1,
                    r_max: r0.max(r1),
                },
                bore,
                eps,
            )
        {
            return Err(format!(
                "CrossBore '{id}' intersects non-planar cylindrical or conical face"
            ));
        }
    }

    // 2. Inspect all planar faces for orthogonal piercings, tilted hits, or boundary crossings.
    #[derive(Clone, Copy)]
    struct Hit {
        t: f64,
        is_entry: bool,
        face_idx: usize,
    }
    let mut hits: Vec<Hit> = Vec::new();

    for (face_idx, face) in faces.iter().enumerate() {
        let Support::Plane {
            origin: f_origin,
            u,
            v,
        } = face.support
        else {
            continue;
        };
        let (u_hat, v_hat, n_sup) = plane_basis(u, v)?;
        let f_normal = if face.forward { n_sup } else { -n_sup };
        let denom = f_normal.dot(unit_axis);

        if denom.abs() <= 1e-9 {
            // Bore axis parallel to planar face: reject if the cylinder grazes/crosses the face.
            let plane_dist = (origin - f_origin).dot(f_normal).abs();
            if plane_dist <= radius + eps {
                let polys: Vec<_> = face
                    .rings
                    .iter()
                    .map(|r| sample_ring_2d(r, topology, f_origin, u_hat, v_hat))
                    .collect();
                for s in [0.0, 0.5 * depth, depth] {
                    let p2 = project_2d(origin + unit_axis * s, f_origin, u_hat, v_hat);
                    let inside = parity_inside(p2, &polys);
                    let d_edge = min_dist_to_face_2d(p2, face, topology, f_origin, u_hat, v_hat);
                    if inside || d_edge <= radius + eps {
                        return Err(format!(
                            "CrossBore '{id}' grazes or crosses parallel planar face"
                        ));
                    }
                }
            }
            continue;
        }

        let t_hit = (f_origin - origin).dot(f_normal) / denom;
        let abs_denom = denom.abs();
        let sin_tilt = (1.0 - abs_denom * abs_denom).max(0.0).sqrt();
        let axial_ext = radius * sin_tilt / abs_denom;

        if abs_denom <= 0.999 {
            // Finite cylinder [0, depth] intersects the infinite tilted plane iff
            // [t_hit - axial_ext, t_hit + axial_ext] overlaps [0, depth].
            let s_lo = (t_hit - axial_ext).max(0.0);
            let s_hi = (t_hit + axial_ext).min(depth);
            if s_hi < s_lo - eps {
                continue;
            }
            let polys: Vec<_> = face
                .rings
                .iter()
                .map(|r| sample_ring_2d(r, topology, f_origin, u_hat, v_hat))
                .collect();
            let span_2d = (s_hi - s_lo).max(0.0) * sin_tilt;
            let steps = ((span_2d / radius).ceil() as usize).clamp(2, 32);
            let half_step = 0.5 * span_2d / steps as f64;
            for k in 0..=steps {
                let s = s_lo + (s_hi - s_lo).max(0.0) * (k as f64 / steps as f64);
                let p2 = project_2d(origin + unit_axis * s, f_origin, u_hat, v_hat);
                let inside = parity_inside(p2, &polys);
                let min_d = min_dist_to_face_2d(p2, face, topology, f_origin, u_hat, v_hat);
                if inside || min_d <= radius + half_step + eps {
                    return Err(format!(
                        "CrossBore '{id}' intersects non-orthogonal planar face"
                    ));
                }
            }
            continue;
        }

        if t_hit < -eps || t_hit > depth + eps {
            continue;
        }
        let hit_pt = origin + unit_axis * t_hit;
        let hit_2d = project_2d(hit_pt, f_origin, u_hat, v_hat);
        let polys: Vec<_> = face
            .rings
            .iter()
            .map(|r| sample_ring_2d(r, topology, f_origin, u_hat, v_hat))
            .collect();
        let inside = parity_inside(hit_2d, &polys);
        let min_d = min_dist_to_face_2d(hit_2d, face, topology, f_origin, u_hat, v_hat);

        // Nearly perpendicular planar wall (`|dot| > 0.999`).
        let tilt_radial_err = radius * sin_tilt / abs_denom;
        if (inside || min_d <= radius + eps) && tilt_radial_err > 1e-6 {
            return Err(format!(
                "CrossBore '{id}' planar wall is not sufficiently orthogonal to bore axis"
            ));
        }

        if inside && min_d > radius + eps {
            hits.push(Hit {
                t: t_hit,
                is_entry: denom < 0.,
                face_idx,
            });
        } else if inside || min_d <= radius + eps {
            return Err(format!(
                "CrossBore '{id}' crosses planar face boundary or hole"
            ));
        }
    }

    if hits.is_empty() {
        return Ok((faces, false));
    }

    hits.sort_by(|a, b| a.t.total_cmp(&b.t));
    if !hits[0].is_entry {
        return Err(format!(
            "CrossBore '{id}' origin starts inside solid without an entry planar face"
        ));
    }

    // Group into (entry, optional exit) pairs.
    struct BoreSegment {
        entry_idx: usize,
        t_entry: f64,
        exit: Option<(usize, f64)>,
    }
    let mut segments: Vec<BoreSegment> = Vec::new();
    let mut i = 0;
    while i < hits.len() {
        let entry = hits[i];
        if !entry.is_entry {
            return Err(format!(
                "CrossBore '{id}' encountered unexpected exit face without matching entry"
            ));
        }
        if i + 1 < hits.len() {
            let next = hits[i + 1];
            if next.is_entry {
                return Err(format!(
                    "CrossBore '{id}' encountered consecutive entry faces without exit"
                ));
            }
            segments.push(BoreSegment {
                entry_idx: entry.face_idx,
                t_entry: entry.t,
                exit: Some((next.face_idx, next.t)),
            });
            i += 2;
        } else {
            segments.push(BoreSegment {
                entry_idx: entry.face_idx,
                t_entry: entry.t,
                exit: None,
            });
            i += 1;
        }
    }

    // 3. Apply each bore segment to the shell topology.
    for BoreSegment {
        entry_idx,
        t_entry,
        exit: exit_opt,
    } in segments
    {
        let t_end = exit_opt.map_or(depth, |(_, t_exit)| t_exit);
        if t_end <= t_entry + eps {
            return Err(format!("CrossBore '{id}' has non-positive bore depth"));
        }

        let p0 = origin + unit_axis * t_entry;
        let p1 = origin + unit_axis * t_end;

        let v0_pos = push_vertex(topology, p0 + u_bore * radius);
        let v0_neg = push_vertex(topology, p0 - u_bore * radius);
        let v1_pos = push_vertex(topology, p1 + u_bore * radius);
        let v1_neg = push_vertex(topology, p1 - u_bore * radius);

        let e0_a = push_circle_edge(topology, [v0_pos, v0_neg], p0, unit_axis, u_bore, radius);
        let e0_b = push_circle_edge(topology, [v0_neg, v0_pos], p0, unit_axis, -u_bore, radius);
        let e1_a = push_circle_edge(topology, [v1_pos, v1_neg], p1, unit_axis, u_bore, radius);
        let e1_b = push_circle_edge(topology, [v1_neg, v1_pos], p1, unit_axis, -u_bore, radius);

        // Entry planar face hole: effective edges wind CCW around +unit_axis (CW around -unit_axis).
        {
            let entry_face = &mut faces[entry_idx];
            entry_face.strips.clear();
            let mut hole = vec![
                EdgeUse {
                    index: e0_a,
                    forward: true,
                },
                EdgeUse {
                    index: e0_b,
                    forward: true,
                },
            ];
            if !entry_face.forward {
                brep::reverse(&mut hole);
            }
            entry_face.rings.push(hole);
        }

        // Exit planar face hole OR blind circular planar end-cap face: effective edges wind CW around +unit_axis.
        let mut end_cw = vec![
            EdgeUse {
                index: e1_b,
                forward: false,
            },
            EdgeUse {
                index: e1_a,
                forward: false,
            },
        ];
        if let Some((exit_idx, _)) = exit_opt {
            let exit_face = &mut faces[exit_idx];
            exit_face.strips.clear();
            if !exit_face.forward {
                brep::reverse(&mut end_cw);
            }
            exit_face.rings.push(end_cw);
        } else {
            // Blind bore end cap at p1 with outward normal = -unit_axis.
            faces.push(Face {
                rings: vec![end_cw],
                support: Support::Plane {
                    origin: p1,
                    u: u_bore,
                    v: -v_bore,
                },
                forward: true,
                strips: Vec::new(),
            });
        }

        // Inward cylindrical wall face (`outward: false`, `forward: true`).
        faces.push(Face {
            rings: vec![
                vec![
                    EdgeUse {
                        index: e0_b,
                        forward: false,
                    },
                    EdgeUse {
                        index: e0_a,
                        forward: false,
                    },
                ],
                vec![
                    EdgeUse {
                        index: e1_a,
                        forward: true,
                    },
                    EdgeUse {
                        index: e1_b,
                        forward: true,
                    },
                ],
            ],
            support: Support::Round {
                origin,
                axis: unit_axis,
                ref_x: u_bore,
                lower: [t_entry, radius],
                upper: [t_end, radius],
                outward: false,
            },
            forward: true,
            strips: vec![
                Strip {
                    lower: EdgeUse {
                        index: e0_a,
                        forward: false,
                    },
                    upper: EdgeUse {
                        index: e1_a,
                        forward: false,
                    },
                },
                Strip {
                    lower: EdgeUse {
                        index: e0_b,
                        forward: false,
                    },
                    upper: EdgeUse {
                        index: e1_b,
                        forward: false,
                    },
                },
            ],
        });
    }

    Ok((faces, true))
}

fn push_vertex(topology: &mut Topology, p: Point3) -> usize {
    let idx = topology.vertices.len();
    topology.vertices.push(p);
    idx
}

fn push_circle_edge(
    topology: &mut Topology,
    vertices: [usize; 2],
    center: Point3,
    normal: Vector3,
    ref_x: Vector3,
    radius: f64,
) -> usize {
    let idx = topology.edges.len();
    topology.edges.push(Edge {
        vertices,
        curve: EdgeCurve::Circle {
            center,
            normal,
            ref_x,
            radius,
            sweep: PI,
        },
    });
    idx
}

fn parity_inside(p: [f64; 2], polys: &[Vec<[f64; 2]>]) -> bool {
    let mut inside = false;
    for poly in polys {
        if point_in_poly_2d(p, poly) {
            inside = !inside;
        }
    }
    inside
}

/// Closed-form O(1) distance from `q` to a directed circle arc.
///
/// `min_dist_to_face_2d` projects a planar face into its own orthonormal
/// `(u_hat, v_hat)` frame, so circle edges of that face project rigidly:
/// the center, radius, and angular span carry over unchanged and the closest
/// point is the radial clamp of `q` onto the directed sweep. `None` falls
/// back to sampling (non-planar edge or degenerate radius).
fn circle_arc_dist_2d(
    q: [f64; 2],
    eu: EdgeUse,
    topology: &Topology,
    arc: CircleArc,
    frame: PlaneFrame,
) -> Option<f64> {
    let CircleArc {
        center,
        normal,
        ref_x,
        radius,
        sweep,
    } = arc;
    let PlaneFrame {
        origin,
        u_hat,
        v_hat,
    } = frame;
    if !radius.is_finite() || radius <= 0. || !sweep.is_finite() || sweep == 0. {
        return None;
    }
    let ref_y = normal.cross(ref_x);
    let ex = [ref_x.dot(u_hat), ref_x.dot(v_hat)];
    let ey = [ref_y.dot(u_hat), ref_y.dot(v_hat)];
    // A rigid projection keeps the circle basis orthonormal; otherwise bail out.
    if (ex[0].hypot(ex[1]) - 1.).abs() > 1e-9
        || (ey[0].hypot(ey[1]) - 1.).abs() > 1e-9
        || (ex[0] * ey[0] + ex[1] * ey[1]).abs() > 1e-9
    {
        return None;
    }
    let c = project_2d(center, origin, u_hat, v_hat);
    let angle_in_basis = |p: [f64; 2]| {
        let wx = p[0] - c[0];
        let wy = p[1] - c[1];
        (wx * ey[0] + wy * ey[1]).atan2(wx * ex[0] + wy * ex[1])
    };
    // The geometric arc always starts at the edge's stored first vertex and
    // sweeps `sweep` in the circle basis (`eval_edge_point`); the use
    // direction must not change a distance. `angle_in_basis`/`point_at`
    // already absorb the face frame (including mirrored frames), so the
    // basis-angle sweep is exactly `sweep` — no handedness factor.
    let start = topology.vertices[topology.edges[eu.index].vertices[0]];
    let phi0 = angle_in_basis(project_2d(start, origin, u_hat, v_hat));
    let directed_sweep = sweep;
    let wx = q[0] - c[0];
    let wy = q[1] - c[1];
    if wx == 0. && wy == 0. {
        // Query at the center: every arc point is exactly `radius` away.
        return Some(radius);
    }
    let theta = angle_in_basis(q);
    let point_at = |angle: f64| {
        let (sin, cos) = angle.sin_cos();
        [
            c[0] + radius * (cos * ex[0] + sin * ey[0]),
            c[1] + radius * (cos * ex[1] + sin * ey[1]),
        ]
    };
    let dist = |p: [f64; 2]| (q[0] - p[0]).hypot(q[1] - p[1]);
    // Angular position of `q` measured along the sweep direction. Inside
    // the span the radial projection is closest; outside it, whichever
    // endpoint is nearer (a plain clamp picks the far endpoint for
    // queries behind the start).
    let dir = directed_sweep.signum();
    let rel = ((theta - phi0) * dir).rem_euclid(std::f64::consts::TAU);
    if rel <= directed_sweep.abs() {
        return Some(dist(point_at(phi0 + dir * rel)));
    }
    Some(dist(point_at(phi0)).min(dist(point_at(phi0 + directed_sweep))))
}

fn sampled_arc_dist_2d(
    q: [f64; 2],
    eu: EdgeUse,
    topology: &Topology,
    origin: Point3,
    u_hat: Vector3,
    v_hat: Vector3,
) -> f64 {
    const STEPS: usize = 64;
    let mut min_u = 0.0_f64;
    let mut min_d = f64::INFINITY;
    for step in 0..=STEPS {
        let u = step as f64 / STEPS as f64;
        let p = project_2d(eval_edge_use_point(eu, topology, u), origin, u_hat, v_hat);
        let d = (p[0] - q[0]).hypot(p[1] - q[1]);
        if d < min_d {
            min_d = d;
            min_u = u;
        }
    }
    // Ternary refinement around closest sample.
    let half = 1.0 / STEPS as f64;
    let mut lo = (min_u - half).max(0.0);
    let mut hi = (min_u + half).min(1.0);
    for _ in 0..24 {
        let u1 = lo + (hi - lo) / 3.0;
        let u2 = hi - (hi - lo) / 3.0;
        let p1 = project_2d(eval_edge_use_point(eu, topology, u1), origin, u_hat, v_hat);
        let p2 = project_2d(eval_edge_use_point(eu, topology, u2), origin, u_hat, v_hat);
        let d1 = (p1[0] - q[0]).hypot(p1[1] - q[1]);
        let d2 = (p2[0] - q[0]).hypot(p2[1] - q[1]);
        min_d = min_d.min(d1).min(d2);
        if d1 <= d2 {
            hi = u2;
        } else {
            lo = u1;
        }
    }
    min_d
}

fn min_dist_to_face_2d(
    q: [f64; 2],
    face: &Face,
    topology: &Topology,
    origin: Point3,
    u_hat: Vector3,
    v_hat: Vector3,
) -> f64 {
    let mut best = f64::INFINITY;
    for ring in &face.rings {
        for &eu in ring {
            let d = match topology.edges[eu.index].curve {
                EdgeCurve::Line => {
                    let [a, b] = eu
                        .vertices(topology)
                        .map(|vi| project_2d(topology.vertices[vi], origin, u_hat, v_hat));
                    segment_dist_2d(q, a, b)
                }
                EdgeCurve::Circle {
                    center,
                    normal,
                    ref_x,
                    radius,
                    sweep,
                } => circle_arc_dist_2d(
                    q,
                    eu,
                    topology,
                    CircleArc {
                        center,
                        normal,
                        ref_x,
                        radius,
                        sweep,
                    },
                    PlaneFrame {
                        origin,
                        u_hat,
                        v_hat,
                    },
                )
                .unwrap_or_else(|| sampled_arc_dist_2d(q, eu, topology, origin, u_hat, v_hat)),
                EdgeCurve::Ellipse { .. } => {
                    sampled_arc_dist_2d(q, eu, topology, origin, u_hat, v_hat)
                }
            };
            best = best.min(d);
        }
    }
    best
}

fn segment_dist_2d(q: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len2 = dx * dx + dy * dy;
    if len2 == 0. {
        return (q[0] - a[0]).hypot(q[1] - a[1]);
    }
    let t = (((q[0] - a[0]) * dx + (q[1] - a[1]) * dy) / len2).clamp(0.0, 1.0);
    let px = a[0] + t * dx;
    let py = a[1] + t * dy;
    (q[0] - px).hypot(q[1] - py)
}

fn bore_hits_round_face(
    face: &Face,
    topology: &Topology,
    round: RoundFaceSpec,
    bore: &BoreSpec<'_>,
    eps: f64,
) -> bool {
    let RoundFaceSpec {
        origin: c_orig,
        axis: c_axis,
        ref_x,
        t0,
        t1,
        r_max,
    } = round;
    let bore_orig = bore.origin;
    let bore_axis = bore.unit_axis;
    let bore_radius = bore.radius;
    let depth = bore.depth;
    // Quick segment-to-segment distance check between bore axis and cylinder axis.
    let d_axes = segment_segment_dist(
        bore_orig,
        bore_orig + bore_axis * depth,
        c_orig + c_axis * t0,
        c_orig + c_axis * t1,
    );
    if d_axes > bore_radius + r_max + eps {
        return false;
    }

    // Check distance from bore axis segment to every boundary edge of the round face
    // and check if the closest point on the round surface lies inside the face's angular span.
    let ref_y = c_axis.cross(ref_x);
    let mut face_angles = Vec::new();
    for ring in &face.rings {
        for &eu in ring {
            let [a, b] = eu.vertices(topology).map(|vi| topology.vertices[vi]);
            if segment_segment_dist(bore_orig, bore_orig + bore_axis * depth, a, b)
                <= bore_radius + eps
            {
                return true;
            }
            for p in [a, b, eval_edge_use_point(eu, topology, 0.5)] {
                let ct = (p - c_orig).dot(c_axis);
                let radial = p - (c_orig + c_axis * ct);
                face_angles.push(radial.dot(ref_y).atan2(radial.dot(ref_x)));
            }
        }
    }

    // Sample bore axis against the cylindrical wall interior.
    const SAMPLES: usize = 16;
    for k in 0..=SAMPLES {
        let bt = depth * (k as f64 / SAMPLES as f64);
        let bp = bore_orig + bore_axis * bt;
        let ct = (bp - c_orig).dot(c_axis);
        if ct < t0 - bore_radius - eps || ct > t1 + bore_radius + eps {
            continue;
        }
        let radial_vec = bp - (c_orig + c_axis * ct);
        let radial_dist = radial_vec.magnitude();
        if (radial_dist - r_max).abs() <= bore_radius + eps {
            // Check if this angle could lie on the face (for full rings or near any boundary angle).
            if face.rings.len() == 2 {
                return true;
            }
            if radial_dist > B_REP_EPS {
                let theta = radial_vec.dot(ref_y).atan2(radial_vec.dot(ref_x));
                let span_margin = (bore_radius / r_max.max(1e-6)).atan() + 0.1;
                if face_angles
                    .iter()
                    .any(|&fa| wrap_angle(theta - fa).abs() <= span_margin)
                {
                    return true;
                }
            }
        }
    }
    false
}

fn segment_segment_dist(a0: Point3, a1: Point3, b0: Point3, b1: Point3) -> f64 {
    let u = a1 - a0;
    let v = b1 - b0;
    let w = a0 - b0;
    let a = u.dot(u);
    let b = u.dot(v);
    let c = v.dot(v);
    let d = u.dot(w);
    let e = v.dot(w);
    let denom = a * c - b * b;

    let (mut s_n, mut s_d, mut t_n, t_d) = if denom < 1e-12 {
        (0.0, 1.0, e, c)
    } else {
        let mut s_n = b * e - c * d;
        let mut t_n = a * e - b * d;
        let mut t_d = denom;
        if s_n < 0.0 {
            s_n = 0.0;
            t_n = e;
            t_d = c;
        } else if s_n > denom {
            s_n = denom;
            t_n = e + b;
            t_d = c;
        }
        (s_n, denom, t_n, t_d)
    };

    if t_n < 0.0 {
        t_n = 0.0;
        if -d < 0.0 {
            s_n = 0.0;
        } else if -d > a {
            s_n = s_d;
        } else {
            s_n = -d;
            s_d = a;
        }
    } else if t_n > t_d {
        t_n = t_d;
        if (-d + b) < 0.0 {
            s_n = 0.0;
        } else if (-d + b) > a {
            s_n = s_d;
        } else {
            s_n = -d + b;
            s_d = a;
        }
    }

    let sc = if s_n.abs() < 1e-12 { 0.0 } else { s_n / s_d };
    let tc = if t_n.abs() < 1e-12 { 0.0 } else { t_n / t_d };
    let dp = w + u * sc - v * tc;
    dp.magnitude()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Quarter arc in the z=0 plane: center origin, radius 10, from (10,0)
    /// sweeping +90 degrees to (0,10).
    fn quarter_arc() -> (Topology, EdgeCurve) {
        let curve = EdgeCurve::Circle {
            center: Point3::new(0., 0., 0.),
            normal: Vector3::new(0., 0., 1.),
            ref_x: Vector3::new(1., 0., 0.),
            radius: 10.,
            sweep: std::f64::consts::FRAC_PI_2,
        };
        let topology = Topology {
            vertices: vec![Point3::new(10., 0., 0.), Point3::new(0., 10., 0.)],
            edges: vec![Edge {
                vertices: [0, 1],
                curve,
            }],
        };
        (topology, curve)
    }

    #[test]
    fn closed_form_arc_distance_matches_sampled_for_both_use_directions() {
        let (topology, curve) = quarter_arc();
        let EdgeCurve::Circle {
            center,
            normal,
            ref_x,
            radius,
            sweep,
        } = curve
        else {
            unreachable!()
        };
        let origin = Point3::new(0., 0., 0.);
        // Direct frame and a mirrored face frame (handedness -1).
        let frames = [
            (Vector3::new(1., 0., 0.), Vector3::new(0., 1., 0.)),
            (Vector3::new(1., 0., 0.), Vector3::new(0., -1., 0.)),
        ];
        let queries = [
            [0., 0.],          // center: distance is the radius
            [3.5355, 3.5355],  // inside sweep at r=5: distance 5
            [7.0711, 7.0711],  // on the arc: distance 0
            [-10., 0.],        // past the end point
            [7.0711, -7.0711], // before the start point
            [0., -12.],        // opposite side
        ];
        for (u_hat, v_hat) in frames {
            for forward in [true, false] {
                let eu = EdgeUse { index: 0, forward };
                for [qx, qy] in queries {
                    // Mirror the query with the frame so both frames ask
                    // about the same 3D point.
                    let q = [qx, qy * v_hat.y];
                    let closed = circle_arc_dist_2d(
                        q,
                        eu,
                        &topology,
                        CircleArc {
                            center,
                            normal,
                            ref_x,
                            radius,
                            sweep,
                        },
                        PlaneFrame {
                            origin,
                            u_hat,
                            v_hat,
                        },
                    )
                    .expect("planar circle arc");
                    let sampled = sampled_arc_dist_2d(q, eu, &topology, origin, u_hat, v_hat);
                    assert!(
                        (closed - sampled).abs() < 0.05,
                        "forward={forward} q={q:?}: closed={closed} sampled={sampled}"
                    );
                    assert!(closed <= sampled + 1e-9, "closed-form over-estimates");
                }
            }
        }
    }
}
