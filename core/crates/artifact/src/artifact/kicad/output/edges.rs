use super::*;
use crate::geometry2d::{add, distance, sub};
use crate::matrix::{layout::evaluated_part_pose, splay::rotate};
use boardstudio_core_kernel::{geometry, outline_controls, outline_versions};
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

const FIT_MM: f64 = 0.001;
const MIN_CHORDS: usize = 4;

#[derive(Clone, Copy)]
struct Arc {
    center: Vec2,
    radius: f64,
    first: f64,
    sweep: f64,
}

impl Arc {
    fn through(a: Vec2, b: Vec2, c: Vec2) -> Option<Self> {
        // Solve in a local frame so small features far from the origin keep their precision.
        let (center, first, sweep, radius) =
            sexpr::three_point_arc(Vec2::default(), sub(b, a), sub(c, a), 1e-12)?;
        Some(Self {
            center: add(a, center),
            radius,
            first,
            sweep,
        })
    }

    fn midpoint(self) -> Vec2 {
        let (sin, cos) = (self.first + self.sweep / 2.0).sin_cos();
        add(
            self.center,
            Vec2 {
                x: self.radius * cos,
                y: self.radius * sin,
            },
        )
    }

    fn progress(self, point: Vec2) -> f64 {
        let p = sub(point, self.center);
        ((p.y.atan2(p.x) - self.first) * self.sweep.signum()).rem_euclid(std::f64::consts::TAU)
    }

    fn matches(self, points: &[Vec2]) -> bool {
        // Reject straight-edged polygons (hexagons, octagons, chamfered squares)
        // whose vertices happen to lie on a circle by enforcing that every chord's
        // sagitta stays within the tessellation chord-error budget.
        const MAX_SAGITTA_MM: f64 = 0.055;
        let mut previous = 0.0;
        for &point in &points[1..points.len() - 1] {
            let progress = self.progress(point);
            if !(progress > previous
                && progress < self.sweep.abs()
                && (distance(point, self.center) - self.radius).abs() <= FIT_MM)
            {
                return false;
            }
            let delta = progress - previous;
            let sagitta = self.radius * (1.0 - (delta * 0.5).cos());
            if sagitta > MAX_SAGITTA_MM {
                return false;
            }
            previous = progress;
        }
        let final_delta = self.sweep.abs() - previous;
        let final_sagitta = self.radius * (1.0 - (final_delta * 0.5).cos());
        final_sagitta <= MAX_SAGITTA_MM
    }
}

fn rounded_rect_arcs(doc: &ProjectDoc, board: &Board) -> Vec<[Vec2; 3]> {
    let mut arcs = Vec::new();
    for feature in outline_versions::features(doc, board) {
        let OutlineFeature::Rect {
            center,
            size,
            radius,
            rotation,
            anchor_part_id,
            ..
        } = feature
        else {
            continue;
        };
        let radius = radius.min(size.x / 2.0).min(size.y / 2.0);
        if radius <= 0.0 {
            continue;
        }
        let anchor = anchor_part_id
            .as_ref()
            .and_then(|id| doc.parts.iter().find(|part| &part.id == id))
            .map(|part| (evaluated_part_pose(doc, part), part.side.clone()));
        for (corner, sx, sy) in [
            (0, 1.0, 1.0),
            (1, -1.0, 1.0),
            (2, -1.0, -1.0),
            (3, 1.0, -1.0),
        ] {
            let support = add(
                center,
                Vec2 {
                    x: sx * (size.x / 2.0 - radius),
                    y: sy * (size.y / 2.0 - radius),
                },
            );
            arcs.push([0.0, FRAC_PI_4, FRAC_PI_2].map(|offset| {
                let (sin, cos) = (f64::from(corner) * FRAC_PI_2 + offset).sin_cos();
                let point = add(
                    support,
                    Vec2 {
                        x: radius * cos,
                        y: radius * sin,
                    },
                );
                let point = rotate(point, rotation.unwrap_or_default(), center);
                match &anchor {
                    Some((pose, side)) => outline_controls::world(point, pose, side.clone()),
                    None => point,
                }
            }));
        }
    }
    arcs
}

/// Match both tangent endpoints before using a nominal corner. This also
/// recovers small rounded rectangles whose tessellation contains a single chord.
fn authored_corner(points: &[Vec2], corners: &[[Vec2; 3]]) -> Option<(usize, Vec2)> {
    corners.iter().find_map(|&[a, mid, b]| {
        let (start, end) = if distance(points[0], a) <= FIT_MM {
            (a, b)
        } else {
            (b, a)
        };
        if distance(points[0], start) > FIT_MM {
            return None;
        }
        let nominal = Arc::through(start, mid, end)?;
        let count = points[1..].iter().position(|&p| {
            distance(p, end) <= FIT_MM
                || (distance(p, nominal.center) - nominal.radius).abs() > FIT_MM
        })? + 1;
        if distance(points[count], end) > FIT_MM {
            return None;
        }
        let fitted = Arc::through(points[0], mid, points[count])?;
        fitted
            .matches(&points[..=count])
            .then_some((count, fitted.midpoint()))
    })
}

fn fit(points: &[Vec2]) -> Option<Arc> {
    let last = points.len() - 1;
    let arc = Arc::through(points[0], points[last / 2], points[last])?;
    arc.matches(points).then_some(arc)
}

fn fitted_run(points: &[Vec2], before: Vec2, after: Vec2) -> Option<(usize, Vec2)> {
    let last = points.len() - 1;
    // Grow the fit geometrically and refit over the wider span. This keeps
    // rounded grid samples near the beginning from setting the radius for a long run.
    let mut count = MIN_CHORDS;
    if last >= count
        && let Some(mut arc) = fit(&points[..=count])
    {
        let mut upper = last;
        while count < upper {
            let next = (count * 2).min(upper);
            if let Some(candidate) = fit(&points[..=next]) {
                count = next;
                arc = candidate;
            } else {
                upper = next - 1;
                break;
            }
        }
        while count < upper {
            let next = (count + upper).div_ceil(2);
            if let Some(candidate) = fit(&points[..=next]) {
                count = next;
                arc = candidate;
            } else {
                upper = next - 1;
            }
        }
        return Some((count, arc.midpoint()));
    }
    // A two- or three-chord fillet needs independent tangent evidence.
    (2..=3.min(last)).rev().find_map(|count| {
        let arc = fit(&points[..=count])?;
        let end = points[count];
        let next = points.get(count + 1).copied().unwrap_or(after);
        let tangent = |joint, outside| {
            let radial = sub(joint, arc.center);
            let line = sub(outside, joint);
            (radial.x * line.x + radial.y * line.y).abs()
                <= 2.0 * FIT_MM * distance(joint, outside).max(arc.radius)
        };
        (tangent(points[0], before) && tangent(end, next)).then_some((count, arc.midpoint()))
    })
}

fn contour_arcs(points: &[Vec2], corners: &[[Vec2; 3]]) -> Vec<(usize, usize, Option<Vec2>)> {
    let len = points.len();
    let doubled: Vec<_> = points.iter().copied().cycle().take(2 * len + 1).collect();
    // A fully circular contour has no line/arc junction at which to start.
    // Split it at two existing vertices so KiCad gets two nondegenerate arcs.
    let half = len / 2;
    if len >= 6
        && let (Some(a), Some(b)) = (fit(&doubled[..=half]), fit(&doubled[half..=len]))
        && distance(a.center, b.center) <= 2.0 * FIT_MM
        && a.sweep.signum() == b.sweep.signum()
        && (a.sweep.abs() + b.sweep.abs() - 2.0 * PI).abs() <= 0.01
    {
        return vec![(0, half, Some(a.midpoint())), (half, 0, Some(b.midpoint()))];
    }
    let fit_run = |index: usize, limit: usize| {
        let window = &doubled[index..=limit.min(index + len - 1)];
        let before = points[(index + len - 1) % len];
        let after = points[(index + window.len()) % len];
        fitted_run(window, before, after)
    };
    let authored: Vec<_> = (0..len)
        .filter_map(|i| authored_corner(&doubled[i..i + len], corners).map(|arc| (i, arc)))
        .collect();
    // Start at a circular run boundary so an arc can cross the input seam.
    let seam = authored
        .first()
        .map(|&(index, _)| index)
        .or_else(|| {
            (0..len).find_map(|i| fit_run(i, i + len - 1).map(|(count, _)| (i + count) % len))
        })
        .unwrap_or(0);
    // Keep a fallback fit from swallowing the start of a known circular arc.
    let mut authored = authored.into_iter().peekable();
    let mut index = seam;
    let mut segments = Vec::new();
    while index < seam + len {
        while authored.peek().is_some_and(|&(start, _)| start < index) {
            authored.next();
        }
        let next = authored.peek().map_or(seam + len, |&(start, _)| start);
        let arc = if index == next {
            authored.next().map(|(_, arc)| arc)
        } else {
            fit_run(index, next)
        };
        let (count, mid) = arc.map_or((1, None), |(count, mid)| (count, Some(mid)));
        segments.push((index % len, (index + count) % len, mid));
        index += count;
    }
    segments
}

pub(super) fn edge_forms(
    contours: &[Contour],
    doc: &ProjectDoc,
    board: &Board,
) -> Result<Vec<String>, ArtifactError> {
    let exact_contours = geometry::fabrication_board_contours(doc, board, contours);
    let contours = exact_contours.as_deref().unwrap_or(contours);
    let mut corners = rounded_rect_arcs(doc, board);
    corners.extend(geometry::pcb_feature_arcs(doc, board));
    let mut vertices = BTreeSet::new();
    let mut forms = Vec::new();
    let width = num(EDGE_WIDTH)?;
    for (contour_index, contour) in contours.iter().enumerate() {
        let mut encoded = contour
            .points
            .iter()
            .map(|&p| Ok((p, xy(p)?)))
            .collect::<Result<Vec<_>, ArtifactError>>()?;
        // Compare at the precision KiCad receives, including the closing chord.
        encoded.dedup_by(|a, b| a.1 == b.1);
        if encoded.len() > 1 && encoded.first().map(|p| &p.1) == encoded.last().map(|p| &p.1) {
            encoded.pop();
        }
        let (points, coordinates): (Vec<_>, Vec<_>) = encoded.into_iter().unzip();
        if points.len() < 3 || coordinates.iter().any(|p| !vertices.insert(p.clone())) {
            return Err(validation(
                "Board outline has a degenerate loop or a repeated Edge.Cuts vertex",
            ));
        }
        for (start, end, midpoint) in contour_arcs(&points, &corners) {
            let uuid = uuid_text(&board.id, "edge", &format!("{contour_index}:{start}"))?;
            let (tag, mid) = match midpoint {
                Some(mid) => ("gr_arc", format!(" (mid {})", xy(mid)?)),
                None => ("gr_line", String::new()),
            };
            forms.push(render(&format!(
                "({tag} (start {}){mid} (end {}) (stroke (width {width}) (type solid)) (layer \"Edge.Cuts\") (uuid {uuid}))",
                coordinates[start], coordinates[end],
            ))?);
        }
    }
    Ok(forms)
}
