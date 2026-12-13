//! Analytic feature edges straight from `feature`-flagged loop segments, so
//! the renderer needs no CPU dihedral extraction.

use std::collections::HashSet;

use boardstudio_contracts::{Pose3, Vec3};

use crate::PreviewMesh;
use crate::face::FaceMesh;

/// Endpoint quantum for deduplication, in mm.
const QUANTUM: f64 = 1e-5;

fn key(p: Vec3) -> [i64; 3] {
    [p.x, p.y, p.z].map(|v| (v / QUANTUM).round() as i64)
}

/// Appends the deduplicated analytic feature edges (posed once) to
/// `out.edge_starts` / `out.edge_ends`.
pub(crate) fn emit(mesh: &FaceMesh, pose: &Pose3, out: &mut PreviewMesh) {
    let mut seen: HashSet<([i64; 3], [i64; 3])> = HashSet::new();
    let loops = mesh
        .faces
        .iter()
        .flat_map(|f| std::iter::once(&f.outer).chain(&f.holes));
    for ring in loops {
        let n = ring.points.len();
        for i in (0..n).filter(|&i| ring.feature.get(i).copied().unwrap_or(false)) {
            let (a, b) = (ring.points[i], ring.points[(i + 1) % n]);
            let (ka, kb) = (key(a), key(b));
            if ka == kb || !seen.insert(if ka < kb { (ka, kb) } else { (kb, ka) }) {
                continue;
            }
            let (a, b) = (pose.transform_point(a), pose.transform_point(b));
            out.edge_starts.extend([a.x as f32, a.y as f32, a.z as f32]);
            out.edge_ends.extend([b.x as f32, b.y as f32, b.z as f32]);
        }
    }
}
