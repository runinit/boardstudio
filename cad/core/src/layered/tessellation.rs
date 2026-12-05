//! Tessellate the validated layer boundaries in model coordinates.
use super::bands::canonical_f64_bits;
use super::brep::wrap_angle;
use super::brep::{
    EdgeCurve, EdgeUse, Face, FxHashMap, FxHashSet, Point3, Strip, Support, Topology, Vector3,
    fx_map_with_capacity,
};
use boardstudio_contracts::{ExportMeshOptions, Pose3};
use cgmath::InnerSpace;
use spade::{ConstrainedDelaunayTriangulation, Point2, Triangulation};
use std::{borrow::Cow, collections::hash_map::Entry};

type Result<T> = std::result::Result<T, String>;
const MAX_ARC_STEPS: usize = 4096;

pub(crate) struct FaceMesh {
    pub positions: Vec<Point3>,
    pub triangles: Vec<[usize; 3]>,
}

impl FaceMesh {
    pub(crate) fn triangle_points(&self) -> impl Iterator<Item = [Point3; 3]> + '_ {
        self.triangles
            .iter()
            .map(|triangle| triangle.map(|i| self.positions[i]))
    }
}

pub(crate) fn validate_options(options: ExportMeshOptions) -> Result<()> {
    for (name, value) in [
        ("deflection_mm", options.deflection_mm),
        ("angular_rad", options.angular_rad),
    ] {
        if !value.is_finite() || value <= 0. {
            return Err(format!("{name} must be finite and positive"));
        }
    }
    Ok(())
}

pub(super) fn chord_span(radius: f64, budget: f64) -> f64 {
    // Sagitta = 2 r sin²(angle / 4); this form stays stable for small angles.
    4. * (0.5 * (budget / radius)).sqrt().min(1.).asin()
}

fn curve_steps(curve: EdgeCurve, budget: f64, angular: f64) -> usize {
    let (radius, sweep) = match curve {
        EdgeCurve::Line => return 1,
        EdgeCurve::Circle { radius, sweep, .. } => (radius, sweep),
        EdgeCurve::Ellipse {
            major_radius,
            sweep,
            ..
        } => (major_radius, sweep),
    };
    let chord_span = chord_span(radius, budget);
    let span = angular.min(chord_span);
    let needed = (sweep.abs() / span).ceil() as usize;
    // The extra step retains the qualified analysis chord margin.
    needed.saturating_add(usize::from(needed > 1 && chord_span < angular))
}

pub(crate) fn tessellate(
    topology: &Topology,
    faces: &[Face],
    deflection: f64,
    angular: f64,
) -> Result<Vec<FaceMesh>> {
    tessellate_with_retries(topology, faces, deflection, angular).map(|(faces, _)| faces)
}

pub(crate) fn tessellate_with_retries(
    topology: &Topology,
    faces: &[Face],
    deflection: f64,
    angular: f64,
) -> Result<(Vec<FaceMesh>, u32)> {
    let cap_levels: FxHashSet<_> = faces
        .iter()
        .filter(|face| face.strips.is_empty())
        .filter_map(|face| match face.support {
            Support::Plane { origin, u, v } if u.z == 0. && v.z == 0. => {
                Some(canonical_f64_bits(origin.z))
            }
            _ => None,
        })
        .collect();
    let strips: Vec<_> = faces
        .iter()
        .map(|face| render_strips(topology, face, &cap_levels))
        .collect();
    let mut cap_arcs = FxHashSet::default();
    let mut unstripped_edges = Vec::new();
    let mut seen_unstripped = FxHashSet::default();
    for (face, face_strips) in faces.iter().zip(&strips) {
        if !face_strips.is_empty() {
            continue;
        }
        for ring in &face.rings {
            if ring.len() == 2 {
                cap_arcs.extend(ring.iter().filter_map(|edge| {
                    (!matches!(topology.edges[edge.index].curve, EdgeCurve::Line))
                        .then_some(edge.index)
                }));
            }
            for edge in ring {
                if seen_unstripped.insert(edge.index) {
                    unstripped_edges.push(edge.index);
                }
            }
        }
    }

    // Only edges paired by a wall strip need a common sample count. Independent
    // circles (including coaxial holes and exteriors) keep their own chord budget.
    let mut neighbors: FxHashMap<usize, Vec<usize>> = FxHashMap::default();
    let mut tightened = FxHashSet::default();
    for (face, strips) in faces.iter().zip(&strips) {
        for strip in strips.iter() {
            let [lower, upper] = [strip.lower.index, strip.upper.index];
            neighbors.entry(lower).or_default().push(upper);
            neighbors.entry(upper).or_default().push(lower);
            if matches!(face.support, Support::Round { lower, upper, .. } if lower[1] != upper[1]) {
                tightened.extend([lower, upper]);
            }
        }
    }
    let has_curves = neighbors
        .keys()
        .chain(&unstripped_edges)
        .any(|&edge| !matches!(topology.edges[edge].curve, EdgeCurve::Line));
    let mut deflection = deflection;
    let mut attempts: u32 = 0;
    let faces = loop {
        let mut samples = EdgeSamples::default();
        let mut groups = FxHashSet::default();
        for &seed in neighbors.keys() {
            if !groups.insert(seed) {
                continue;
            }
            let mut edges = vec![seed];
            let mut next = 0;
            let mut steps = 1;
            while next < edges.len() {
                let index = edges[next];
                next += 1;
                let budget = if tightened.contains(&index) {
                    deflection / 2.
                } else {
                    deflection
                };
                steps = steps
                    .max(curve_steps(topology.edges[index].curve, budget, angular))
                    .max(if cap_arcs.contains(&index) { 2 } else { 1 });
                edges.extend(
                    neighbors[&index]
                        .iter()
                        .copied()
                        .filter(|&edge| groups.insert(edge)),
                );
            }
            for index in edges {
                samples.insert(topology, index, steps)?;
            }
        }
        for &index in &unstripped_edges {
            if samples.0.contains_key(&index) {
                continue;
            }
            let steps = curve_steps(topology.edges[index].curve, deflection, angular)
                .max(if cap_arcs.contains(&index) { 2 } else { 1 });
            samples.insert(topology, index, steps)?;
        }
        let meshes = faces
            .iter()
            .zip(&strips)
            .enumerate()
            .map(|(index, (face, strips))| {
                if strips.is_empty() {
                    unstripped_face(face, &samples).map_err(|error| error.at_face(index, face))
                } else {
                    walls(strips, &samples).map_err(|error| {
                        CapError::Invalid(format!("Layered wall face {index}: {error}"))
                    })
                }
            })
            .collect::<std::result::Result<Vec<_>, _>>();
        match meshes {
            Ok(meshes) => break meshes,
            Err(CapError::Constraint(_)) if attempts < 10 && has_curves => {
                // Resample the entire shell so each cap keeps the same chords as its walls.
                attempts += 1;
                deflection /= 2.;
            }
            Err(CapError::Constraint(error) | CapError::Invalid(error)) => return Err(error),
        }
    };
    if faces.iter().any(|face| face.triangles.is_empty()) {
        return Err("Layered tessellation left a source face empty".into());
    }
    if !closed_oriented_shell(&faces) {
        return Err("Layered tessellation has an open or inconsistently wound shell".into());
    }
    Ok((faces, attempts))
}

/// Same predicate as `mesh::closed_oriented_edges_iter` over canonical f64 vertex
/// bits: a non-finite or degenerate triangle fails, and every undirected edge must be
/// shared by exactly two oppositely-oriented triangles. FxHash keeps this linear
/// whole-shell check off the STL critical path on multi-hundred-hole plates.
fn closed_oriented_shell(faces: &[FaceMesh]) -> bool {
    let tri_count: usize = faces.iter().map(|face| face.triangles.len()).sum();
    let mut counts = fx_map_with_capacity(tri_count.saturating_mul(3) / 2 + 1);
    for triangle in faces.iter().flat_map(FaceMesh::triangle_points) {
        let mut keys = [[0u64; 3]; 3];
        for (key, point) in keys.iter_mut().zip(triangle) {
            if !point.x.is_finite() || !point.y.is_finite() || !point.z.is_finite() {
                return false;
            }
            // Exact coordinate identity, with signed zero canonicalized; never weld a gap.
            *key = [point.x, point.y, point.z].map(canonical_f64_bits);
        }
        let [k0, k1, k2] = keys;
        for (a, b) in [(k0, k1), (k1, k2), (k2, k0)] {
            if a == b {
                return false;
            }
            let (key, direction) = if a < b { ((a, b), 1i64) } else { ((b, a), -1) };
            let (count, orientation): &mut (u32, i64) = counts.entry(key).or_insert((0, 0));
            *count += 1;
            *orientation += direction;
        }
    }
    !counts.is_empty()
        && counts
            .values()
            .all(|&(count, orientation)| count == 2 && orientation == 0)
}

// Both f64 analysis and f32 rendering use these strips. An internal Z break
// can be omitted only when three consecutive sections have identical XY
// geometry, so the two strips and their union cover the same extruded surface.
// Native boundary rings and their exact Z coordinates stay intact.
fn render_strips<'a>(
    topology: &Topology,
    face: &'a Face,
    cap_levels: &FxHashSet<u64>,
) -> Cow<'a, [Strip]> {
    let strips = &face.strips;
    let height = |edge: EdgeUse| topology.vertices[edge.vertices(topology)[0]].z;
    let thin = |strip: &Strip| height(strip.lower) as f32 == height(strip.upper) as f32;
    let is_vertical = match face.support {
        Support::Plane { v, .. } => v == Vector3::unit_z(),
        Support::Round {
            axis, lower, upper, ..
        } => axis == Vector3::unit_z() && lower[1] == upper[1],
    };
    if !is_vertical || !strips.iter().any(thin) {
        return Cow::Borrowed(strips);
    }

    let mut strips = strips.clone();
    let mut index = 0;
    while index < strips.len() {
        let current = strips[index];
        if !thin(&current) {
            index += 1;
            continue;
        }
        let same = |low, high| same_section(topology, low, high) && height(low) < height(high);
        let above = strips.iter().position(|next| {
            !cap_levels.contains(&canonical_f64_bits(height(current.upper)))
                && next.lower == current.upper
                && same(current.lower, current.upper)
                && same(current.upper, next.upper)
        });
        let below = strips.iter().position(|next| {
            !cap_levels.contains(&canonical_f64_bits(height(current.lower)))
                && next.upper == current.lower
                && same(next.lower, current.lower)
                && same(current.lower, current.upper)
        });
        if let Some(above) = above {
            let upper = strips.remove(above).upper;
            index -= usize::from(above < index);
            strips[index].upper = upper;
        } else if let Some(below) = below {
            let lower = strips.remove(below).lower;
            index -= usize::from(below < index);
            strips[index].lower = lower;
        } else {
            index += 1;
        }
    }
    Cow::Owned(strips)
}

fn same_section(topology: &Topology, a: EdgeUse, b: EdgeUse) -> bool {
    let endpoints = |edge: EdgeUse| edge.vertices(topology).map(|i| topology.vertices[i]);
    let [a0, a1] = endpoints(a);
    let [b0, b1] = endpoints(b);
    a0.z == a1.z
        && b0.z == b1.z
        && (a0.x, a0.y, a1.x, a1.y) == (b0.x, b0.y, b1.x, b1.y)
        && match (topology.edges[a.index].curve, topology.edges[b.index].curve) {
            (EdgeCurve::Line, EdgeCurve::Line) => true,
            (
                EdgeCurve::Circle {
                    center: ac,
                    normal: an,
                    radius: ar,
                    sweep: asweep,
                    ..
                },
                EdgeCurve::Circle {
                    center: bc,
                    normal: bn,
                    radius: br,
                    sweep: bsweep,
                    ..
                },
            ) => {
                let oriented =
                    |edge: EdgeUse, sweep: f64| if edge.forward { sweep } else { -sweep };
                an == bn
                    && ac.x == bc.x
                    && ac.y == bc.y
                    && ac.z == a0.z
                    && bc.z == b0.z
                    && ar == br
                    && oriented(a, asweep) == oriented(b, bsweep)
            }
            _ => false,
        }
}

#[derive(Default)]
struct EdgeSamples(FxHashMap<usize, Vec<Point3>>);

impl EdgeSamples {
    fn insert(&mut self, topology: &Topology, index: usize, steps: usize) -> Result<()> {
        let Entry::Vacant(entry) = self.0.entry(index) else {
            return Ok(());
        };
        let edge = topology.edges[index];
        let [first, last] = edge.vertices.map(|index| topology.vertices[index]);
        let mut points = vec![first];
        match edge.curve {
            EdgeCurve::Line => {}
            EdgeCurve::Circle {
                center,
                normal,
                ref_x,
                radius,
                sweep,
            } => {
                if steps > MAX_ARC_STEPS {
                    return Err(format!(
                        "Layered arc from {first:?} to {last:?} exceeds the sampling budget"
                    ));
                }
                let ref_y = normal.cross(ref_x);
                let delta = first - center;
                let start = delta.dot(ref_y).atan2(delta.dot(ref_x));
                for step in 1..steps {
                    let angle = start + sweep * (step as f64 / steps as f64);
                    let (sin, cos) = angle.sin_cos();
                    points.push(center + (radius * cos) * ref_x + (radius * sin) * ref_y);
                }
            }
            EdgeCurve::Ellipse {
                center,
                normal,
                major_axis,
                major_radius,
                minor_radius,
                start_angle,
                sweep,
            } => {
                if steps > MAX_ARC_STEPS {
                    return Err(format!(
                        "Layered ellipse arc from {first:?} to {last:?} exceeds the sampling budget"
                    ));
                }
                let minor_axis = normal.cross(major_axis);
                for step in 1..steps {
                    let angle = start_angle + sweep * (step as f64 / steps as f64);
                    let (sin, cos) = angle.sin_cos();
                    points.push(
                        center
                            + (major_radius * cos) * major_axis
                            + (minor_radius * sin) * minor_axis,
                    );
                }
            }
        }
        points.push(last);
        entry.insert(points);
        Ok(())
    }

    fn directed(&self, edge: EdgeUse) -> Result<impl ExactSizeIterator<Item = Point3> + '_> {
        let Some(points) = self.0.get(&edge.index) else {
            return Err("Missing shared cap or wall edge".into());
        };
        let forward = edge.forward;
        let len = points.len();
        Ok((0..len).map(move |i| points[if forward { i } else { len - i - 1 }]))
    }
}

fn walls(strips: &[Strip], samples: &EdgeSamples) -> Result<FaceMesh> {
    #[cfg(all(feature = "bench-timing", not(target_arch = "wasm32")))]
    let _timer = crate::bench_timing::Timer::start(crate::bench_timing::Stage::WallTriangulation);
    let mut positions = Vec::new();
    let mut triangles = Vec::new();
    for strip in strips {
        let lower = samples.directed(strip.lower)?;
        let upper = samples.directed(strip.upper)?;
        let count = lower.len();
        if count != upper.len() {
            return Err("Layered wall has mismatched arc partitions".into());
        }
        let base = positions.len();
        for (low, high) in lower.zip(upper) {
            positions.extend([low, high]);
        }
        for i in (base..base + 2 * (count - 1)).step_by(2) {
            triangles.extend([[i, i + 2, i + 3], [i, i + 3, i + 1]]);
        }
    }
    Ok(FaceMesh {
        positions,
        triangles,
    })
}

pub(super) enum CapError {
    Invalid(String),
    Constraint(String),
}

impl CapError {
    fn at_face(self, index: usize, face: &Face) -> Self {
        let location = match face.support {
            Support::Plane { origin, .. } => format!(" at z={}", origin.z),
            Support::Round { .. } => String::new(),
        };
        let context = |error| format!("Layered cap face {index}{location}: {error}");
        match self {
            Self::Invalid(error) => Self::Invalid(context(error)),
            Self::Constraint(error) => Self::Constraint(context(error)),
        }
    }
}

impl From<String> for CapError {
    fn from(error: String) -> Self {
        Self::Invalid(error)
    }
}

fn unstripped_face(face: &Face, samples: &EdgeSamples) -> std::result::Result<FaceMesh, CapError> {
    #[cfg(all(feature = "bench-timing", not(target_arch = "wasm32")))]
    let _timer = {
        use crate::bench_timing::{Stage, Timer};
        Timer::start(match face.support {
            Support::Plane { .. } => Stage::CapTriangulation,
            Support::Round { .. } => Stage::WallTriangulation,
        })
    };
    match face.support {
        Support::Plane { origin, u, v } => {
            let horizontal = u == Vector3::unit_x()
                && v == Vector3::unit_y()
                && origin.x == 0.
                && origin.y == 0.;
            let u_hat = u.normalize();
            let n_hat = u.cross(v).normalize();
            let v_hat = n_hat.cross(u_hat);
            let mut ring_points_2d = Vec::with_capacity(face.rings.len());
            let mut positions = Vec::new();
            for wire in &face.rings {
                let mut ring = Vec::new();
                for &edge in wire {
                    let points = samples.directed(edge)?;
                    let count = points.len();
                    for point in points.take(count - 1) {
                        let p2 = if horizontal {
                            Point2::new(point.x, point.y)
                        } else {
                            let d = point - origin;
                            Point2::new(d.dot(u_hat), d.dot(v_hat))
                        };
                        positions.push(point);
                        ring.push(p2);
                    }
                }
                ring_points_2d.push(ring);
            }
            triangulate_2d(ring_points_2d, positions, face.forward)
        }
        Support::Round {
            origin,
            axis,
            ref_x,
            lower: [t_low, r0],
            upper: [t_high, r1],
            outward,
        } => {
            if r0 != r1 {
                return Err("un-stripped conical face cannot be triangulated"
                    .to_owned()
                    .into());
            }
            let ref_y = axis.cross(ref_x);
            let t_span = (t_high - t_low).abs().max(1.0);
            // Scale axial coordinate down so CDT prefers narrow-theta triangles
            // rather than fanning across wide cylinder curvature.
            let t_scale = (0.01 * r0 / t_span).clamp(1e-6, 0.01);
            let mut ring_points_2d = Vec::with_capacity(face.rings.len());
            let mut positions = Vec::new();
            let mut anchor_theta: Option<f64> = None;
            for wire in &face.rings {
                let mut ring = Vec::new();
                let mut prev_theta: Option<f64> = None;
                for &edge in wire {
                    let points = samples.directed(edge)?;
                    let count = points.len();
                    for point in points.take(count - 1) {
                        let t = (point - origin).dot(axis);
                        let radial = point - (origin + axis * t);
                        let raw = radial.dot(ref_y).atan2(radial.dot(ref_x));
                        let theta = match prev_theta {
                            Some(prev) => prev + wrap_angle(raw - prev),
                            None => match anchor_theta {
                                Some(anchor) => anchor + wrap_angle(raw - anchor),
                                None => raw,
                            },
                        };
                        if anchor_theta.is_none() {
                            anchor_theta = Some(theta);
                        }
                        prev_theta = Some(theta);
                        positions.push(point);
                        ring.push(Point2::new(r0 * theta, t * t_scale));
                    }
                }
                ring_points_2d.push(ring);
            }
            triangulate_2d(ring_points_2d, positions, face.forward == outward)
        }
    }
}

fn triangulate_2d(
    ring_points_2d: Vec<Vec<Point2<f64>>>,
    positions: Vec<Point3>,
    forward: bool,
) -> std::result::Result<FaceMesh, CapError> {
    let mut triangles = triangulate_planar_rings(ring_points_2d)?;
    if !forward {
        for triangle in &mut triangles {
            triangle.swap(1, 2);
        }
    }
    Ok(FaceMesh {
        positions,
        triangles,
    })
}

/// Extrudes a CCW exterior with CW holes, keeping cap and wall vertices identical.
pub(super) fn append_sheet(
    mesh: &mut crate::mesh::MeshBuffers,
    rings: Vec<Vec<Point2<f64>>>,
    low: f64,
    high: f64,
    pose: Option<Pose3>,
) -> std::result::Result<(), CapError> {
    let lengths: Vec<_> = rings.iter().map(Vec::len).collect();
    let points: Vec<_> = rings.iter().flatten().copied().collect();
    let triangles = triangulate_planar_rings(rings)?;
    if triangles.is_empty() {
        return Err(CapError::Constraint("no planar material triangles".into()));
    }
    let at = |i: usize, z| Point3::new(points[i].x, points[i].y, z);
    let mut emit = |triangle| {
        crate::mesh::push_generated_triangle(mesh, crate::mesh::place_triangle(triangle, pose))
    };
    for [a, b, c] in triangles {
        emit([at(a, high), at(b, high), at(c, high)])?;
        emit([at(a, low), at(c, low), at(b, low)])?;
    }
    let mut start = 0;
    for length in lengths {
        for i in 0..length {
            let a = start + i;
            let b = start + (i + 1) % length;
            emit([at(a, low), at(b, low), at(b, high)])?;
            emit([at(a, low), at(b, high), at(a, high)])?;
        }
        start += length;
    }
    Ok(())
}

/// Triangles are CCW and index into the vertices in flattened ring order.
pub(super) fn triangulate_planar_rings(
    ring_points_2d: Vec<Vec<Point2<f64>>>,
) -> std::result::Result<Vec<[usize; 3]>, CapError> {
    let vertex_count = ring_points_2d.iter().map(Vec::len).sum::<usize>();
    let mut cdt = ConstrainedDelaunayTriangulation::<Point2<f64>>::with_capacity(
        vertex_count,
        vertex_count * 3,
        vertex_count * 2,
    );
    let mut rings = Vec::with_capacity(ring_points_2d.len());
    let mut next_index = 0usize;
    for pts in ring_points_2d {
        let mut ring = Vec::with_capacity(pts.len());
        for p2 in pts {
            let handle = cdt
                .insert(p2)
                .map_err(|err| format!("invalid planar vertex {p2:?}: {err:?}"))?;
            if handle.index() != next_index {
                return Err(CapError::Constraint(format!(
                    "boundary touches or repeats planar vertex {p2:?}"
                )));
            }
            next_index += 1;
            ring.push(handle);
        }
        if ring.len() < 3 {
            return Err("fewer than three boundary vertices".to_owned().into());
        }
        rings.push(ring);
    }
    // Constrain after inserting all points. A split or crossing would change the
    // boundary discretization that this cap must share with the wall.
    for ring in rings {
        for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            if cdt.get_edge_from_neighbors(*a, *b).is_some() {
                cdt.add_constraint(*a, *b);
            } else if cdt.try_add_constraint(*a, *b).len() != 1 {
                return Err(CapError::Constraint(format!(
                    "constraint from {:?} to {:?} intersects or splits a wall edge",
                    cdt.vertex(*a).position(),
                    cdt.vertex(*b).position()
                )));
            }
        }
    }

    // Flood from the exterior. Crossing a ring toggles material, including holes,
    // without computing a centroid that can round onto a boundary.
    let mut material = vec![None; cdt.num_all_faces()];
    material[cdt.outer_face().index()] = Some(false);
    let mut pending: Vec<_> = cdt.convex_hull().map(|edge| (edge.rev(), false)).collect();
    while let Some((edge, inside)) = pending.pop() {
        let face = edge.face();
        let next = inside ^ edge.is_constraint_edge();
        match material[face.index()] {
            None => {
                material[face.index()] = Some(next);
                if let Some(inner) = face.as_inner() {
                    pending.extend(inner.adjacent_edges().map(|edge| (edge.rev(), next)));
                }
            }
            Some(previous) if previous != next => {
                return Err("inconsistent boundary parity".to_owned().into());
            }
            Some(_) => (),
        }
    }

    Ok(cdt
        .inner_faces()
        .filter(|face| material[face.index()] == Some(true))
        .map(|triangle| triangle.vertices().map(|v| v.index()))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layered::brep::{Edge, EdgeCurve, Vector3};

    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    fn strip_merge_keeps_the_cap_level_and_requires_identical_oriented_sweep() {
        let low = 1.0_f64;
        let high = low.next_up();
        assert_eq!(low as f32, high as f32);
        let mut topology = Topology::default();
        for z in [0., low, high, 2.] {
            let first = topology.vertices.len();
            topology
                .vertices
                .extend([Point3::new(1., 0., z), Point3::new(0., 1., z)]);
            topology.edges.push(Edge {
                vertices: [first, first + 1],
                curve: EdgeCurve::Circle {
                    center: Point3::new(0., 0., z),
                    normal: Vector3::unit_z(),
                    ref_x: Vector3::unit_x(),
                    radius: 1.,
                    sweep: std::f64::consts::FRAC_PI_2,
                },
            });
        }
        let edge = |index| EdgeUse {
            index,
            forward: true,
        };
        let face = Face {
            rings: vec![],
            support: Support::vertical_round([0., 0.], [0., 1.], [2., 1.], true),
            forward: true,
            strips: (0..3)
                .map(|i| Strip {
                    lower: edge(i),
                    upper: edge(i + 1),
                })
                .collect(),
        };
        let ranges = |strips: &[Strip]| {
            strips
                .iter()
                .map(|strip| [strip.lower.index, strip.upper.index])
                .collect::<Vec<_>>()
        };
        let uncapped = FxHashSet::default();
        let capped = FxHashSet::from_iter([canonical_f64_bits(high)]);
        // The thin interval can merge in either direction. The shared cap at
        // its upper edge requires it to merge into the strip below.
        assert_eq!(
            ranges(&render_strips(&topology, &face, &uncapped)),
            [[0, 1], [1, 3]]
        );
        assert_eq!(
            ranges(&render_strips(&topology, &face, &capped)),
            [[0, 2], [2, 3]]
        );

        let both_capped = FxHashSet::from_iter([canonical_f64_bits(low), canonical_f64_bits(high)]);
        assert_eq!(
            ranges(&render_strips(&topology, &face, &both_capped)),
            [[0, 1], [1, 2], [2, 3]]
        );

        if let EdgeCurve::Circle { sweep, .. } = &mut topology.edges[2].curve {
            *sweep = sweep.next_down();
        } else {
            panic!("expected circle curve");
        }
        // Same XY endpoints and radius still cannot establish the same trim.
        assert_eq!(
            ranges(&render_strips(&topology, &face, &capped)),
            [[0, 1], [1, 2], [2, 3]]
        );
    }

    #[test]
    fn strip_merge_rejects_an_in_plane_sub_ulp_change_of_section() {
        let low = 1.0_f64;
        let middle = low.next_up();
        let section = |z, end| [Point3::new(0., 0., z), Point3::new(end, 0., z)];
        let mut topology = Topology {
            vertices: [section(low, 1.), section(middle, 1.), section(2., 1.)]
                .into_iter()
                .flatten()
                .collect(),
            edges: [[0, 1], [2, 3], [4, 5]]
                .map(|vertices| Edge {
                    vertices,
                    curve: EdgeCurve::Line,
                })
                .into(),
        };
        let edge = |index| EdgeUse {
            index,
            forward: true,
        };
        let face = Face {
            rings: vec![],
            support: Support::Plane {
                origin: topology.vertices[0],
                u: Vector3::unit_x(),
                v: Vector3::unit_z(),
            },
            forward: true,
            strips: vec![
                Strip {
                    lower: edge(0),
                    upper: edge(1),
                },
                Strip {
                    lower: edge(1),
                    upper: edge(2),
                },
            ],
        };
        let cap_levels = FxHashSet::default();
        assert_eq!(middle as f32, low as f32);
        let merged = render_strips(&topology, &face, &cap_levels);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].lower, edge(0));
        assert_eq!(merged[0].upper, edge(2));

        topology.vertices[3].x = 1.0_f64.next_up();
        assert_eq!(topology.vertices[3].x as f32, 1.0);
        assert_eq!(render_strips(&topology, &face, &cap_levels).len(), 2);
    }
}
