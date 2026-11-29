pub type Point3 = cgmath::Point3<f64>;
pub type Vector3 = cgmath::Vector3<f64>;
use boardstudio_contracts::{Pose3, Vec3};
use cgmath::InnerSpace;

pub(crate) fn place_triangle(points: [Point3; 3], pose: Option<Pose3>) -> [Point3; 3] {
    // Keep the local coordinates bit-for-bit on the identity path, including signed zero.
    let Some(pose) = pose else { return points };
    points.map(|p| {
        let Vec3 { x, y, z } = pose.transform_point(Vec3 {
            x: p.x,
            y: p.y,
            z: p.z,
        });
        Point3::new(x, y, z)
    })
}

/// Triangle-soup render buffers in millimeters, matching the CAD worker protocol.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshBuffers {
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
}

/// Checks edge incidence using the caller's coordinate identity policy.
pub(crate) fn closed_oriented_edges<K: Copy + Ord + std::hash::Hash>(
    triangles: &[[Point3; 3]],
    point_key: impl Fn(Point3) -> Option<K>,
) -> bool {
    closed_oriented_edges_iter(triangles.iter().copied(), triangles.len(), point_key)
}

pub(crate) fn closed_oriented_edges_iter<P: Copy, K: Copy + Ord + std::hash::Hash>(
    triangles: impl Iterator<Item = [P; 3]>,
    triangle_hint: usize,
    point_key: impl Fn(P) -> Option<K>,
) -> bool {
    let mut counts =
        std::collections::HashMap::with_capacity(triangle_hint.saturating_mul(3) / 2 + 1);
    for triangle in triangles {
        let Some(k0) = point_key(triangle[0]) else {
            return false;
        };
        let Some(k1) = point_key(triangle[1]) else {
            return false;
        };
        let Some(k2) = point_key(triangle[2]) else {
            return false;
        };
        for (a, b) in [(k0, k1), (k1, k2), (k2, k0)] {
            if a == b {
                return false;
            }
            let (key, direction) = if a < b { ((a, b), 1i64) } else { ((b, a), -1) };
            let (count, orientation) = counts.entry(key).or_insert((0, 0));
            *count += 1;
            *orientation += direction;
        }
    }
    !counts.is_empty()
        && counts
            .values()
            .all(|&(count, orientation)| count == 2 && orientation == 0)
}

pub(crate) fn push_triangle(buffers: &mut MeshBuffers, points: [Point3; 3]) -> Result<(), String> {
    let normal = triangle_normal(points)?;
    push_triangle_with_normal(buffers, points, normal)
}

pub(crate) fn push_generated_triangle(
    buffers: &mut MeshBuffers,
    points: [Point3; 3],
) -> Result<(), String> {
    // Only the side buffer loses precision. Keep f64 geometry and incidence unchanged.
    let normal = triangle_normal(points)
        .or_else(|_| degraded_triangle_normal(points))
        .map_err(|error| format!("Generated triangle {points:?}: {error}"))?;
    push_triangle_with_normal(buffers, points, normal)
        .map_err(|error| format!("Generated triangle {points:?}: {error}"))
}

fn push_triangle_with_normal(
    buffers: &mut MeshBuffers,
    points: [Point3; 3],
    normal: Vector3,
) -> Result<(), String> {
    for point in points {
        push_point(&mut buffers.positions, point)?;
        push_point(
            &mut buffers.normals,
            Point3::new(normal.x, normal.y, normal.z),
        )?;
    }
    Ok(())
}

pub fn triangle_normal(points: [Point3; 3]) -> Result<Vector3, String> {
    let normal = (points[1] - points[0]).cross(points[2] - points[0]);
    let mag2 = normal.x * normal.x + normal.y * normal.y + normal.z * normal.z;
    // The fast `sqrt` path is exact only for squared lengths safely inside the finite
    // range; near underflow/overflow fall back to `hypot`, which rescales accurately.
    let length = if mag2.is_finite() && mag2 > 1e-290 && mag2 < 1e290 {
        mag2.sqrt()
    } else {
        normal.x.hypot(normal.y).hypot(normal.z)
    };
    if !length.is_finite() || length == 0.0 {
        return Err("CAD kernel produced a degenerate mesh triangle".into());
    }
    let rendered = points.map(|point| {
        Point3::new(
            f64::from(point.x as f32),
            f64::from(point.y as f32),
            f64::from(point.z as f32),
        )
    });
    if rendered
        .iter()
        .any(|point| !point.x.is_finite() || !point.y.is_finite() || !point.z.is_finite())
    {
        return Err("CAD mesh contains a coordinate outside the render range".into());
    }
    let rendered_normal = (rendered[1] - rendered[0]).cross(rendered[2] - rendered[0]);
    if rendered_normal.dot(normal) <= 0.0 {
        return Err("CAD mesh triangle loses its orientation at f32 render precision".into());
    }
    Ok(normal / length)
}

/// Computes the exact f64 unit normal for a positive-area triangle even when its f32 projection
/// collapses or reverses, matching `push_render_degraded_triangle`.
pub fn degraded_triangle_normal(points: [Point3; 3]) -> Result<Vector3, String> {
    let normal = (points[1] - points[0]).cross(points[2] - points[0]);
    let length = normal.x.hypot(normal.y).hypot(normal.z);
    if !length.is_finite() || length == 0.0 {
        return Err("fallback triangle lost its f64 area".into());
    }
    let unit = Vector3::new(normal.x / length, normal.y / length, normal.z / length);
    if !unit.x.is_finite() || !unit.y.is_finite() || !unit.z.is_finite() {
        return Err("fallback triangle lost its f64 area".into());
    }
    Ok(unit)
}

pub(crate) fn append_point(output: &mut Vec<f32>, point: Point3) -> Result<(), String> {
    for coordinate in [point.x, point.y, point.z] {
        let coordinate = coordinate as f32;
        if !coordinate.is_finite() {
            return Err("mesh contains a coordinate outside the render range".into());
        }
        output.push(coordinate);
    }
    Ok(())
}

fn push_point(output: &mut Vec<f32>, point: Point3) -> Result<(), String> {
    append_point(output, point)
        .map_err(|_| "CAD mesh contains a coordinate outside the render range".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_micro_sliver_keeps_a_finite_normal_and_strict_f64_area() {
        let point = Point3::new(1., 0., 0.);
        let triangle = [
            point,
            Point3::new(1. + 1e-9, 0., 0.),
            Point3::new(1., 1., 0.),
        ];
        assert!(triangle_normal(triangle).is_err());
        let mut mesh = MeshBuffers::default();
        push_generated_triangle(&mut mesh, triangle).unwrap();
        assert_eq!(mesh.normals, [0., 0., 1.].repeat(3));
        assert_eq!(mesh.positions[..3], mesh.positions[3..6]);
        assert!(push_generated_triangle(&mut mesh, [point; 3]).is_err());
        assert_eq!(mesh.positions.len(), 9);
    }

    #[test]
    fn edge_incidence_requires_a_closed_consistently_oriented_surface() {
        let a = Point3::new(0.0, 0.0, 0.0);
        let b = Point3::new(1.0, 0.0, 0.0);
        let c = Point3::new(0.0, 1.0, 0.0);
        let d = Point3::new(0.0, 0.0, 1.0);
        let triangles = [[a, c, b], [a, b, d], [a, d, c], [b, c, d]];
        let key = |p: Point3| Some([p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]);
        assert!(closed_oriented_edges(&triangles, key));
        assert!(!closed_oriented_edges(&triangles[..3], key));
        let mut reversed = triangles;
        reversed[0].swap(0, 1);
        assert!(!closed_oriented_edges(&reversed, key));
        let mut nonmanifold = triangles.to_vec();
        nonmanifold.push(triangles[0]);
        assert!(!closed_oriented_edges(&nonmanifold, key));
        assert!(!closed_oriented_edges(&[[a, a, b]], key));
        assert!(!closed_oriented_edges(&[], key));
    }
}
