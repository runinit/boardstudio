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
            .collect();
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
            let ends = edge.vertices.map(|v_index| {
                *vertices[v_index].get_or_insert_with(|| {
                    let point = self.point(topology.vertices[v_index]);
                    self.entity(format_args!("VERTEX_POINT('', {point})"))
                })
            });
            let [a, b] = edge.vertices.map(|v_index| topology.vertices[v_index]);
            let carrier = if let Some(circle) = edge.circle {
                self.circle(circle.center, circle.radius, circle.sweep.signum(), a)
            } else {
                let line = self.line(a, b);
                self.entity(format_args!(
                    "SURFACE_CURVE('', {line}, {}, .CURVE_3D.)",
                    List(edge_supports)
                ))
            };
            let [a, b] = ends;
            edges[index] =
                Some(self.entity(format_args!("EDGE_CURVE('', {a}, {b}, {carrier}, .T.)")));
        }
        let mut written = Vec::with_capacity(faces.len());
        for (face, (surface, same_sense)) in faces.iter().zip(surfaces) {
            let mut bounds = Vec::with_capacity(face.rings.len());
            for ring in &face.rings {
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
                bounds.push(self.entity(format_args!("FACE_BOUND('', {wire}, {sense})")));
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

    fn generated_support(&mut self, support: Support) -> (Ref, bool) {
        match support {
            Support::Plane { origin, u, v } => {
                let placement = self.placement(origin, u.cross(v).normalize(), u.normalize());
                (self.entity(format_args!("PLANE('', {placement})")), true)
            }
            Support::Round {
                center: [x, y],
                lower: [z0, r0],
                upper: [z1, r1],
                outward,
            } => {
                if r0 == r1 {
                    let origin = Point3::new(x, y, z1);
                    let placement = self.placement(origin, Vector3::unit_z(), Vector3::unit_x());
                    return (
                        self.entity(format_args!(
                            "CYLINDRICAL_SURFACE('', {placement}, {})",
                            Real(r0)
                        )),
                        outward,
                    );
                }
                // A positive STEP semi-angle grows in the direction of the placement axis.
                let (z, radius, axis) = if r1 > r0 { (z0, r0, 1.) } else { (z1, r1, -1.) };
                let placement = self.placement(
                    Point3::new(x, y, z),
                    axis * Vector3::unit_z(),
                    Vector3::unit_x(),
                );
                let angle = (r1 - r0).abs().atan2(z1 - z0);
                let cone = self.entity(format_args!(
                    "CONICAL_SURFACE('', {placement}, {}, {})",
                    Real(radius),
                    Real(angle)
                ));
                (cone, outward)
            }
        }
    }
}
