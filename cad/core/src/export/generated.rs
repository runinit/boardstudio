use super::{List, Ref, StepResult, Writer, geometry::Real, logical};
use crate::layered::brep::{Face, Point3, Support, Topology, Vector3};
use cgmath::InnerSpace;

impl Writer {
    pub(super) fn generated_solid(
        &mut self,
        topology: &Topology,
        faces: &[Face],
    ) -> StepResult<Ref> {
        let mut vertices: Vec<Option<Ref>> = vec![None; topology.vertices.len()];
        let mut supports: Vec<Vec<Ref>> = vec![Vec::new(); topology.edges.len()];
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
            }
        }
        let mut edges: Vec<Option<Ref>> = vec![None; topology.edges.len()];
        for (index, edge_supports) in supports.iter().enumerate() {
            if edge_supports.is_empty() {
                continue;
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
