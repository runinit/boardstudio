//! Private port of the pinned React outline snap policy.
use boardstudio_model::model::Vec2;
#[path = "outline_grid_rounding.rs"]
mod grid_rounding;
use grid_rounding::{rounded, snap_to_grid};

#[derive(Clone, Debug, PartialEq)]
pub struct Guide {
    pub id: String,
    pub from: Vec2,
    pub direction: Vec2,
    pub label: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snap {
    pub at: Vec2,
    pub guides: Vec<Guide>,
}

#[derive(Clone, Copy)]
pub struct Context {
    pub anchor: Option<Vec2>,
    pub previous: Option<Vec2>,
    pub exclude: Option<Vec2>,
    pub neighbor: Option<Vec2>,
}

#[derive(Clone, Copy)]
pub struct Options {
    pub grid: Vec2,
    pub tolerance: f64,
    pub enabled: bool,
    pub free: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Origin {
    pub reference: String,
    pub center: Vec2,
    pub polygon: Vec<Vec2>,
}

pub fn snap_origin(point: Vec2, origins: &[Origin], tolerance: f64) -> Option<(Vec2, String)> {
    let mut best: Option<(Vec2, String)> = None;
    let mut nearest = tolerance;
    for origin in origins {
        let mut landmarks = Vec::with_capacity(1 + origin.polygon.len() * 2);
        landmarks.push(origin.center);
        landmarks.extend(origin.polygon.iter().copied());
        for index in 0..origin.polygon.len() {
            let a = origin.polygon[index];
            let b = origin.polygon[(index + 1) % origin.polygon.len()];
            landmarks.push(Vec2 {
                x: (a.x + b.x) / 2.0,
                y: (a.y + b.y) / 2.0,
            });
        }
        for to in landmarks {
            let next = distance(point, to);
            if next <= nearest {
                nearest = next;
                best = Some((
                    to,
                    format!("{} · origin / corner / midpoint", origin.reference),
                ));
            }
        }
    }
    best
}

/// The grid step: `fraction` of the pitch, or an absolute step in millimetres when negative.
pub fn grid_step(pitch: Vec2, fraction: f64) -> Option<Vec2> {
    if fraction == 0.0 {
        return None;
    }
    let step = |pitch: f64| {
        if fraction < 0.0 {
            -fraction
        } else {
            pitch * fraction
        }
        .max(0.001)
    };
    Some(Vec2 {
        x: step(pitch.x),
        y: step(pitch.y),
    })
}

pub fn convex_hull(mut points: Vec<Vec2>) -> Vec<Vec2> {
    points.sort_unstable_by(|a, b| a.x.total_cmp(&b.x).then_with(|| a.y.total_cmp(&b.y)));
    let cross = |a: Vec2, b: Vec2, c: Vec2| (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    let half = |ordered: &[Vec2]| {
        let mut hull = Vec::new();
        for point in ordered.iter().copied() {
            while hull.len() >= 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], point) <= 0.0
            {
                hull.pop();
            }
            hull.push(point);
        }
        hull.pop();
        hull
    };
    if points.len() < 2 {
        return points;
    }
    let lower = half(&points);
    points.reverse();
    let upper = half(&points);
    lower.into_iter().chain(upper).collect()
}

fn distance(a: Vec2, b: Vec2) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}

fn add(candidates: &mut Vec<Guide>, from: Vec2, direction: Vec2, label: &'static str) {
    let length = direction.x.hypot(direction.y);
    if length < 1.0e-8 {
        return;
    }
    let direction = Vec2 {
        x: direction.x / length,
        y: direction.y / length,
    };
    candidates.push(Guide {
        id: format!(
            "{label}/{}/{}/{}/{}",
            from.x, from.y, direction.x, direction.y
        ),
        from,
        direction,
        label,
    });
}

fn landmarks(candidates: &mut Vec<Guide>, point: Vec2, excluded: Option<Vec2>) {
    if excluded.is_some_and(|excluded| distance(point, excluded) < 1.0e-6) {
        return;
    }
    add(
        candidates,
        point,
        Vec2 { x: 0.0, y: 1.0 },
        "Vertical alignment",
    );
    add(
        candidates,
        point,
        Vec2 { x: 1.0, y: 0.0 },
        "Horizontal alignment",
    );
}

/// Screen-distance acquisition/release avoids zoom-dependent magnetic strength.
/// Snapping policy for authored outline points.
pub fn snap_outline_point(
    point: Vec2,
    context: Context,
    paths: &[Vec<Vec2>],
    options: Options,
    previous: Option<&Snap>,
) -> Snap {
    if options.free {
        return Snap {
            at: point,
            guides: Vec::new(),
        };
    }
    let mut at = snap_to_grid(point, options.grid);
    if !options.enabled {
        return Snap {
            at,
            guides: Vec::new(),
        };
    }
    let mut candidates = Vec::<Guide>::new();
    for path in paths {
        if path.len() < 2 {
            continue;
        }
        for index in 0..path.len() {
            let a = path[index];
            let b = path[(index + 1) % path.len()];
            landmarks(&mut candidates, a, context.exclude);
            let dx = b.x - a.x;
            let dy = b.y - a.y;
            let length = dx * dx + dy * dy;
            if length == 0.0 {
                continue;
            }
            if context.exclude.is_some_and(|excluded| {
                distance(a, excluded) < 1.0e-6 || distance(b, excluded) < 1.0e-6
            }) {
                continue;
            }
            let t = ((point.x - a.x) * dx + (point.y - a.y) * dy) / length;
            if (0.0..=1.0).contains(&t) && distance(a, b) > options.tolerance * 2.0 {
                add(&mut candidates, a, Vec2 { x: dx, y: dy }, "On edge");
            }
            if let Some(anchor) = context.anchor {
                let k = ((anchor.x - a.x) * dx + (anchor.y - a.y) * dy) / length;
                if (-1.0e-6..=1.0 + 1.0e-6).contains(&k)
                    && distance(
                        anchor,
                        Vec2 {
                            x: a.x + k * dx,
                            y: a.y + k * dy,
                        },
                    ) < 0.002
                {
                    add(&mut candidates, anchor, Vec2 { x: dx, y: dy }, "Collinear");
                    add(
                        &mut candidates,
                        anchor,
                        Vec2 { x: -dy, y: dx },
                        "Perpendicular",
                    );
                }
            }
        }
    }
    if let Some(anchor) = context.anchor {
        landmarks(&mut candidates, anchor, context.exclude);
    }
    if let Some(neighbor) = context.neighbor {
        landmarks(&mut candidates, neighbor, context.exclude);
        if let Some(excluded) = context.exclude {
            let d = Vec2 {
                x: excluded.x - neighbor.x,
                y: excluded.y - neighbor.y,
            };
            add(&mut candidates, neighbor, d, "Collinear");
            add(
                &mut candidates,
                neighbor,
                Vec2 { x: -d.y, y: d.x },
                "Perpendicular",
            );
        }
    }
    if let (Some(anchor), Some(previous_point)) = (context.anchor, context.previous) {
        let d = Vec2 {
            x: anchor.x - previous_point.x,
            y: anchor.y - previous_point.y,
        };
        add(&mut candidates, anchor, d, "Collinear");
        add(
            &mut candidates,
            anchor,
            Vec2 { x: -d.y, y: d.x },
            "Perpendicular",
        );
    }
    let projection = |guide: &Guide| {
        let t = (point.x - guide.from.x) * guide.direction.x
            + (point.y - guide.from.y) * guide.direction.y;
        Vec2 {
            x: guide.from.x + t * guide.direction.x,
            y: guide.from.y + t * guide.direction.y,
        }
    };
    let mut ranked = candidates
        .into_iter()
        .filter_map(|guide| {
            let projected = projection(&guide);
            let d = distance(point, projected);
            let held = previous
                .is_some_and(|last| last.guides.iter().any(|candidate| candidate.id == guide.id));
            (d <= options.tolerance * if held { 1.8 } else { 1.0 })
                .then_some((guide, projected, d, held))
        })
        .collect::<Vec<_>>();
    ranked.sort_unstable_by(|a, b| {
        b.3.cmp(&a.3)
            .then_with(|| a.2.total_cmp(&b.2))
            .then_with(|| a.0.id.cmp(&b.0.id))
    });
    let Some((first, projected, _, _)) = ranked.first() else {
        return Snap {
            at,
            guides: Vec::new(),
        };
    };
    let first = first.clone();
    let grid_at = at;
    let second = ranked.iter().find(|(guide, _, _, _)| {
        (first.direction.x * guide.direction.y - first.direction.y * guide.direction.x).abs() > 0.1
    });
    let mut guides = vec![first.clone()];
    at = *projected;
    if first.direction.x.abs() < 1.0e-6 {
        at.y = grid_at.y;
    } else if first.direction.y.abs() < 1.0e-6 {
        at.x = grid_at.x;
    }
    if let Some((second, _, _, _)) = second {
        let denominator =
            first.direction.x * second.direction.y - first.direction.y * second.direction.x;
        let t = ((second.from.x - first.from.x) * second.direction.y
            - (second.from.y - first.from.y) * second.direction.x)
            / denominator;
        let intersection = Vec2 {
            x: first.from.x + t * first.direction.x,
            y: first.from.y + t * first.direction.y,
        };
        if distance(intersection, point) <= options.tolerance * 2.6 {
            at = intersection;
            guides.push(second.clone());
        }
    }
    Snap {
        at: Vec2 {
            x: rounded(at.x),
            y: rounded(at.y),
        },
        guides,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f64, y: f64) -> Vec2 {
        Vec2 { x, y }
    }

    fn square() -> Vec<Vec2> {
        vec![at(0.0, 0.0), at(10.0, 0.0), at(10.0, 10.0), at(0.0, 10.0)]
    }

    fn none() -> Context {
        Context {
            anchor: None,
            previous: None,
            exclude: None,
            neighbor: None,
        }
    }

    fn options(tolerance: f64) -> Options {
        Options {
            grid: at(1.0, 1.0),
            tolerance,
            enabled: true,
            free: false,
        }
    }

    #[test]
    fn origin_snapping_picks_the_nearest_center_corner_or_midpoint_within_tolerance() {
        let origins = [Origin {
            reference: "U1".into(),
            center: at(5.0, 5.0),
            polygon: square(),
        }];
        for (point, expected) in [
            (at(5.2, 4.9), Some(at(5.0, 5.0))),
            (at(9.8, 0.3), Some(at(10.0, 0.0))),
            (at(5.1, 0.2), Some(at(5.0, 0.0))),
            (at(2.5, 2.5), None),
        ] {
            let snapped = snap_origin(point, &origins, 1.0);
            assert_eq!(snapped.as_ref().map(|(at, _)| *at), expected, "{point:?}");
            if let Some((_, label)) = snapped {
                assert!(label.contains("U1"), "{label}");
            }
        }
        assert!(snap_origin(at(5.0, 5.0), &[], 1.0).is_none());
    }

    #[test]
    fn convex_hull_drops_interior_and_collinear_points() {
        let hull = convex_hull(vec![
            at(0.0, 0.0),
            at(2.0, 0.0),
            at(2.0, 2.0),
            at(0.0, 2.0),
            at(1.0, 1.0),
            at(1.0, 0.0),
        ]);
        let mut corners = hull.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>();
        corners.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
        assert_eq!(corners, [(0.0, 0.0), (0.0, 2.0), (2.0, 0.0), (2.0, 2.0)]);
        assert_eq!(convex_hull(vec![at(3.0, 4.0)]), [at(3.0, 4.0)]);
        assert!(convex_hull(Vec::new()).is_empty());
    }

    #[test]
    fn free_and_disabled_snapping_skip_guides_and_only_the_grid_applies() {
        let paths = [square()];
        let point = at(3.2, 0.1);
        let free = Options {
            free: true,
            ..options(0.5)
        };
        assert_eq!(
            snap_outline_point(point, none(), &paths, free, None),
            Snap {
                at: point,
                guides: vec![]
            }
        );
        let disabled = Options {
            enabled: false,
            ..options(0.5)
        };
        assert_eq!(
            snap_outline_point(point, none(), &paths, disabled, None),
            Snap {
                at: at(3.0, 0.0),
                guides: vec![]
            }
        );
        // No guide in reach: the grid position stands.
        assert_eq!(
            snap_outline_point(at(4.4, 4.6), none(), &paths, options(0.5), None),
            Snap {
                at: at(4.0, 5.0),
                guides: vec![]
            }
        );
    }

    #[test]
    fn guides_pull_onto_edges_and_intersect_at_corners_and_held_guides_release_late() {
        let paths = [square()];
        // Near the bottom edge: the guide fixes y while the grid keeps x.
        let edge = snap_outline_point(at(3.2, 0.1), none(), &paths, options(0.5), None);
        assert_eq!(edge.at, at(3.0, 0.0));
        assert_eq!(edge.guides.len(), 1);
        assert!(edge.guides[0].label.contains("alignment"));

        // Near a corner two crossing guides intersect on the vertex.
        let corner = snap_outline_point(at(0.2, 0.1), none(), &paths, options(0.5), None);
        assert_eq!(corner.at, at(0.0, 0.0));
        assert_eq!(corner.guides.len(), 2);

        // Hysteresis: 0.7 mm off is out of reach to acquire but within reach to keep.
        let far = at(3.2, 0.7);
        let acquired = snap_outline_point(far, none(), &paths, options(0.5), None);
        assert!(acquired.guides.is_empty());
        assert_eq!(acquired.at, at(3.0, 1.0));
        let held = snap_outline_point(far, none(), &paths, options(0.5), Some(&edge));
        assert_eq!(held.at, at(3.0, 0.0));
        assert_eq!(held.guides.first(), edge.guides.first());
    }

    #[test]
    fn grid_step_is_a_pitch_fraction_or_absolute_millimetres() {
        let pitch = Vec2 { x: 19.0, y: 18.0 };
        assert_eq!(grid_step(pitch, 0.0), None);
        assert_eq!(grid_step(pitch, 0.5), Some(Vec2 { x: 9.5, y: 9.0 }));
        assert_eq!(grid_step(pitch, -0.25), Some(Vec2 { x: 0.25, y: 0.25 }));
    }
}
