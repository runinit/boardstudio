//! Pads and the courtyard envelope measured from generated forms.
use std::f64::consts::{PI, TAU};

use boardstudio_contracts::MAX_COORDINATE_MM;
use serde::Serialize;

use crate::error::{GeneratorError, Result};
use crate::number::{cos, hypot, js_to_number, radians, sin};
use crate::sexpr::{Expr, child, children, scalar_error};
use crate::types::{Pad, PadShape, Side, Vec2};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Geometry {
    pub pads: Vec<Pad>,
    pub courtyard: Vec<Vec2>,
    #[serde(rename = "courtyardFallback")]
    pub courtyard_fallback: bool,
}

fn number(node: Option<&Expr>) -> Result<f64> {
    let value = match node {
        Some(Expr::Atom(text)) => js_to_number(text),
        _ => f64::NAN,
    };
    if value.is_finite() {
        Ok(value)
    } else {
        Err(GeneratorError::Geometry(
            "Invalid numeric Ergogen geometry".into(),
        ))
    }
}

fn value(node: Option<&Expr>) -> Result<&str> {
    node.ok_or_else(scalar_error)?.value()
}

fn is_atom(node: Option<&Expr>, text: &str) -> bool {
    matches!(node, Some(Expr::Atom(atom)) if atom == text)
}

/// A point in KiCad's downward Y, flipped to the document's upward Y.
fn point(node: &[Expr]) -> Result<Vec2> {
    Ok(Vec2 {
        x: number(node.get(1))?,
        y: -number(node.get(2))?,
    })
}

fn is_footprint(form: &Expr) -> Option<&[Expr]> {
    let items = form.as_list()?;
    matches!(items.first(), Some(Expr::Atom(head)) if head == "footprint" || head == "module")
        .then_some(items)
}

const GRAPHICS: [&str; 5] = ["fp_line", "fp_rect", "fp_poly", "fp_circle", "fp_arc"];

/// Largest circle tessellation this projection will allocate. The radius bound
/// below already keeps real tessellations near ~22k vertices; this cap is
/// defense in depth so allocation is always bounded.
const MAX_CIRCLE_VERTICES: usize = 65_536;

fn layer_matches(layer: &str) -> bool {
    let Some((side, rest)) = layer.split_once('.') else {
        return false;
    };
    matches!(side, "F" | "B") && matches!(rest, "CrtYd" | "Fab" | "SilkS")
}

/// Measure pads and the outline envelope. Courtyard graphics win when present;
/// otherwise physical fab/silkscreen graphics and rotated pad extents bound it.
pub fn geometry(forms: &[Expr]) -> Result<Geometry> {
    let mut pads: Vec<Pad> = Vec::new();
    let mut courtyard_points: Vec<Vec2> = Vec::new();
    let mut body_points: Vec<Vec2> = Vec::new();
    let mut courtyard_segments_front: Vec<(Vec2, Vec2)> = Vec::new();
    let mut courtyard_segments_back: Vec<(Vec2, Vec2)> = Vec::new();
    let mut courtyard_polygons: Vec<Vec<Vec2>> = Vec::new();
    for footprint in forms.iter().filter_map(is_footprint) {
        for item in children(footprint, "pad") {
            let (Some(at), Some(size)) = (child(item, "at"), child(item, "size")) else {
                return Err(GeneratorError::Geometry(
                    "Ergogen pad is missing position or size".into(),
                ));
            };
            let drill = child(item, "drill");
            let layers = child(item, "layers");
            let rotation = match at.get(3) {
                None => 0.0,
                Some(_) => -number(at.get(3))?,
            };
            let angle = radians(rotation);
            let hx = number(size.get(1))? / 2.0;
            let hy = number(size.get(2))? / 2.0;
            for (x, y) in [(-hx, -hy), (hx, -hy), (hx, hy), (-hx, hy)] {
                body_points.push(Vec2 {
                    x: number(at.get(1))? + x * cos(angle) - y * sin(angle),
                    y: -number(at.get(2))? - x * sin(angle) - y * cos(angle),
                });
            }
            let pad_number = value(item.get(1))?.to_owned();
            let at_point = point(at)?;
            let size_value = Vec2 {
                x: number(size.get(1))?,
                y: number(size.get(2))?,
            };
            let shape = match item.get(3) {
                Some(Expr::Atom(text)) => match text.as_str() {
                    "circle" => PadShape::Circle,
                    "oval" => PadShape::Oval,
                    "roundrect" => PadShape::Roundrect,
                    _ => PadShape::Rect,
                },
                _ => PadShape::Rect,
            };
            let drill_size = match drill {
                None => None,
                Some(drill) if is_atom(drill.get(1), "oval") => {
                    Some(number(drill.get(2))?.min(number(drill.get(3))?))
                }
                Some(drill) => Some(number(drill.get(1))?),
            };
            let has_layer = |name: &str| {
                layers.is_some_and(|items| items.iter().any(|entry| is_atom(Some(entry), name)))
            };
            pads.push(Pad {
                id: format!("pad-{}", pads.len()),
                number: pad_number,
                at: at_point,
                size: size_value,
                shape,
                drill: drill_size,
                plated: is_atom(item.get(2), "np_thru_hole").then_some(false),
                side: (has_layer("B.Cu") && !has_layer("F.Cu")).then_some(Side::Back),
                rotation: at.get(3).map(|_| rotation),
                net_id: None,
            });
        }
        for item in footprint.iter().skip(1).filter_map(Expr::as_list) {
            let graphic = match item.first() {
                Some(Expr::Atom(name)) => name.as_str(),
                _ => "",
            };
            if !GRAPHICS.contains(&graphic) {
                continue;
            }
            let layer = value(child(item, "layer").and_then(|layer| layer.get(1)))?;
            if !layer_matches(layer) {
                continue;
            }
            let courtyard_graphic = layer.ends_with("CrtYd");
            let destination = if courtyard_graphic {
                &mut courtyard_points
            } else {
                &mut body_points
            };
            if graphic == "fp_circle"
                && courtyard_graphic
                && let (Some(center), Some(end)) = (child(item, "center"), child(item, "end"))
            {
                let center = point(center)?;
                let end = point(end)?;
                let radius = hypot(end.x - center.x, end.y - center.y);
                if radius > MAX_COORDINATE_MM {
                    return Err(GeneratorError::Geometry(
                        "Courtyard circle radius exceeds the supported range".into(),
                    ));
                }
                let half_step = libm::acos(radius / (radius + 0.01));
                if radius > 0.0 && half_step > 0.0 {
                    let count = (PI / half_step).ceil().max(12.0) as usize;
                    if count > MAX_CIRCLE_VERTICES {
                        return Err(GeneratorError::Geometry(
                            "Courtyard circle tessellation exceeds the supported vertex count"
                                .into(),
                        ));
                    }
                    let vertex_radius = radius / cos(PI / count as f64);
                    let polygon: Vec<_> = (0..count)
                        .map(|index| {
                            let angle = index as f64 * TAU / count as f64;
                            Vec2 {
                                x: center.x + vertex_radius * cos(angle),
                                y: center.y + vertex_radius * sin(angle),
                            }
                        })
                        .collect();
                    // A circle repeated on both board faces has one outline.
                    if !courtyard_polygons.contains(&polygon) {
                        destination.extend(polygon.iter().copied());
                        courtyard_polygons.push(polygon);
                    }
                    continue;
                }
            }
            for name in ["start", "end", "center", "mid", "xy"] {
                for node in children(item, name) {
                    if node.len() >= 3 && !matches!(node[1], Expr::List(_)) {
                        destination.push(Vec2 {
                            x: number(node.get(1))?,
                            y: -number(node.get(2))?,
                        });
                    }
                }
            }
            for polygon in children(item, "pts") {
                let points = children(polygon, "xy")
                    .map(point)
                    .collect::<Result<Vec<_>>>()?;
                destination.extend(points.iter().copied());
                if courtyard_graphic && points.len() >= 3 {
                    courtyard_polygons.push(points);
                }
            }
            if graphic == "fp_rect"
                && let (Some(start), Some(end)) = (child(item, "start"), child(item, "end"))
            {
                let corner = |x: Option<&Expr>, y: Option<&Expr>| -> Result<Vec2> {
                    Ok(Vec2 {
                        x: number(x)?,
                        y: -number(y)?,
                    })
                };
                let rectangle = vec![
                    corner(start.get(1), start.get(2))?,
                    corner(end.get(1), start.get(2))?,
                    corner(end.get(1), end.get(2))?,
                    corner(start.get(1), end.get(2))?,
                ];
                destination.extend(rectangle.iter().copied());
                if courtyard_graphic {
                    courtyard_polygons.push(rectangle);
                }
            }
            if graphic == "fp_line"
                && courtyard_graphic
                && let (Some(start), Some(end)) = (child(item, "start"), child(item, "end"))
            {
                // Each face chains separately so touching front/back loops never merge.
                if layer.starts_with("F.") {
                    courtyard_segments_front.push((point(start)?, point(end)?));
                } else {
                    courtyard_segments_back.push((point(start)?, point(end)?));
                }
            }
        }
    }
    let mut closed = courtyard_polygons;
    let mut loops = join_segments(courtyard_segments_front);
    loops.extend(join_segments(courtyard_segments_back));
    // A line loop repeated on both faces is one outline; distinct loops still
    // combine into a conservative bounding box below. Rectangular duplicates
    // already combine exactly, so only collapse loops whose shape combining
    // would destroy.
    let mut unique_loops: Vec<Vec<Vec2>> = Vec::new();
    for ring in loops {
        if !is_bounds_exact(&ring) && unique_loops.iter().any(|known| same_ring(known, &ring)) {
            continue;
        }
        unique_loops.push(ring);
    }
    closed.extend(unique_loops);
    let has_closed = !closed.is_empty();
    let mut courtyard = match closed.len() {
        0 if courtyard_points.len() >= 3 => bounds(&courtyard_points),
        0 => bounds(&body_points),
        1 => closed.pop().unwrap_or_default(),
        _ => bounds(&closed.concat()),
    };
    if courtyard.len() < 3 {
        let extents: Vec<Vec2> = pads
            .iter()
            .flat_map(|pad| {
                let angle = radians(pad.rotation.unwrap_or(0.0));
                let (hx, hy) = (pad.size.x / 2.0, pad.size.y / 2.0);
                [(-hx, -hy), (hx, -hy), (hx, hy), (-hx, hy)].map(|(x, y)| Vec2 {
                    x: pad.at.x + x * cos(angle) - y * sin(angle),
                    y: pad.at.y + x * sin(angle) + y * cos(angle),
                })
            })
            .collect();
        courtyard = bounds(&extents);
    }
    Ok(Geometry {
        pads,
        courtyard,
        courtyard_fallback: !has_closed,
    })
}

/// Chain loose line segments into closed loops; open chains are dropped.
fn join_segments(source: Vec<(Vec2, Vec2)>) -> Vec<Vec<Vec2>> {
    let same = |a: Vec2, b: Vec2| hypot(a.x - b.x, a.y - b.y) < 0.03;
    let mut pending = source;
    let mut loops = Vec::new();
    while !pending.is_empty() {
        let first = pending.remove(0);
        let mut path = vec![first.0, first.1];
        while !pending.is_empty() && !same(path[path.len() - 1], path[0]) {
            let last = path[path.len() - 1];
            let Some(index) = pending
                .iter()
                .position(|(a, b)| same(*a, last) || same(*b, last))
            else {
                break;
            };
            let (a, b) = pending.remove(index);
            path.push(if same(a, last) { b } else { a });
        }
        if path.len() >= 4 && same(path[path.len() - 1], path[0]) {
            path.pop();
            loops.push(path);
        }
    }
    loops
}

/// Whether two rings trace the same loop, ignoring start vertex and direction.
fn same_ring(first: &[Vec2], second: &[Vec2]) -> bool {
    first.len() == second.len() && canonical_ring(first) == canonical_ring(second)
}

/// Whether a ring is exactly the four corners of its axis-aligned bounds, so
/// combining duplicates through [`bounds`] already preserves it precisely and
/// collapsing them would only rotate the vertex order.
fn is_bounds_exact(ring: &[Vec2]) -> bool {
    if ring.len() != 4 {
        return false;
    }
    let (mut min_x, mut max_x, mut min_y, mut max_y) = (
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
    );
    for point in ring {
        min_x = min_x.min(point.x);
        max_x = max_x.max(point.x);
        min_y = min_y.min(point.y);
        max_y = max_y.max(point.y);
    }
    let mut corners: Vec<(u64, u64)> = ring
        .iter()
        .map(|point| (point.x.to_bits(), point.y.to_bits()))
        .collect();
    corners.sort_unstable();
    let mut expected = [
        (min_x.to_bits(), min_y.to_bits()),
        (max_x.to_bits(), min_y.to_bits()),
        (max_x.to_bits(), max_y.to_bits()),
        (min_x.to_bits(), max_y.to_bits()),
    ];
    expected.sort_unstable();
    corners == expected
}

/// A ring rotated to start at its smallest vertex, in the smaller direction.
fn canonical_ring(ring: &[Vec2]) -> Vec<Vec2> {
    let order = |a: &Vec2, b: &Vec2| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y));
    let start = (0..ring.len())
        .min_by(|&a, &b| order(&ring[a], &ring[b]))
        .unwrap_or(0);
    let rotated: Vec<Vec2> = (0..ring.len())
        .map(|i| ring[(start + i) % ring.len()])
        .collect();
    if rotated.is_empty() {
        return rotated;
    }
    let mut reversed = vec![rotated[0]];
    reversed.extend(rotated[1..].iter().rev().copied());
    let first_difference = reversed
        .iter()
        .zip(rotated.iter())
        .map(|(a, b)| order(a, b))
        .find(|difference| *difference != std::cmp::Ordering::Equal);
    if first_difference == Some(std::cmp::Ordering::Less) {
        reversed
    } else {
        rotated
    }
}

/// The bounding rectangle, or nothing when it is thinner than 0.01 mm.
fn bounds(points: &[Vec2]) -> Vec<Vec2> {
    if points.is_empty() {
        return Vec::new();
    }
    let (mut min_x, mut max_x, mut min_y, mut max_y) = (
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
    );
    for point in points {
        min_x = min_x.min(point.x);
        max_x = max_x.max(point.x);
        min_y = min_y.min(point.y);
        max_y = max_y.max(point.y);
    }
    if max_x - min_x < 0.01 || max_y - min_y < 0.01 {
        return Vec::new();
    }
    vec![
        Vec2 { x: min_x, y: min_y },
        Vec2 { x: max_x, y: min_y },
        Vec2 { x: max_x, y: max_y },
        Vec2 { x: min_x, y: max_y },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sexpr::parse_forms;

    #[test]
    fn identical_front_and_back_line_loops_keep_their_contour() {
        let edges = [
            ("0 0", "2 0"),
            ("2 0", "2 1"),
            ("2 1", "1 1"),
            ("1 1", "1 2"),
            ("1 2", "0 2"),
            ("0 2", "0 0"),
        ];
        let mut source = String::from("(footprint \"test\"");
        for (a, b) in &edges {
            source.push_str(&format!(
                " (fp_line (start {a}) (end {b}) (layer \"F.CrtYd\"))"
            ));
        }
        // The same loop on the back face, shuffled and reversed.
        for (a, b) in edges.iter().rev() {
            source.push_str(&format!(
                " (fp_line (start {b}) (end {a}) (layer \"B.CrtYd\"))"
            ));
        }
        source.push(')');
        let forms = parse_forms(&source).expect("test forms parse");
        let measured = geometry(&forms).expect("geometry");
        assert!(!measured.courtyard_fallback);
        assert_eq!(measured.courtyard.len(), 6);
        let mut actual: Vec<(f64, f64)> = measured.courtyard.iter().map(|p| (p.x, p.y)).collect();
        actual.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        assert_eq!(
            actual,
            vec![
                (0.0, -2.0),
                (0.0, 0.0),
                (1.0, -2.0),
                (1.0, -1.0),
                (2.0, -1.0),
                (2.0, 0.0)
            ]
        );
    }

    #[test]
    fn huge_courtyard_circles_fail_cleanly_without_allocating() {
        for radius in ["1e12", "2e14"] {
            let forms = parse_forms(&format!(
                "(footprint \"test\" (fp_circle (center 0 0) (end {radius} 0) (layer \"F.CrtYd\")))"
            ))
            .expect("test forms parse");
            assert!(
                geometry(&forms).is_err(),
                "radius {radius} should exceed the supported range"
            );
        }
    }
}
