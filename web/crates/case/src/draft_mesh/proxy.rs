//! Live drag proxies: tessellated stand-ins authored at the gesture-start pose.
use super::{push_quad, push_triangle};
use boardstudio_model::model::{Vec2, polygon_signed_area};
use boardstudio_web_host::renderer_host::SceneMeshEntry;

/// Ordered `(low, high)` Z band with positive thickness, in renderer `f32`.
fn z_band(z: (f64, f64)) -> Option<(f32, f32)> {
    let (low, high) = if z.0 <= z.1 { (z.0, z.1) } else { (z.1, z.0) };
    (low.is_finite() && high.is_finite() && high > low).then_some((low as f32, high as f32))
}

/// Package tessellated proxy geometry, rejecting empty or non-finite output.
fn proxy_entry(
    id: &str,
    positions: Vec<f32>,
    normals: Vec<f32>,
    lines: Option<Vec<f32>>,
) -> Option<SceneMeshEntry> {
    let valid = !positions.is_empty()
        && positions.len() == normals.len()
        && positions.len().is_multiple_of(9)
        && positions.iter().chain(&normals).all(|v| v.is_finite())
        && lines.as_ref().is_none_or(|lines| {
            lines.len().is_multiple_of(6) && lines.iter().all(|v| v.is_finite())
        });
    valid.then_some(SceneMeshEntry {
        id: id.to_owned(),
        name: None,
        color: None,
        explosion_group: None,
        positions: positions.into(),
        normals: normals.into(),
        colors: None,
        lines: lines.map(std::rc::Rc::from),
        edge_starts: None,
        edge_ends: None,
    })
}

/// Oriented box proxy (`length` along `tangent`, `width` along its CCW normal)
/// centred at `center` over `z` — the gasket-pad stand-in. Geometry is
/// authored in place at the gesture-start pose; frames pose it thereafter
/// with `rigid_2d_delta_matrix`. `None` for non-finite/degenerate input.
#[must_use]
pub(crate) fn oriented_box_proxy(
    id: &str,
    center: Vec2,
    tangent: Vec2,
    length: f64,
    width: f64,
    z: (f64, f64),
) -> Option<SceneMeshEntry> {
    let (z0, z1) = z_band(z)?;
    let tangent_len = tangent.x.hypot(tangent.y);
    if !center.is_finite()
        || !tangent.is_finite()
        || !tangent_len.is_finite()
        || tangent_len <= f64::EPSILON
        || !length.is_finite()
        || length <= 0.0
        || !width.is_finite()
        || width <= 0.0
    {
        return None;
    }
    let (tx, ty) = (tangent.x / tangent_len, tangent.y / tangent_len);
    let (nx, ny) = (-ty, tx);
    let corner = |along: f64, across: f64, z: f32| {
        [
            (center.x + tx * along + nx * across) as f32,
            (center.y + ty * along + ny * across) as f32,
            z,
        ]
    };
    let (hl, hw) = (length / 2.0, width / 2.0);
    let c = [
        corner(-hl, -hw, z0),
        corner(hl, -hw, z0),
        corner(hl, hw, z0),
        corner(-hl, hw, z0),
        corner(-hl, -hw, z1),
        corner(hl, -hw, z1),
        corner(hl, hw, z1),
        corner(-hl, hw, z1),
    ];
    let (mut positions, mut normals) = (Vec::new(), Vec::new());
    push_triangle(&mut positions, &mut normals, c[0], c[2], c[1]);
    push_triangle(&mut positions, &mut normals, c[0], c[3], c[2]);
    push_triangle(&mut positions, &mut normals, c[4], c[5], c[6]);
    push_triangle(&mut positions, &mut normals, c[4], c[6], c[7]);
    push_quad(&mut positions, &mut normals, c[0], c[1], c[5], c[4]);
    push_quad(&mut positions, &mut normals, c[1], c[2], c[6], c[5]);
    push_quad(&mut positions, &mut normals, c[2], c[3], c[7], c[6]);
    push_quad(&mut positions, &mut normals, c[3], c[0], c[4], c[7]);
    proxy_entry(id, positions, normals, None)
}

/// Sides of the boss-cylinder proxy, matching the compiler's mount tessellation.
pub(super) const BOSS_PROXY_SEGMENTS: usize = 32;

/// Boss-cylinder proxy (32-gon) centred at `center` over `z` — the mount /
/// tray-standoff stand-in. `hole_radius` adds screw-hole ring line loops on
/// both caps (visual only; the proxy cap stays solid). Authored in place at
/// the gesture-start pose; pose thereafter with `live_translation_matrix`.
#[must_use]
pub(crate) fn boss_cylinder_proxy(
    id: &str,
    center: Vec2,
    radius: f64,
    z: (f64, f64),
    hole_radius: Option<f64>,
) -> Option<SceneMeshEntry> {
    let (z0, z1) = z_band(z)?;
    if !center.is_finite() || !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    if let Some(hole) = hole_radius
        && (!hole.is_finite() || hole <= 0.0 || hole >= radius)
    {
        return None;
    }
    let ring = |r: f64, z: f32| {
        (0..BOSS_PROXY_SEGMENTS)
            .map(|i| {
                let angle = i as f64 * std::f64::consts::TAU / BOSS_PROXY_SEGMENTS as f64;
                [
                    (center.x + r * angle.cos()) as f32,
                    (center.y + r * angle.sin()) as f32,
                    z,
                ]
            })
            .collect::<Vec<_>>()
    };
    let (bottom, top) = (ring(radius, z0), ring(radius, z1));
    let (center_bottom, center_top) = (
        [center.x as f32, center.y as f32, z0],
        [center.x as f32, center.y as f32, z1],
    );
    let (mut positions, mut normals) = (Vec::new(), Vec::new());
    for i in 0..BOSS_PROXY_SEGMENTS {
        let j = (i + 1) % BOSS_PROXY_SEGMENTS;
        push_quad(
            &mut positions,
            &mut normals,
            bottom[i],
            bottom[j],
            top[j],
            top[i],
        );
        push_triangle(&mut positions, &mut normals, center_top, top[i], top[j]);
        push_triangle(
            &mut positions,
            &mut normals,
            center_bottom,
            bottom[j],
            bottom[i],
        );
    }
    let lines = hole_radius.map(|hole| {
        let mut lines = Vec::new();
        for cap in [ring(hole, z0), ring(hole, z1)] {
            for i in 0..BOSS_PROXY_SEGMENTS {
                let j = (i + 1) % BOSS_PROXY_SEGMENTS;
                lines.extend_from_slice(&cap[i]);
                lines.extend_from_slice(&cap[j]);
            }
        }
        lines
    });
    proxy_entry(id, positions, normals, lines)
}

/// Prism over a convex `ring` — the magnet rail land and channel stand-ins,
/// whose footprints are rectangles or hulls. `None` for degenerate or
/// non-finite input.
#[must_use]
pub(crate) fn convex_prism_proxy(id: &str, ring: &[Vec2], z: (f64, f64)) -> Option<SceneMeshEntry> {
    let (z0, z1) = z_band(z)?;
    let area = polygon_signed_area(ring);
    if ring.len() < 3 || area == 0.0 || !area.is_finite() || !ring.iter().all(|p| p.is_finite()) {
        return None;
    }
    let at = |p: Vec2, z: f32| [p.x as f32, p.y as f32, z];
    let mut ccw = ring.to_vec();
    if area < 0.0 {
        ccw.reverse();
    }
    let (mut positions, mut normals) = (Vec::new(), Vec::new());
    for i in 0..ccw.len() {
        let (a, b) = (ccw[i], ccw[(i + 1) % ccw.len()]);
        push_quad(
            &mut positions,
            &mut normals,
            at(a, z0),
            at(b, z0),
            at(b, z1),
            at(a, z1),
        );
    }
    for pair in ccw[1..].windows(2) {
        let (first, a, b) = (ccw[0], pair[0], pair[1]);
        push_triangle(
            &mut positions,
            &mut normals,
            at(first, z1),
            at(a, z1),
            at(b, z1),
        );
        push_triangle(
            &mut positions,
            &mut normals,
            at(first, z0),
            at(b, z0),
            at(a, z0),
        );
    }
    proxy_entry(id, positions, normals, None)
}
