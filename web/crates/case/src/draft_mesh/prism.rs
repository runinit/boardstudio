//! Draft prism tessellation and the solid / sloped / hollow-rim builders.
use super::edges::{CapOutline, VertexPair};
use super::triangulate::{ccw_indices, triangulate_simple_polygon};
use super::{DraftMesh, push_quad, push_triangle};
use boardstudio_model::model::{Pose3, Vec2, Vec3};

fn prism_mesh(
    ring: &[Vec2],
    wall_rings: &[&[Vec2]],
    triangles: &[[usize; 3]],
    z_top: f64,
    bottom: impl Fn(Vec2) -> f64,
    pose: Option<Pose3>,
) -> Option<DraftMesh> {
    if triangles.is_empty() || !z_top.is_finite() {
        return None;
    }
    let place = |p: Vec2, z| {
        let p = Vec3 { x: p.x, y: p.y, z };
        let p = pose.map_or(p, |pose| pose.transform_point(p));
        [p.x as f32, p.y as f32, p.z as f32]
    };
    let vertex_pair = |&p: &Vec2| {
        let z = bottom(p);
        let pair = (place(p, z), place(p, z_top));
        (z.is_finite() && z <= z_top && pair.0.iter().chain(&pair.1).all(|value| value.is_finite()))
            .then_some(pair)
    };
    let caps = ring.iter().map(vertex_pair).collect::<Option<Vec<_>>>()?;
    if caps.iter().all(|(low, high)| low == high) {
        return None;
    }
    // Collect posed wall pairs once and reuse them for both triangle emission
    // and analytic edge derivation so rendered walls and edges share exact `f32`
    // vertices without repeating `vertex_pair`.
    let mut walls: Vec<Vec<VertexPair>> = Vec::with_capacity(wall_rings.len());
    for wall in wall_rings {
        if wall.is_empty() {
            return None;
        }
        walls.push(wall.iter().map(&vertex_pair).collect::<Option<Vec<_>>>()?);
    }
    let (positions, normals) = tessellate_prism(&caps, &walls, triangles)?;
    let bottom_z = ring.first().map(|&p| bottom(p));
    let bottom_flat =
        bottom_z.is_some_and(|z| z.is_finite() && ring.iter().all(|&p| bottom(p) == z));
    let outline = CapOutline::new(
        &caps,
        triangles,
        z_top,
        bottom_z,
        bottom_flat,
        pose.is_none(),
    );
    Some(outline.into_mesh(&walls, positions, normals))
}

/// Flat-shaded cap (top, then reversed bottom) and wall-quad soup.
fn tessellate_prism(
    caps: &[VertexPair],
    walls: &[Vec<VertexPair>],
    triangles: &[[usize; 3]],
) -> Option<(Vec<f32>, Vec<f32>)> {
    let faces = 2 * (triangles.len() + walls.iter().map(Vec::len).sum::<usize>());
    let (mut positions, mut normals) =
        (Vec::with_capacity(faces * 9), Vec::with_capacity(faces * 9));
    for &[a, b, c] in triangles {
        push_triangle(
            &mut positions,
            &mut normals,
            caps[a].1,
            caps[b].1,
            caps[c].1,
        );
        push_triangle(
            &mut positions,
            &mut normals,
            caps[c].0,
            caps[b].0,
            caps[a].0,
        );
    }
    for pairs in walls {
        let mut prev = *pairs.last()?;
        for &next in pairs {
            push_quad(&mut positions, &mut normals, prev.0, next.0, next.1, prev.1);
            prev = next;
        }
    }
    (!positions.is_empty()).then_some((positions, normals))
}

fn solid_prism(
    ring: &[Vec2],
    z_top: f64,
    bottom: impl Fn(Vec2) -> f64,
    pose: Option<Pose3>,
) -> Option<DraftMesh> {
    let triangles = triangulate_simple_polygon(ring);
    if !triangles.is_empty() {
        let wall: Vec<_> = ccw_indices(ring).into_iter().map(|i| ring[i]).collect();
        return prism_mesh(ring, &[&wall], &triangles, z_top, bottom, pose);
    }
    let &first = ring.first()?;
    let mut low = first;
    let mut high = first;
    for &p in ring {
        if !p.is_finite() {
            return None;
        }
        low = Vec2 {
            x: low.x.min(p.x),
            y: low.y.min(p.y),
        };
        high = Vec2 {
            x: high.x.max(p.x),
            y: high.y.max(p.y),
        };
    }
    if low.x == high.x || low.y == high.y {
        return None;
    }
    let bounds = [
        low,
        Vec2 {
            x: high.x,
            y: low.y,
        },
        high,
        Vec2 {
            x: low.x,
            y: high.y,
        },
    ];
    prism_mesh(
        &bounds,
        &[&bounds],
        &[[0, 1, 2], [0, 2, 3]],
        z_top,
        bottom,
        pose,
    )
}

/// Flat-capped solid over a polygon in local body coordinates.
pub(crate) fn extruded_polygon_mesh(
    ring: &[Vec2],
    z_min: f64,
    z_max: f64,
    pose: Option<Pose3>,
) -> Option<DraftMesh> {
    solid_prism(ring, z_max, |_| z_min, pose)
}

/// Flat top over the bottom plane (origin, normal), evaluated before applying the pose.
pub(crate) fn sloped_prism_mesh(
    ring: &[Vec2],
    z_top: f64,
    (origin, normal): (Vec3, Vec3),
    pose: Option<Pose3>,
) -> Option<DraftMesh> {
    if normal.z == 0.0 || !normal.z.is_finite() {
        return None;
    }
    solid_prism(
        ring,
        z_top,
        |p| origin.z - ((p.x - origin.x) * normal.x + (p.y - origin.y) * normal.y) / normal.z,
        pose,
    )
}

/// Extrude a wall between two nested simple rings. Bridge the cavity into
/// the cap outline for ear clipping, keeping the bridge out of the walls.
pub(crate) fn hollow_rim_mesh(
    outer: &[Vec2],
    inner: &[Vec2],
    z_min: f64,
    z_max: f64,
    pose: Option<Pose3>,
) -> Option<DraftMesh> {
    if inner.is_empty() {
        return extruded_polygon_mesh(outer, z_min, z_max, pose);
    }
    let mut outer: Vec<_> = ccw_indices(outer).into_iter().map(|i| outer[i]).collect();
    let mut inner: Vec<_> = ccw_indices(inner)
        .into_iter()
        .rev()
        .map(|i| inner[i])
        .collect();
    let (hole_start, &hole) = inner
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.x.total_cmp(&b.x))?;
    inner.rotate_left(hole_start);
    let (edge_end, x) = outer
        .iter()
        .zip(outer.iter().cycle().skip(1))
        .enumerate()
        .filter_map(|(i, (a, b))| {
            if (a.y > hole.y) == (b.y > hole.y) {
                return None;
            }
            let x = if a.y == hole.y {
                a.x
            } else if b.y == hole.y {
                b.x
            } else {
                a.x + (b.x - a.x) * (hole.y - a.y) / (b.y - a.y)
            };
            (x > hole.x).then_some(((i + 1) % outer.len(), x))
        })
        .min_by(|(_, a), (_, b)| a.total_cmp(b))?;
    let bridge = Vec2 { x, y: hole.y };
    let edge_start = (edge_end + outer.len() - 1) % outer.len();
    let start = if bridge == outer[edge_start] {
        edge_start
    } else {
        if bridge != outer[edge_end] {
            outer.insert(edge_end, bridge);
        }
        edge_end
    };
    outer.rotate_left(start);
    let cap: Vec<_> = [bridge]
        .into_iter()
        .chain(inner.iter().copied())
        .chain([hole])
        .chain(outer.iter().copied())
        .collect();
    let triangles = triangulate_simple_polygon(&cap);
    prism_mesh(&cap, &[&outer, &inner], &triangles, z_max, |_| z_min, pose)
}
