use crate::{
    layered::{
        brep::{Point3, fx_map_with_capacity, fx_set_with_capacity},
        tessellation,
    },
    mesh::{degraded_triangle_normal, place_triangle},
    model::{ExactModel, shell_signed_volume},
};
use boardstudio_contracts::{ExportMeshOptions, StlVerificationReport};
use std::collections::hash_map::Entry;

const HEADER: &[u8] = b"BoardStudio binary STL; units=mm; watertight=true";
type Vertex = [f32; 3];
type VertexKey = [u32; 3];
type Triangle = [Vertex; 3];
/// Quantized triangle and its unit normal.
type Facet = (Triangle, Vertex);
const EDGE_ERROR: &str = "STL body has open, non-manifold, or inconsistently oriented f32 edges";
const VERTEX_ERROR: &str = "STL body has a non-manifold f32 vertex";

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
    let QuantizedMesh {
        facets,
        bounds_mm,
        volume_mm3,
    } = quantized_mesh(model, options)?;
    validate_manifold(
        facets
            .iter()
            .map(|&(vertices, _)| vertices.map(|v| v.map(f32::to_bits))),
        facets.len(),
    )?;
    let (bytes, triangles) = binary_stl(facets)?;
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

/// Quantized f32 facets with their bounds and total signed volume.
struct QuantizedMesh {
    facets: Vec<Facet>,
    bounds_mm: [[f64; 3]; 2],
    volume_mm3: f64,
}

/// Tessellates and places every shell, quantizing to f32 facets with their normals.
fn quantized_mesh(model: &ExactModel, options: ExportMeshOptions) -> Result<QuantizedMesh, String> {
    let pose = model.tessellation_pose()?;
    let mut facets = Vec::new();
    let mut bounds_mm = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
    let mut volume_mm3 = 0.;
    for (shell_index, (topology, faces)) in model.shells().enumerate() {
        let meshes =
            tessellation::tessellate(topology, faces, options.deflection_mm, options.angular_rad)
                .map_err(|error| format!("STL body shell {shell_index}: {error}"))?;
        facets.reserve(meshes.iter().map(|mesh| mesh.triangles.len()).sum());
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
    Ok(QuantizedMesh {
        facets,
        bounds_mm,
        volume_mm3,
    })
}

/// Serializes facets as binary STL, returning the bytes and the triangle count.
fn binary_stl(facets: Vec<Facet>) -> Result<(Vec<u8>, u32), String> {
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
    // One 50-byte record per triangle (normal + 3 vertices + zero attribute flags):
    // a single memcpy instead of thirteen `extend_from_slice` calls.
    for (vertices, normal) in facets {
        let mut record = [0u8; 50];
        for (slot, value) in record.as_chunks_mut::<4>().0.iter_mut().zip(
            [normal, vertices[0], vertices[1], vertices[2]]
                .into_iter()
                .flatten(),
        ) {
            *slot = value.to_le_bytes();
        }
        bytes.extend_from_slice(&record);
    }
    Ok((bytes, triangles))
}

fn canonical_f32(value: f64) -> f32 {
    let quantized = value as f32;
    if quantized == 0. { 0. } else { quantized }
}

fn widen(triangle: Triangle) -> [Point3; 3] {
    triangle.map(|v| Point3::from(v.map(f64::from)))
}

fn validate_manifold(
    triangles: impl Iterator<Item = [VertexKey; 3]>,
    triangle_count: usize,
) -> Result<(), &'static str> {
    let corner_count = triangle_count * 3;
    let mut opposite = vec![usize::MAX; corner_count];
    let mut vertices = Vec::with_capacity(corner_count);
    {
        let mut edges = fx_map_with_capacity(corner_count / 2);
        for [a, b, c] in triangles {
            for (start, end) in [(a, b), (b, c), (c, a)] {
                if start == end {
                    return Err(EDGE_ERROR);
                }
                let corner = vertices.len();
                vertices.push(start);
                let key = if start < end {
                    (start, end)
                } else {
                    (end, start)
                };
                match edges.entry(key) {
                    Entry::Vacant(entry) => {
                        entry.insert(corner);
                    }
                    Entry::Occupied(entry) => {
                        let other = *entry.get();
                        if opposite[other] != usize::MAX || vertices[other] == start {
                            return Err(EDGE_ERROR);
                        }
                        opposite[corner] = other;
                        opposite[other] = corner;
                    }
                }
            }
        }
        if edges.is_empty() || opposite.contains(&usize::MAX) {
            return Err(EDGE_ERROR);
        }
    }

    #[cfg(all(feature = "bench-timing", not(target_arch = "wasm32")))]
    let _timer = crate::bench_timing::Timer::start(crate::bench_timing::Stage::ManifoldVertices);
    // Cross each outgoing edge, then take the next edge of its opposite triangle.
    // This walks a cycle around the vertex. A second cycle means a pinched vertex.
    let mut visited = fx_set_with_capacity(triangle_count / 2);
    for (corner, vertex) in vertices.into_iter().enumerate() {
        if opposite[corner] == usize::MAX {
            continue;
        }
        if !visited.insert(vertex) {
            return Err(VERTEX_ERROR);
        }
        let mut next = corner;
        loop {
            let twin = std::mem::replace(&mut opposite[next], usize::MAX);
            next = if twin % 3 == 2 { twin - 2 } else { twin + 1 };
            if next == corner {
                break;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::closed_oriented_edges_iter;

    #[test]
    fn edge_errors_precede_vertex_validation() {
        let (a, b, c) = ([0, 0, 0], [1, 0, 0], [0, 1, 0]);
        for triangles in [
            &[[a, b, c]][..],
            &[[a, b, c], [a, b, c]],
            &[[a, b, c], [a, c, b], [a, b, c]],
        ] {
            assert_eq!(
                validate_manifold(triangles.iter().copied(), triangles.len()),
                Err(EDGE_ERROR),
            );
        }
    }

    #[test]
    fn two_closed_shells_sharing_one_vertex_are_non_manifold() {
        let tetrahedron = |a, b, c, d| [[a, c, b], [a, b, d], [a, d, c], [b, c, d]];
        let origin = [0., 0., 0.];
        let first = tetrahedron(origin, [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]);
        let second = tetrahedron(origin, [0., -1., 0.], [-1., 0., 0.], [0., 0., -1.]);
        let key = |vertex: Vertex| vertex.map(f32::to_bits);
        let triangles = first.into_iter().chain(second);
        assert!(closed_oriented_edges_iter(
            triangles.clone(),
            8,
            |v| Some(key(v)),
            std::hash::RandomState::new()
        ));
        assert_eq!(
            validate_manifold(triangles.map(|triangle| triangle.map(key)), 8),
            Err(VERTEX_ERROR),
        );
    }
}
