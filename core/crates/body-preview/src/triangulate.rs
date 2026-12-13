//! Face triangulation and posing.
//!
//! Triangles, quads and other convex hole-free faces are fanned; everything
//! else goes through `lyon_tessellation` in the face's plane basis. Output
//! vertices are mapped back to the original `f64` loop points through lyon's
//! vertex sources (interpolated along an edge for intersection vertices), so
//! the `f32` plane projection never moves geometry. Triangles are wound
//! outward (counter-clockwise against [`Face::normal`]) and posed once.

use boardstudio_contracts::{Pose3, Vec3};
use lyon_tessellation::geometry_builder::{FillGeometryBuilder, GeometryBuilder};
use lyon_tessellation::math::point;
use lyon_tessellation::path::Path;
use lyon_tessellation::{
    FillOptions, FillTessellator, FillVertex, GeometryBuilderError, VertexId, VertexSource,
};

use crate::PreviewMesh;
use crate::bands::{cross, dot, normalize, sub};
use crate::face::{Face, FaceLoop, FaceMesh};

/// Triangulates every face (outer + holes) and appends world-space
/// triangles (posed once) to `out.positions` / `out.normals`.
pub(crate) fn emit(mesh: &FaceMesh, pose: &Pose3, out: &mut PreviewMesh) -> Result<(), String> {
    let mut tessellator = FillTessellator::new();
    let mut corners: Vec<(Vec3, Vec3)> = Vec::new();
    let mut tris: Vec<[u32; 3]> = Vec::new();
    for face in &mesh.faces {
        corners.clear();
        tris.clear();
        for ring in std::iter::once(&face.outer).chain(&face.holes) {
            for (i, &p) in ring.points.iter().enumerate() {
                corners.push((p, ring.normals.get(i).copied().unwrap_or(face.normal)));
            }
        }
        if face.holes.is_empty() && is_convex(&face.outer.points, face.normal) {
            let n = u32::try_from(face.outer.points.len()).map_err(|_| "face too large")?;
            tris.extend((1..n.saturating_sub(1)).map(|i| [0, i, i + 1]));
            push(&corners, &tris, face.normal, pose, out);
        } else {
            let verts = tessellate(&mut tessellator, face, &corners, &mut tris)?;
            push(&verts, &tris, face.normal, pose, out);
        }
    }
    Ok(())
}

fn is_convex(points: &[Vec3], normal: Vec3) -> bool {
    let n = points.len();
    n == 3
        || (0..n).all(|i| {
            let (a, b, c) = (points[i], points[(i + 1) % n], points[(i + 2) % n]);
            dot(cross(sub(b, a), sub(c, b)), normal) >= -1e-12
        })
}

fn push(
    verts: &[(Vec3, Vec3)],
    tris: &[[u32; 3]],
    normal: Vec3,
    pose: &Pose3,
    out: &mut PreviewMesh,
) {
    for tri in tris {
        let [a, b, c] = tri.map(|i| verts[i as usize]);
        let area = cross(sub(b.0, a.0), sub(c.0, a.0));
        let len2 = dot(area, area);
        if len2.is_nan() || len2 <= 1e-24 {
            continue;
        }
        let ordered = if dot(area, normal) < 0.0 {
            [a, c, b]
        } else {
            [a, b, c]
        };
        for (p, n) in ordered {
            let p = pose.transform_point(p);
            let n = pose.transform_vector(n);
            out.positions.extend([p.x as f32, p.y as f32, p.z as f32]);
            out.normals.extend([n.x as f32, n.y as f32, n.z as f32]);
        }
    }
}

/// Plane basis `(u, v)` with `u × v = normal`.
fn basis(normal: Vec3) -> (Vec3, Vec3) {
    let helper = if normal.x.abs() < 0.9 {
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
    let u = normalize(cross(helper, normal)).unwrap_or(helper);
    (u, cross(normal, u))
}

struct Collector<'a> {
    corners: &'a [(Vec3, Vec3)],
    endpoint_corner: &'a [usize],
    verts: Vec<(Vec3, Vec3)>,
    tris: &'a mut Vec<[u32; 3]>,
}

impl GeometryBuilder for Collector<'_> {
    fn add_triangle(&mut self, a: VertexId, b: VertexId, c: VertexId) {
        self.tris.push([a.0, b.0, c.0]);
    }
}

impl FillGeometryBuilder for Collector<'_> {
    fn add_fill_vertex(&mut self, vertex: FillVertex) -> Result<VertexId, GeometryBuilderError> {
        let corner = |id: lyon_tessellation::path::EndpointId| {
            let at = self.endpoint_corner.get(id.to_usize()).copied()?;
            self.corners.get(at).copied()
        };
        let mapped = match vertex.sources().next() {
            Some(VertexSource::Endpoint { id }) => corner(id),
            Some(VertexSource::Edge { from, to, t }) => match (corner(from), corner(to)) {
                (Some((p0, n0)), Some((p1, n1))) => {
                    let t = f64::from(t);
                    let lerp = |a: f64, b: f64| a + (b - a) * t;
                    let p = Vec3 {
                        x: lerp(p0.x, p1.x),
                        y: lerp(p0.y, p1.y),
                        z: lerp(p0.z, p1.z),
                    };
                    let n = normalize(Vec3 {
                        x: lerp(n0.x, n1.x),
                        y: lerp(n0.y, n1.y),
                        z: lerp(n0.z, n1.z),
                    })
                    .unwrap_or(n0);
                    Some((p, n))
                }
                _ => None,
            },
            None => None,
        };
        let vert = mapped.ok_or(GeometryBuilderError::InvalidVertex)?;
        let id =
            u32::try_from(self.verts.len()).map_err(|_| GeometryBuilderError::TooManyVertices)?;
        self.verts.push(vert);
        Ok(VertexId(id))
    }
}

fn tessellate(
    tessellator: &mut FillTessellator,
    face: &Face,
    corners: &[(Vec3, Vec3)],
    tris: &mut Vec<[u32; 3]>,
) -> Result<Vec<(Vec3, Vec3)>, String> {
    let (u, v) = basis(face.normal);
    let origin = face.outer.points.first().copied().unwrap_or_default();
    let mut builder = Path::builder();
    // Lyon endpoint id -> index into `corners` (closing a sub-path may
    // consume ids, so they are not dense).
    let mut endpoint_corner: Vec<usize> = Vec::with_capacity(corners.len() + face.holes.len() + 1);
    let mut next = 0usize;
    let mut add = |ring: &FaceLoop, builder: &mut lyon_tessellation::path::path::Builder| {
        for (i, &p) in ring.points.iter().enumerate() {
            let d = sub(p, origin);
            let at = point(dot(d, u) as f32, dot(d, v) as f32);
            let id = if i == 0 {
                builder.begin(at)
            } else {
                builder.line_to(at)
            };
            if endpoint_corner.len() <= id.to_usize() {
                endpoint_corner.resize(id.to_usize() + 1, usize::MAX);
            }
            endpoint_corner[id.to_usize()] = next;
            next += 1;
        }
        builder.end(true);
    };
    add(&face.outer, &mut builder);
    for hole in &face.holes {
        add(hole, &mut builder);
    }
    let path = builder.build();
    let mut collector = Collector {
        corners,
        endpoint_corner: &endpoint_corner,
        verts: Vec::new(),
        tris,
    };
    tessellator
        .tessellate_with_ids(
            path.id_iter(),
            &path,
            None,
            &FillOptions::non_zero(),
            &mut collector,
        )
        .map_err(|err| format!("face triangulation failed: {err:?}"))?;
    Ok(collector.verts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3 { x, y, z }
    }

    fn square_loop(z: f64, s: f64, o: f64, ccw: bool) -> FaceLoop {
        let mut points = vec![
            v(o, o, z),
            v(o + s, o, z),
            v(o + s, o + s, z),
            v(o, o + s, z),
        ];
        if !ccw {
            points.reverse();
        }
        FaceLoop {
            feature: vec![true; 4],
            points,
            normals: Vec::new(),
        }
    }

    #[test]
    fn face_with_hole_triangulates_outward_and_posed_once() {
        let face = Face {
            normal: v(0.0, 0.0, 1.0),
            outer: square_loop(2.0, 10.0, 0.0, true),
            holes: vec![square_loop(2.0, 2.0, 4.0, false)],
        };
        let mesh = FaceMesh { faces: vec![face] };
        let pose = Pose3::translation(1.0, 2.0, 3.0);
        let mut out = PreviewMesh::default();
        emit(&mesh, &pose, &mut out).unwrap();
        let mut area = 0.0;
        for t in out.positions.chunks(9) {
            let p = |k: usize| v(f64::from(t[k]), f64::from(t[k + 1]), f64::from(t[k + 2]));
            let n = cross(sub(p(3), p(0)), sub(p(6), p(0)));
            assert!(n.z > 0.0, "outward winding");
            area += n.z / 2.0;
            assert!((p(0).z - 5.0).abs() < 1e-6, "posed once");
        }
        assert!((area - 96.0).abs() < 1e-4, "{area}");
        assert!(out.normals.chunks(3).all(|n| (n[2] - 1.0).abs() < 1e-6));
    }
}
