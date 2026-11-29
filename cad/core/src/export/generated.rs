use super::{List, Ref, StepResult, Writer, geometry::Real, logical};
use crate::layered::brep::{Face, Point3, Support, Topology, Vector3};
use cgmath::InnerSpace;

impl Writer {
    pub(super) fn generated_solid(
        &mut self,
        topology: &Topology,
        faces: &[Face],
    ) -> Result<Ref, String> {
        let volume = exact_shell_signed_volume(topology, faces)?;
        if !volume.is_finite() || volume <= 0. {
            return Err("nonpositive signed shell volume".into());
        }
        let mut vertices: Vec<Option<Ref>> = vec![None; topology.vertices.len()];
        let mut supports: Vec<Vec<Ref>> = vec![Vec::new(); topology.edges.len()];
        let mut balance = vec![0i64; topology.edges.len()];
        let surfaces: Vec<_> = faces
            .iter()
            .map(|face| self.generated_support(face.support))
            .collect::<StepResult<_>>()?;
        let planar = faces
            .iter()
            .all(|face| matches!(face.support, Support::Plane { .. }));
        for (face, &(surface, _)) in faces.iter().zip(&surfaces) {
            for edge in face.rings.iter().flatten() {
                supports[edge.index].push(surface);
                balance[edge.index] += if edge.forward == face.forward { 1 } else { -1 };
            }
        }
        let mut edges: Vec<Option<Ref>> = vec![None; topology.edges.len()];
        for (index, edge_supports) in supports.iter().enumerate() {
            if edge_supports.is_empty() {
                continue;
            }
            if edge_supports.len() != 2 || balance[index] != 0 {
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
            let carrier = if let Some(circle) = edge.circle {
                self.circle(circle.center, circle.radius, circle.sweep.signum(), a)?
            } else if planar {
                // Planar faces already own their supports and exact trims. Direct LINE
                // carriers keep the same geometry and allow exact source qualification.
                self.line(a, b)?
            } else {
                let line = self.line(a, b)?;
                self.entity(format_args!(
                    "SURFACE_CURVE('', {line}, {}, .CURVE_3D.)",
                    List(edge_supports)
                ))
            };
            edges[index] = Some(self.entity(format_args!(
                "EDGE_CURVE('', {}, {}, {carrier}, .T.)",
                ends[0], ends[1]
            )));
        }
        let mut written = Vec::with_capacity(faces.len());
        for (face, (surface, same_sense)) in faces.iter().zip(surfaces) {
            let mut bounds = Vec::with_capacity(face.rings.len());
            let outer = outer_bound(topology, face);
            for (index, ring) in face.rings.iter().enumerate() {
                let mut uses = Vec::with_capacity(ring.len());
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
                center: [x, y],
                lower: [z0, r0],
                upper: [z1, r1],
                outward,
            } => {
                if ![z0, z1, r0, r1].into_iter().all(f64::is_finite)
                    || z1 <= z0
                    || r0 <= 0.
                    || r1 <= 0.
                {
                    return Err("invalid cylindrical or conical support dimensions");
                }
                if r0 == r1 {
                    let origin = Point3::new(x, y, z1);
                    let placement = self.placement(origin, Vector3::unit_z(), Vector3::unit_x())?;
                    return Ok((
                        self.entity(format_args!(
                            "CYLINDRICAL_SURFACE('', {placement}, {})",
                            Real(r0)
                        )),
                        outward,
                    ));
                }
                // A positive STEP semi-angle grows in the direction of the placement axis.
                let (z, radius, axis) = if r1 > r0 { (z0, r0, 1.) } else { (z1, r1, -1.) };
                let placement = self.placement(
                    Point3::new(x, y, z),
                    axis * Vector3::unit_z(),
                    Vector3::unit_x(),
                )?;
                let angle = (r1 - r0).abs().atan2(z1 - z0);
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

fn exact_shell_signed_volume(topology: &Topology, faces: &[Face]) -> StepResult<f64> {
    let z_ref = faces
        .iter()
        .flat_map(|face| face.rings.iter().flatten())
        .map(|edge| topology.vertices[edge.vertices(topology)[0]].z)
        .reduce(f64::min)
        .ok_or("empty exact shell")?;
    // Divergence of (0, 0, z - z_ref) is one. Vertical faces contribute zero.
    let mut volume = 0.;
    for face in faces {
        match face.support {
            Support::Plane { origin, u, v } if u.z == 0. && v.z == 0. => {
                for ring in &face.rings {
                    let start = ring.first().ok_or("empty exact cap wire")?;
                    let reference = topology.vertices[start.vertices(topology)[0]];
                    let area2: f64 = ring
                        .iter()
                        .map(|edge| {
                            let [a, b] = edge.vertices(topology).map(|i| topology.vertices[i]);
                            let segment = topology.edges[edge.index].circle.map_or(0., |arc| {
                                let sweep = if edge.forward { arc.sweep } else { -arc.sweep };
                                arc.radius.powi(2) * (sweep - sweep.sin())
                            });
                            (a - reference).cross(b - reference).z + segment
                        })
                        .sum();
                    let orientation = if face.forward { 1. } else { -1. };
                    volume += (origin.z - z_ref) * area2 * orientation / 2.;
                }
            }
            Support::Round {
                outward,
                lower,
                upper,
                ..
            } if lower[1] != upper[1] => {
                for strip in &face.strips {
                    let low = topology.edges[strip.lower.index]
                        .circle
                        .ok_or("missing lower cone trim")?;
                    let high = topology.edges[strip.upper.index]
                        .circle
                        .ok_or("missing upper cone trim")?;
                    let z0 = low.center.z - z_ref;
                    let z1 = high.center.z - z_ref;
                    let r0 = low.radius;
                    let r1 = high.radius;
                    // Simpson's rule is exact for (z - z_ref) times the linearly
                    // varying radius. The remaining factors are dr and angular span.
                    let integral = (z0 * r0 + (z0 + z1) * (r0 + r1) + z1 * r1) / 6.;
                    let orientation = if face.forward == outward { 1. } else { -1. };
                    volume += orientation * (r0 - r1) * low.sweep.abs() * integral;
                }
            }
            _ => {}
        }
    }
    Ok(volume)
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
            Support::Round { outward, .. } => {
                let (turn, area) = ring.iter().fold((0., 0.), |(turn, area), edge| {
                    let sweep = topology.edges[edge.index].circle.map_or(0., |circle| {
                        if edge.forward {
                            circle.sweep
                        } else {
                            -circle.sweep
                        }
                    });
                    let z = topology.vertices[edge.vertices(topology)[0]].z - first.z;
                    (turn + sweep, area - z * sweep)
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
        let mut model = crate::build_case(&input).unwrap();
        let (topology, faces) = model.shells().next().unwrap();
        let expected = 1280. - 112. * std::f64::consts::PI / 3.;
        assert!((exact_shell_signed_volume(topology, faces).unwrap() - expected).abs() < 1e-10);
        for face in &mut model.regions[0].shells[0] {
            face.forward = !face.forward;
        }
        assert!(
            crate::export_step(&model)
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
            crate::export_step(&model)
                .unwrap_err()
                .contains("open or inconsistently oriented exact shell")
        );
    }
}
