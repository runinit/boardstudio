use super::geometry::Real;
use super::writer::{List, Ref, StepResult, Writer, logical};
use crate::layered::brep::{EdgeCurve, Face, Support, Topology, shell_signed_volume};
use cgmath::InnerSpace;

impl Writer {
    pub(super) fn generated_solid(
        &mut self,
        topology: &Topology,
        faces: &[Face],
    ) -> Result<Ref, String> {
        let volume = shell_signed_volume(topology, faces)?;
        if !volume.is_finite() || volume <= 0. {
            return Err("nonpositive signed shell volume".into());
        }
        let mut vertices: Vec<Option<Ref>> = vec![None; topology.vertices.len()];
        let mut edge_uses = vec![([Ref(0); 2], 0usize, 0i64); topology.edges.len()];
        let surfaces: Vec<_> = faces
            .iter()
            .map(|face| self.generated_support(face.support))
            .collect::<StepResult<_>>()?;
        let planar = faces
            .iter()
            .all(|face| matches!(face.support, Support::Plane { .. }));
        for (face, &(surface, _)) in faces.iter().zip(&surfaces) {
            for edge in face.rings.iter().flatten() {
                let (supports, count, balance) = &mut edge_uses[edge.index];
                if let Some(slot) = supports.get_mut(*count) {
                    *slot = surface;
                }
                *count += 1;
                *balance += if edge.forward == face.forward { 1 } else { -1 };
            }
        }
        let mut edges: Vec<Option<Ref>> = vec![None; topology.edges.len()];
        for (index, (edge_supports, count, balance)) in edge_uses.iter().enumerate() {
            if *count == 0 {
                continue;
            }
            if *count != 2 || *balance != 0 {
                return Err(format!(
                    "open or inconsistently oriented exact shell at edge {index}"
                ));
            }
            let edge = topology.edges[index];
            let mut ends = [Ref(0); 2];
            for (end, v_index) in ends.iter_mut().zip(edge.vertices) {
                let vertex = &mut vertices[v_index];
                let vertex = if let Some(vertex) = *vertex {
                    vertex
                } else {
                    let point = self.point(topology.vertices[v_index])?;
                    *vertex.insert(self.entity(format_args!("VERTEX_POINT('', {point})")))
                };
                *end = vertex;
            }
            let [a, b] = edge.vertices.map(|v_index| topology.vertices[v_index]);
            let carrier = match edge.curve {
                EdgeCurve::Circle {
                    center,
                    normal,
                    radius,
                    sweep,
                    ..
                } => self.circle(center, sweep.signum() * normal, a - center, radius)?,
                EdgeCurve::Ellipse {
                    center,
                    normal,
                    major_axis,
                    major_radius,
                    minor_radius,
                    sweep,
                    ..
                } => self.ellipse(
                    center,
                    sweep.signum() * normal,
                    major_axis,
                    major_radius,
                    minor_radius,
                )?,
                EdgeCurve::Line if planar => {
                    // Planar faces already own their supports and exact trims. Direct LINE
                    // carriers keep the same geometry and allow exact source qualification.
                    self.line(a, b)?
                }
                EdgeCurve::Line => {
                    let line = self.line(a, b)?;
                    self.entity(format_args!(
                        "SURFACE_CURVE('', {line}, {}, .CURVE_3D.)",
                        List(edge_supports)
                    ))
                }
            };
            edges[index] = Some(self.entity(format_args!(
                "EDGE_CURVE('', {}, {}, {carrier}, .T.)",
                ends[0], ends[1]
            )));
        }
        let mut written = Vec::with_capacity(faces.len());
        // Reused across faces: cap faces with hundreds of hole rings would otherwise
        // allocate one `uses` vec per ring.
        let mut bounds = Vec::new();
        let mut uses = Vec::new();
        for (face, (surface, same_sense)) in faces.iter().zip(surfaces) {
            bounds.clear();
            let outer = outer_bound(topology, face);
            for (index, ring) in face.rings.iter().enumerate() {
                uses.clear();
                for edge in ring {
                    let curve = edges[edge.index].ok_or("STEP face uses an edge with no curve")?;
                    let sense = logical(edge.forward);
                    uses.push(
                        self.entity(format_args!("ORIENTED_EDGE('', *, *, {curve}, {sense})")),
                    );
                }
                let wire = self.entity(format_args!("EDGE_LOOP('', {})", List(&uses)));
                let sense = logical(face.forward);
                let entity = if outer == Some(index) {
                    "FACE_OUTER_BOUND"
                } else {
                    "FACE_BOUND"
                };
                bounds.push(self.entity(format_args!("{entity}('', {wire}, {sense})")));
            }
            let sense = logical(face.forward == same_sense);
            written.push(self.entity(format_args!(
                "ADVANCED_FACE('', {}, {surface}, {sense})",
                List(&bounds)
            )));
        }
        let shell = self.entity(format_args!("CLOSED_SHELL('', {})", List(&written)));
        Ok(self.entity(format_args!("MANIFOLD_SOLID_BREP('', {shell})")))
    }

    fn generated_support(&mut self, support: Support) -> StepResult<(Ref, bool)> {
        match support {
            Support::Plane { origin, u, v } => {
                let placement = self.placement(origin, u.cross(v), u)?;
                Ok((self.entity(format_args!("PLANE('', {placement})")), true))
            }
            Support::Round {
                origin,
                axis,
                ref_x,
                lower: [t0, r0],
                upper: [t1, r1],
                outward,
            } => {
                if ![t0, t1, r0, r1].into_iter().all(f64::is_finite)
                    || t1 <= t0
                    || r0 <= 0.
                    || r1 <= 0.
                {
                    return Err("invalid cylindrical or conical support dimensions");
                }
                if r0 == r1 {
                    let p = origin + axis * t1;
                    let placement = self.placement(p, axis, ref_x)?;
                    return Ok((
                        self.entity(format_args!(
                            "CYLINDRICAL_SURFACE('', {placement}, {})",
                            Real(r0)
                        )),
                        outward,
                    ));
                }
                // A positive STEP semi-angle grows in the direction of the placement axis.
                let (t, radius, dir) = if r1 > r0 {
                    (t0, r0, axis)
                } else {
                    (t1, r1, -axis)
                };
                let placement = self.placement(origin + axis * t, dir, ref_x)?;
                let angle = (r1 - r0).abs().atan2(t1 - t0);
                let cone = self.entity(format_args!(
                    "CONICAL_SURFACE('', {placement}, {}, {})",
                    Real(radius),
                    Real(angle)
                ));
                Ok((cone, outward))
            }
        }
    }
}

// Cap assembly puts the exterior first. Wall assembly discovers rings by
// incidence, so identify its outer boundary in the support's oriented domain.
fn outer_bound(topology: &Topology, face: &Face) -> Option<usize> {
    if face.strips.is_empty() || face.rings.len() == 1 {
        return Some(0);
    }
    face.rings.iter().enumerate().find_map(|(index, ring)| {
        let first = topology.vertices[ring.first()?.vertices(topology)[0]];
        let area = match face.support {
            Support::Plane { u, v, .. } => ring
                .iter()
                .map(|edge| {
                    let [a, b] = edge
                        .vertices(topology)
                        .map(|vertex| topology.vertices[vertex]);
                    (a - first).cross(b - first).dot(u.cross(v))
                })
                .sum(),
            Support::Round {
                origin,
                axis,
                outward,
                ..
            } => {
                let first_t = (first - origin).dot(axis);
                let (turn, area) = ring.iter().fold((0., 0.), |(turn, area), edge| {
                    let sweep = match topology.edges[edge.index].curve {
                        EdgeCurve::Circle { normal, sweep, .. } => {
                            let s = if edge.forward { sweep } else { -sweep };
                            if normal.dot(axis) >= 0. { s } else { -s }
                        }
                        EdgeCurve::Ellipse { normal, sweep, .. } => {
                            let s = if edge.forward { sweep } else { -sweep };
                            if normal.dot(axis) >= 0. { s } else { -s }
                        }
                        EdgeCurve::Line => 0.,
                    };
                    let t = (topology.vertices[edge.vertices(topology)[0]] - origin).dot(axis)
                        - first_t;
                    (turn + sweep, area - t * sweep)
                });
                // A full periodic wall has two wrapping trims and no outer loop.
                if turn.abs() > std::f64::consts::PI {
                    return None;
                }
                if outward { area } else { -area }
            }
        };
        (area > 0.).then_some(index)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_requires_closed_outward_shells_and_integrates_conical_volume() {
        let input = serde_json::from_str(include_str!(
            "../../tests/fixtures/adoption/cone-clipped-height.json"
        ))
        .unwrap();
        let mut model = crate::layered::build_layered_case(&input).unwrap();
        let (topology, faces) = model.shells().next().unwrap();
        let expected = 1280. - 112. * std::f64::consts::PI / 3.;
        assert!((shell_signed_volume(topology, faces).unwrap() - expected).abs() < 1e-10);
        for face in &mut model.regions[0].shells[0] {
            face.forward = !face.forward;
        }
        assert!(
            crate::export::step::export_step(&model)
                .unwrap_err()
                .contains("nonpositive signed shell volume")
        );
        let faces = &mut model.regions[0].shells[0];
        for face in faces.iter_mut() {
            face.forward = !face.forward;
        }
        faces.retain(|face| {
            !matches!(face.support, Support::Plane { origin, u, v }
            if origin.z == 0. && u.z == 0. && v.z == 0.)
        });
        assert!(
            crate::export::step::export_step(&model)
                .unwrap_err()
                .contains("open or inconsistently oriented exact shell")
        );
    }
}
