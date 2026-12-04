use crate::{
    layered::{brep::Point3, tessellation},
    mesh::{closed_oriented_edges_iter, degraded_triangle_normal, place_triangle},
    model::{ExactModel, shell_signed_volume},
};
use boardstudio_contracts::{ExportMeshOptions, StlVerificationReport};
use std::collections::{HashMap, HashSet};

const HEADER: &[u8] = b"BoardStudio binary STL; units=mm; watertight=true";
type Vertex = [f32; 3];
type VertexKey = [u32; 3];
type Triangle = [Vertex; 3];

/// Exports a verified binary STL in millimeters.
pub fn export_stl(model: &ExactModel, options: ExportMeshOptions) -> Result<Vec<u8>, String> {
    export_stl_with_report(model, options).map(|(bytes, _)| bytes)
}

/// Exports a binary STL and reports measurements of the exact geometry written to it.
pub fn export_stl_with_report(
    model: &ExactModel,
    options: ExportMeshOptions,
) -> Result<(Vec<u8>, StlVerificationReport), String> {
    tessellation::validate_options(options)?;
    let pose = model.tessellation_pose()?;
    let mut facets = Vec::new();
    let mut bounds_mm = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
    let mut volume_mm3 = 0.;
    for (shell_index, (topology, faces)) in model.shells().enumerate() {
        let meshes =
            tessellation::tessellate(topology, faces, options.deflection_mm, options.angular_rad)
                .map_err(|error| format!("STL body shell {shell_index}: {error}"))?;
        let start = facets.len();
        for (index, points) in meshes
            .iter()
            .flat_map(|mesh| mesh.triangle_points())
            .enumerate()
        {
            let vertices = place_triangle(points, pose).map(|p| [p.x, p.y, p.z].map(canonical_f32));
            let context = || format!("STL body shell {shell_index}, triangle {index}");
            if vertices.iter().flatten().any(|v| !v.is_finite()) {
                return Err(format!("{} has non-finite f32 coordinates", context()));
            }
            // Compute the cross product on the quantized positions, widening arithmetic
            // to avoid over/underflow when measuring their area or normalizing.
            let normal = degraded_triangle_normal(widen(vertices))
                .map_err(|_| format!("{} has zero area after f32 quantization", context()))?;
            for vertex in vertices {
                for (axis, value) in vertex.map(f64::from).into_iter().enumerate() {
                    bounds_mm[0][axis] = bounds_mm[0][axis].min(value);
                    bounds_mm[1][axis] = bounds_mm[1][axis].max(value);
                }
            }
            facets.push((
                vertices,
                [normal.x as f32, normal.y as f32, normal.z as f32],
            ));
        }
        let volume =
            shell_signed_volume(facets[start..].iter().map(|&(vertices, _)| widen(vertices)));
        if !volume.is_finite() || volume <= 0. {
            return Err(format!(
                "STL body shell {shell_index} has nonpositive signed f32 volume"
            ));
        }
        volume_mm3 += volume;
    }
    if facets.is_empty() {
        return Err("STL body has no triangles".into());
    }
    if !volume_mm3.is_finite() {
        return Err("STL body has non-finite signed f32 volume".into());
    }
    if !closed_oriented_edges_iter(
        facets.iter().map(|&(vertices, _)| vertices),
        facets.len(),
        |v| Some(v.map(f32::to_bits)),
    ) {
        return Err("STL body has open, non-manifold, or inconsistently oriented f32 edges".into());
    }
    if !manifold_vertices(
        facets
            .iter()
            .map(|&(vertices, _)| vertices.map(|v| v.map(f32::to_bits))),
    ) {
        return Err("STL body has a non-manifold f32 vertex".into());
    }

    let triangles = u32::try_from(facets.len()).map_err(|_| "STL body has too many triangles")?;
    let byte_count = facets
        .len()
        .checked_mul(50)
        .and_then(|bytes| bytes.checked_add(84))
        .ok_or("STL byte length exceeds platform capacity")?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(byte_count)
        .map_err(|_| "Cannot allocate STL bytes")?;
    bytes.extend_from_slice(HEADER);
    bytes.resize(80, 0);
    bytes.extend_from_slice(&triangles.to_le_bytes());
    for (vertices, normal) in facets {
        for value in [normal, vertices[0], vertices[1], vertices[2]]
            .into_iter()
            .flatten()
        {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&0u16.to_le_bytes());
    }
    Ok((
        bytes,
        StlVerificationReport {
            triangles,
            bounds_mm,
            volume_cm3: volume_mm3 / 1000.,
            watertight_f32: true,
            manifold_f32: true,
            deflection_mm: options.deflection_mm,
        },
    ))
}

fn canonical_f32(value: f64) -> f32 {
    let quantized = value as f32;
    if quantized == 0. { 0. } else { quantized }
}

fn widen(triangle: Triangle) -> [Point3; 3] {
    triangle.map(|v| Point3::from(v.map(f64::from)))
}

fn manifold_vertices(triangles: impl Iterator<Item = [VertexKey; 3]> + Clone) -> bool {
    #[cfg(all(feature = "bench-timing", not(target_arch = "wasm32")))]
    let _timer = crate::bench_timing::Timer::start(crate::bench_timing::Stage::ManifoldVertices);
    // Oriented edge incidence makes each vertex link a union of cycles.
    // Visit one cycle per vertex so shells touching only at a vertex are refused.
    let corners = || {
        triangles
            .clone()
            .flat_map(|[a, b, c]| [[a, b, c], [b, c, a], [c, a, b]])
    };
    let mut links: HashMap<_, _> = corners().map(|[a, b, c]| ((a, b), c)).collect();
    let mut visited = HashSet::new();
    for [vertex, start, _] in corners() {
        if !links.contains_key(&(vertex, start)) {
            continue;
        }
        if !visited.insert(vertex) {
            return false;
        }
        let mut next = start;
        while let Some(neighbor) = links.remove(&(vertex, next)) {
            next = neighbor;
        }
        if next != start {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_closed_shells_sharing_one_vertex_are_non_manifold() {
        let tetrahedron = |a, b, c, d| [[a, c, b], [a, b, d], [a, d, c], [b, c, d]];
        let origin = [0., 0., 0.];
        let first = tetrahedron(origin, [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]);
        let second = tetrahedron(origin, [0., -1., 0.], [-1., 0., 0.], [0., 0., -1.]);
        let key = |vertex: Vertex| vertex.map(f32::to_bits);
        let triangles = first.into_iter().chain(second);
        assert!(closed_oriented_edges_iter(triangles.clone(), 8, |v| Some(
            key(v)
        )));
        assert!(!manifold_vertices(
            triangles.map(|triangle| triangle.map(key))
        ));
    }
}
