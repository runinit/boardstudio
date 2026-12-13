//! 2D polygon tessellation (`lyon_tessellation`) and final posed `PreviewMesh` emission.

use std::collections::HashSet;

use boardstudio_contracts::Pose3;
use lyon_tessellation::math::point;
use lyon_tessellation::path::Path;
use lyon_tessellation::{BuffersBuilder, FillOptions, FillTessellator, FillVertex, VertexBuffers};

use crate::PreviewMesh;
use crate::face::{TriMesh, V3, WELD_EPS, lift_2d, vec3};
use crate::rings::{self, Region};

pub(crate) type Mesh2d = (Vec<[f64; 2]>, Vec<[u32; 3]>);

pub(crate) fn tessellate_2d(loops: &[Vec<[f64; 2]>]) -> Result<Mesh2d, String> {
    let Some(first) = loops.first().and_then(|l| l.first().copied()) else {
        return Ok((Vec::new(), Vec::new()));
    };
    if loops.len() == 1 && loops[0].len() == 3 {
        return Ok((loops[0].clone(), vec![[0, 1, 2]]));
    }
    let mut b = Path::builder();
    for ring in loops.iter().filter(|r| r.len() >= 3) {
        b.begin(point(
            (ring[0][0] - first[0]) as f32,
            (ring[0][1] - first[1]) as f32,
        ));
        for &p in &ring[1..] {
            b.line_to(point((p[0] - first[0]) as f32, (p[1] - first[1]) as f32));
        }
        b.end(true);
    }
    let mut buf: VertexBuffers<[f64; 2], u32> = VertexBuffers::new();
    FillTessellator::new()
        .tessellate_path(
            &b.build(),
            &FillOptions::non_zero(),
            &mut BuffersBuilder::new(&mut buf, |v: FillVertex| {
                let p = v.position();
                [first[0] + f64::from(p.x), first[1] + f64::from(p.y)]
            }),
        )
        .map_err(|e| format!("face triangulation failed: {e:?}"))?;
    Ok((buf.vertices, buf.indices.as_chunks::<3>().0.to_vec()))
}

pub(crate) fn emit_planar_loops(
    loops: &[Vec<[f64; 2]>],
    o: V3,
    u: V3,
    v: V3,
    n: V3,
    out: &mut TriMesh,
) -> Result<(), String> {
    let (verts, tris) = tessellate_2d(loops)?;
    for [a, b, c] in tris {
        out.push_tri(
            [a, b, c].map(|i| lift_2d(verts[i as usize], o, u, v)),
            [n; 3],
            n,
        );
    }
    Ok(())
}

pub(crate) fn emit_profile(
    profile: &[Region],
    z: f64,
    up: bool,
    out: &mut TriMesh,
) -> Result<(), String> {
    let n = [0.0, 0.0, if up { 1.0 } else { -1.0 }];
    for reg in profile {
        let loops: Vec<Vec<[f64; 2]>> = reg
            .iter()
            .map(|r| r.iter().map(|&p| rings::mm(p)).collect())
            .collect();
        if loops.is_empty() {
            continue;
        }
        emit_planar_loops(
            &loops,
            [0.0, 0.0, z],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            n,
            out,
        )?;
        for ring in &loops {
            let pts: Vec<_> = ring.iter().map(|&[x, y]| [x, y, z]).collect();
            out.push_loop_edges(&pts, n);
        }
    }
    Ok(())
}

pub(crate) fn emit_preview_mesh(mesh: &TriMesh, pose: &Pose3, out: &mut PreviewMesh) {
    out.positions.reserve(mesh.tris.len() * 9);
    out.normals.reserve(mesh.tris.len() * 9);
    for tri in &mesh.tris {
        for k in 0..3 {
            let (p, n) = (
                pose.transform_point(vec3(tri.p[k])),
                pose.transform_vector(vec3(tri.n[k])),
            );
            out.positions.extend([p.x as f32, p.y as f32, p.z as f32]);
            out.normals.extend([n.x as f32, n.y as f32, n.z as f32]);
        }
    }
    let key = |p: V3| p.map(|c| (c / WELD_EPS).round() as i64);
    let mut seen: HashSet<([i64; 3], [i64; 3])> = HashSet::with_capacity(mesh.edges.len());
    for edge in &mesh.edges {
        let (ka, kb) = (key(edge.a), key(edge.b));
        if ka == kb || !seen.insert(if ka < kb { (ka, kb) } else { (kb, ka) }) {
            continue;
        }
        let (a, b) = (
            pose.transform_point(vec3(edge.a)),
            pose.transform_point(vec3(edge.b)),
        );
        out.edge_starts.extend([a.x as f32, a.y as f32, a.z as f32]);
        out.edge_ends.extend([b.x as f32, b.y as f32, b.z as f32]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::face::v_cross;

    #[test]
    fn planar_face_with_hole_triangulates_outward_and_posed_once() {
        let mut mesh = TriMesh::default();
        let loops = [
            vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
            vec![[4.0, 4.0], [4.0, 6.0], [6.0, 6.0], [6.0, 4.0]],
        ];
        emit_planar_loops(
            &loops,
            [0.0, 0.0, 2.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            &mut mesh,
        )
        .unwrap();
        let mut out = PreviewMesh::default();
        emit_preview_mesh(&mesh, &Pose3::translation(1.0, 2.0, 3.0), &mut out);
        let area: f64 = out
            .positions
            .chunks(9)
            .map(|t| {
                let p = |k: usize| [0, 1, 2].map(|i| f64::from(t[k + i]));
                assert!((p(0)[2] - 5.0).abs() < 1e-6);
                let c = v_cross(
                    [0, 1, 2].map(|i| p(3)[i] - p(0)[i]),
                    [0, 1, 2].map(|i| p(6)[i] - p(0)[i]),
                );
                assert!(c[2] > 0.0);
                c[2] / 2.0
            })
            .sum();
        assert!((area - 96.0).abs() < 1e-4, "{area}");
    }
}
