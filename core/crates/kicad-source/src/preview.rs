//! Read-only board projection. Original source remains the export authority.
use super::mechanical_extract::circular_arc_parameters;
use super::parsed_board::{BoardParseError, ParsedBoard};
use super::sexpr::{
    NumberError, arc_subdivision_count, atom, atom_at, chain_loop_from, child, children,
    decoded_text, field, head, is_back_layer, items, parse_finite, rect_corners, sample_arc,
};
use crate::geometry2d::{add, distance, polygon_within_contours, regular_polygon, rotate_point};
use crate::model::*;
use boardstudio_contracts::{polygon_contains, polygon_signed_area};
use kiutils_sexpr::Node;
use std::f64::consts::PI;

fn error(message: impl Into<String>) -> ArtifactError {
    ArtifactError::new(ArtifactErrorCode::ParseError, message)
}
fn value(n: &Node, i: usize) -> &str {
    atom_at(n, i).unwrap_or("")
}
/// A quoted text value decoded from the raw source, so control escapes agree with
/// the export instead of the CST's lossy generic unescaping.
fn decoded(source: &str, n: &Node, i: usize) -> String {
    items(n)
        .and_then(|v| v.get(i))
        .and_then(|item| decoded_text(source, item))
        .unwrap_or_default()
}
fn number(n: &Node, i: usize, fallback: f64) -> Result<f64, ArtifactError> {
    let s = value(n, i);
    if s.is_empty() {
        return Ok(fallback);
    }
    let v = parse_finite(s).map_err(|failure| match failure {
        NumberError::Invalid => error(format!("Invalid numeric board value: {s}")),
        NumberError::NonFinite => error("Board coordinate is outside preview limits"),
    })?;
    if v.abs() > 1e7 {
        return Err(error("Board coordinate is outside preview limits"));
    }
    Ok(v)
}
fn point(n: &Node) -> Result<Vec2, ArtifactError> {
    Ok(Vec2 {
        x: number(n, 1, 0.)?,
        y: -number(n, 2, 0.)?,
    })
}
fn xy(n: &Node, key: &str) -> Result<Vec2, ArtifactError> {
    child(n, key)
        .map(point)
        .unwrap_or(Ok(Vec2 { x: 0., y: 0. }))
}
fn scalar(n: &Node, key: &str, default: f64) -> Result<f64, ArtifactError> {
    child(n, key)
        .map(|n| number(n, 1, default))
        .unwrap_or(Ok(default))
}
fn pose(n: &Node) -> Result<Pose2, ArtifactError> {
    Ok(Pose2 {
        at: xy(n, "at")?,
        rotation: child(n, "at").map(|n| number(n, 3, 0.)).unwrap_or(Ok(0.))?,
    })
}
fn transform(p: Vec2, pose: &Pose2) -> Vec2 {
    let (s, c) = pose.rotation.to_radians().sin_cos();
    add(pose.at, rotate_point(p, s, c))
}
fn round_rect(size: Vec2, radius: f64) -> Vec<Vec2> {
    let r = radius.max(0.).min(size.x.min(size.y) / 2.);
    (0..4)
        .flat_map(|corner| {
            (0..17).map(move |i| {
                let t = (corner as f64 + i as f64 / 16.) * PI / 2.;
                let x = if corner == 0 || corner == 3 {
                    size.x / 2. - r
                } else {
                    -size.x / 2. + r
                };
                let y = if corner < 2 {
                    size.y / 2. - r
                } else {
                    -size.y / 2. + r
                };
                Vec2 {
                    x: x + r * t.cos(),
                    y: y + r * t.sin(),
                }
            })
        })
        .collect()
}
fn arc(n: &Node, is_outline: bool) -> Result<Vec<Vec2>, ArtifactError> {
    let required = |key| {
        child(n, key)
            .ok_or_else(|| error(format!("Arc needs {key}")))
            .and_then(point)
    };
    let a = required("start")?;
    let c = required("end")?;
    let mid = child(n, "mid").map(point).transpose()?;
    let degrees = child(n, "angle")
        .map(|angle| number(angle, 1, 0.))
        .transpose()?;
    if degrees.is_some_and(|degrees| degrees == 0. || degrees.abs() > 360.) {
        return Err(error("Invalid legacy board arc"));
    }
    let (o, start, sweep, radius) =
        circular_arc_parameters(a, mid, c, degrees).map_err(|failure| error(failure.message))?;
    let sample = |start, sweep: f64| {
        let steps = if is_outline {
            arc_subdivision_count(sweep, radius, OUTLINE_DEVIATION_MM, 2)
        } else {
            ((radius * sweep.abs() / 0.1).ceil() as usize).clamp(8, 2048)
        };
        sample_arc(o, start, sweep, radius, steps)
    };
    if let Some(mid) = mid {
        let middle = (mid.y - o.y).atan2(mid.x - o.x);
        let first_sweep =
            ((middle - start) * sweep.signum()).rem_euclid(std::f64::consts::TAU) * sweep.signum();
        let mut points = sample(start, first_sweep);
        // Keep all three source coordinates exactly, including the vertex that
        // selects the major/minor arc and its direction.
        points[0] = a;
        if let Some(last) = points.last_mut() {
            *last = mid;
        }
        let mut tail = sample(middle, sweep - first_sweep);
        if let Some(last) = tail.last_mut() {
            *last = c;
        }
        points.extend(tail.into_iter().skip(1));
        Ok(points)
    } else {
        let mut points = sample(start, sweep);
        points[0] = c;
        Ok(points)
    }
}

fn surface(layer: String, points: Vec<Vec2>, width: f64, filled: bool) -> PcbSurface {
    PcbSurface {
        layer,
        points,
        width,
        filled,
        text: String::new(),
        rotation: 0.,
        text_size: 1.,
    }
}
fn layers(n: &Node) -> Vec<String> {
    let ls = child(n, "layers").and_then(items).unwrap_or(&[]);
    let mut result = vec![];
    for l in ls.iter().skip(1).filter_map(atom) {
        match l {
            "*.Cu" => result.extend(["F.Cu".into(), "B.Cu".into()]),
            "*.Mask" => result.extend(["F.Mask".into(), "B.Mask".into()]),
            _ => result.push(l.into()),
        }
    }
    result
}
fn graphic(
    source: &str,
    n: &Node,
    placement: &Pose2,
    out: &mut PcbPreview,
    edges: &mut Vec<Vec<Vec2>>,
    allow_fabrication: bool,
) -> Result<(), ArtifactError> {
    let layer = child(n, "layer").map(|n| value(n, 1)).unwrap_or("");
    if !matches!(
        layer,
        "Edge.Cuts" | "F.SilkS" | "B.SilkS" | "F.Cu" | "B.Cu" | "F.Mask" | "B.Mask"
    ) && !(allow_fabrication && matches!(layer, "F.Fab" | "B.Fab"))
    {
        return Ok(());
    }
    let tag = head(n).unwrap_or("");
    let width = if let Some(stroke) = child(n, "stroke") {
        scalar(stroke, "width", 0.15)?
    } else {
        scalar(n, "width", 0.15)?
    };
    let filled = child(n, "fill").is_some_and(|n| value(n, 1) == "solid");
    let (pts, closed) = if let Some(outline) = graphic_outline(n, tag, layer == "Edge.Cuts")? {
        outline
    } else if tag.ends_with("_text") || tag == "property" {
        if items(n)
            .unwrap_or(&[])
            .iter()
            .any(|n| atom(n) == Some("hide"))
            || child(n, "hide").is_some_and(|n| value(n, 1) == "yes")
        {
            return Ok(());
        }
        // KiCad text may omit its angle before the optional unlocked flag.
        let at = if child(n, "at").is_some_and(|at| value(at, 3) == "unlocked") {
            Pose2 {
                at: xy(n, "at")?,
                rotation: 0.,
            }
        } else {
            pose(n)?
        };
        let text = if tag == "fp_text" || tag == "property" {
            decoded(source, n, 2)
        } else {
            decoded(source, n, 1)
        };
        let size = child(n, "effects")
            .and_then(|n| child(n, "font"))
            .and_then(|n| child(n, "size"))
            .map(|n| number(n, 1, 1.))
            .unwrap_or(Ok(1.))?;
        out.surfaces.push(PcbSurface {
            layer: layer.into(),
            points: vec![transform(at.at, placement)],
            width: 0.,
            filled: true,
            text,
            rotation: at.rotation,
            text_size: size,
        });
        return Ok(());
    } else {
        out.diagnostics
            .push(format!("Unsupported preview graphic: {tag} on {layer}"));
        return Ok(());
    };
    let mut pts: Vec<_> = pts.into_iter().map(|p| transform(p, placement)).collect();
    if closed && !pts.is_empty() {
        pts.push(pts[0]);
    }
    if layer == "Edge.Cuts" {
        edges.push(pts);
    } else {
        out.surfaces.push(surface(layer.into(), pts, width, filled));
    }
    Ok(())
}
pub(crate) const OUTLINE_DEVIATION_MM: f64 = 0.0005;

fn graphic_outline(
    n: &Node,
    tag: &str,
    is_outline: bool,
) -> Result<Option<(Vec<Vec2>, bool)>, ArtifactError> {
    let (points, closed) = if tag.ends_with("_line") || tag == "segment" {
        (vec![xy(n, "start")?, xy(n, "end")?], false)
    } else if tag.ends_with("_arc") || tag == "arc" {
        (arc(n, is_outline)?, false)
    } else if tag.ends_with("_circle") {
        let c = xy(n, "center")?;
        let r = distance(xy(n, "end")?, c);
        let steps = if is_outline {
            arc_subdivision_count(std::f64::consts::TAU, r, OUTLINE_DEVIATION_MM, 12)
        } else {
            64
        };
        (regular_polygon(c, r, r, steps, true), true)
    } else if tag.ends_with("_rect") {
        (rect_corners(xy(n, "start")?, xy(n, "end")?).to_vec(), true)
    } else if tag.ends_with("_poly") {
        let points = child(n, "pts")
            .map(|n| children(n, "xy").map(point).collect())
            .unwrap_or(Ok(vec![]))?;
        (points, true)
    } else {
        return Ok(None);
    };
    Ok(Some((points, closed)))
}

fn pad_outline(
    n: &Node,
    fp: &Pose2,
    diagnostics: &mut Vec<String>,
) -> Result<(Pose2, Vec<Vec2>), ArtifactError> {
    let shape = value(n, 3);
    let at = pose(n)?;
    let size = child(n, "size").ok_or_else(|| error("Pad has no size"))?;
    let size = Vec2 {
        x: number(size, 1, 0.)?,
        y: number(size, 2, 0.)?,
    };
    if size.x <= 0. || size.y <= 0. {
        return Err(error("Pad size must be positive"));
    }
    // KiCad pad angles are absolute; positions are footprint-local.
    let p = Pose2 {
        at: transform(at.at, fp),
        rotation: at.rotation,
    };
    let radius = match shape {
        "circle" | "oval" => size.x.min(size.y) / 2.,
        "roundrect" => size.x.min(size.y) * scalar(n, "roundrect_rratio", 0.25)?,
        _ => 0.,
    };
    let mut points = round_rect(size, radius);
    if shape == "custom" {
        if let Some(primitives) = child(n, "primitives") {
            for primitive in items(primitives).unwrap_or(&[]).iter().skip(1) {
                if head(primitive) == Some("gr_poly") {
                    points = child(primitive, "pts")
                        .map(|n| children(n, "xy").map(point).collect())
                        .unwrap_or(Ok(points))?;
                } else {
                    diagnostics.push("Custom pad primitive approximated by its anchor".into());
                }
            }
        }
    } else if !matches!(shape, "rect" | "roundrect" | "circle" | "oval") {
        diagnostics.push(format!("Pad shape {shape} approximated by rectangle"));
    }
    let points: Vec<_> = points.into_iter().map(|v| transform(v, &p)).collect();
    Ok((p, points))
}

fn pad(n: &Node, fp: &Pose2, out: &mut PcbPreview) -> Result<(), ArtifactError> {
    let kind = value(n, 2);
    let (p, points) = pad_outline(n, fp, &mut out.diagnostics)?;
    if kind != "np_thru_hole" {
        for layer in layers(n) {
            if layer.ends_with(".Cu") || layer.ends_with(".Mask") {
                out.surfaces.push(surface(layer, points.clone(), 0., true));
            }
        }
    }
    if let Some(drill) = child(n, "drill") {
        let oval = value(drill, 1) == "oval";
        let i = if oval { 2 } else { 1 };
        let x = number(drill, i, 0.)?;
        let y = if oval { number(drill, i + 1, x)? } else { x };
        if x > 0. && y > 0. {
            let offset = xy(drill, "offset")?;
            out.holes.push(
                round_rect(Vec2 { x, y }, x.min(y) / 2.)
                    .into_iter()
                    .map(|v| {
                        transform(
                            Vec2 {
                                x: v.x + offset.x,
                                y: v.y + offset.y,
                            },
                            &p,
                        )
                    })
                    .collect(),
            );
        }
    }
    Ok(())
}
fn xyz(n: &Node, key: &str, default: f64) -> Result<Vec3, ArtifactError> {
    let n = child(n, key).and_then(|n| child(n, "xyz"));
    match n {
        Some(n) => Ok(Vec3 {
            x: number(n, 1, default)?,
            y: number(n, 2, default)?,
            z: number(n, 3, default)?,
        }),
        None => Ok(Vec3 {
            x: default,
            y: default,
            z: default,
        }),
    }
}
fn contours(mut edges: Vec<Vec<Vec2>>) -> Result<Vec<Contour>, ArtifactError> {
    edges.retain(|p| p.len() > 1);
    let mut loops = vec![];
    while let Some(path) = edges.pop() {
        let mut path = chain_loop_from(path, &mut edges, 0.002)
            .ok_or_else(|| error("PCB outline is open; close Edge.Cuts in KiCad"))?;
        path.pop();
        if path.len() >= 3 {
            loops.push(path);
        }
    }
    Ok(loops
        .iter()
        .enumerate()
        .map(|(i, points)| Contour {
            points: points.clone(),
            hole: loops
                .iter()
                .enumerate()
                .filter(|(j, p)| *j != i && polygon_contains(p, points[0]))
                .count()
                % 2
                == 1,
        })
        .collect())
}
fn is_gasket_tab(node: &Node) -> bool {
    matches!(head(node), Some("footprint" | "module"))
        && matches!(value(node, 1), "BoardStudio:GasketTab" | "GasketTab")
}

pub(crate) fn gasket_tabs(root: &Node) -> impl Iterator<Item = &Node> {
    items(root)
        .into_iter()
        .flatten()
        .filter(|node| is_gasket_tab(node))
}

fn component_reference(node: &Node) -> Option<&str> {
    children(node, "property")
        .find(|n| value(n, 1) == "Reference")
        .or_else(|| children(node, "fp_text").find(|n| value(n, 1) == "reference"))
        .and_then(|n| atom_at(n, 2))
}

fn gasket_regions(tab: &Node, placement: &Pose2) -> Result<Vec<Vec<Vec2>>, ArtifactError> {
    let mut regions = Vec::new();
    for pad in children(tab, "pad") {
        regions.push(pad_outline(pad, placement, &mut Vec::new())?.1);
    }
    // Generated tabs may carry closed contact guides instead of KiCad pads.
    // A clearance courtyard can extend past the contact material around reliefs.
    for node in items(tab)
        .into_iter()
        .flatten()
        .filter(|node| matches!(field(node, "layer"), Some("F.Fab" | "B.Fab")))
    {
        if let Some((points, true)) = graphic_outline(node, head(node).unwrap_or(""), true)? {
            regions.push(
                points
                    .into_iter()
                    .map(|p| transform(p, placement))
                    .collect(),
            );
        }
    }
    if regions.is_empty() {
        for layer in ["F.CrtYd", "B.CrtYd"] {
            let mut edges = Vec::new();
            for node in items(tab)
                .into_iter()
                .flatten()
                .filter(|node| field(node, "layer") == Some(layer))
            {
                if let Some((mut points, closed)) =
                    graphic_outline(node, head(node).unwrap_or(""), true)?
                {
                    if closed && let Some(&first) = points.first() {
                        points.push(first);
                    }
                    edges.push(points);
                }
            }
            for ring in contours(edges)? {
                regions.push(
                    ring.points
                        .into_iter()
                        .map(|p| transform(p, placement))
                        .collect(),
                );
            }
        }
    }
    Ok(regions)
}

pub(crate) fn gasket_tab_diagnostics(root: &Node, contours: &[Contour]) -> Vec<String> {
    let mut tabs = gasket_tabs(root).peekable();
    if tabs.peek().is_none() {
        return Vec::new();
    }
    let outer: Vec<_> = contours.iter().filter(|contour| !contour.hole).collect();
    let main = outer.iter().copied().max_by(|a, b| {
        polygon_signed_area(&a.points)
            .abs()
            .total_cmp(&polygon_signed_area(&b.points).abs())
    });
    let other_parts: Vec<_> = items(root)
        .into_iter()
        .flatten()
        .filter(|n| matches!(head(n), Some("footprint" | "module")) && !is_gasket_tab(n))
        .filter_map(|n| pose(n).ok().map(|pose| pose.at))
        .collect();
    tabs.enumerate().filter_map(|(index, tab)| {
        let label = component_reference(tab)
            .map_or_else(|| format!("placement {}", index + 1), str::to_owned);
        let diagnostic = |reason: &str| {
            format!("BoardStudio:GasketTab {label} {reason}. In KiCad, place its contact region and inward root on the same connected PCB material inside Edge.Cuts.")
        };
        let Ok(placement) = pose(tab) else {
            return Some(diagnostic("has an invalid placement"));
        };
        let Ok(regions) = gasket_regions(tab, &placement) else {
            return Some(diagnostic("has invalid pad or courtyard geometry"));
        };
        if regions.is_empty() {
            return Some(diagnostic("needs a pad, closed contact guide, or closed courtyard to verify containment"));
        }

        // The tab's local +Y points out of the board. Its centerline must
        // overlap the body by 1 mm, with material on both sides of the seam.
        // Back-side KiCad graphics are already mirrored in the source.
        let neck = rect_corners(Vec2 { x: -0.001, y: -1.0 }, Vec2 { x: 0.001, y: 0.001 })
            .map(|p| transform(p, &placement));
        let Some(owner) = outer.iter().copied().filter(|ring| polygon_contains(&ring.points, neck[0]))
            .min_by(|a, b| polygon_signed_area(&a.points).abs().total_cmp(&polygon_signed_area(&b.points).abs()))
        else {
            return Some(diagnostic("floats outside Edge.Cuts or lacks inward root overlap"));
        };
        let is_main = main.is_some_and(|main| std::ptr::eq(main, owner));
        // A tab-only secondary island is detached. A secondary board half
        // with its own placed components may legitimately carry its own tabs.
        if !is_main && !other_parts.iter().any(|&point| polygon_contains(&owner.points, point)) {
            return Some(diagnostic("sits on a disconnected Edge.Cuts island"));
        }
        let contained = std::iter::once(neck.as_slice())
            .chain(regions.iter().map(Vec::as_slice))
            .all(|region| polygon_within_contours(region, std::slice::from_ref(owner))
                && polygon_within_contours(region, contours));
        (!contained).then(|| diagnostic("crosses Edge.Cuts or lacks a connected root neck"))
    }).collect()
}

pub fn board(source: &str, revision: u64) -> Result<PcbPreview, ArtifactError> {
    board_source(source, revision).map(|(preview, _)| preview)
}

fn check_board_size(source: &str) -> Result<(), ArtifactError> {
    if source.len() > 32 * 1024 * 1024 {
        return Err(error("Board exceeds the 32 MiB preview limit"));
    }
    Ok(())
}

/// The size limit is checked before the raw source is parsed.
pub fn parse_board(source: &str) -> Result<ParsedBoard<'_>, ArtifactError> {
    check_board_size(source)?;
    ParsedBoard::parse(source).map_err(|failure| match failure {
        BoardParseError::Syntax(message) => error(message),
        BoardParseError::NotBoard => error("Expected a .kicad_pcb board"),
    })
}

pub fn board_source(
    source: &str,
    revision: u64,
) -> Result<(PcbPreview, Option<f64>), ArtifactError> {
    board_parsed(&parse_board(source)?, revision)
}

pub fn board_parsed(
    board: &ParsedBoard,
    revision: u64,
) -> Result<(PcbPreview, Option<f64>), ArtifactError> {
    check_board_size(board.source())?;
    let (source, root) = (board.source(), board.root());
    let thickness = child(root, "general")
        .map(|n| scalar(n, "thickness", 1.6))
        .unwrap_or(Ok(1.6))?;
    if thickness <= 0. || thickness > 100. {
        return Err(error("Invalid PCB thickness"));
    }
    let source_thickness = child(root, "general")
        .and_then(|general| child(general, "thickness"))
        .filter(|node| !value(node, 1).is_empty())
        .map(|_| thickness);
    let mut out = PcbPreview {
        revision,
        thickness,
        contours: vec![],
        surfaces: vec![],
        holes: vec![],
        models: vec![],
        diagnostics: vec![],
    };
    let origin = Pose2 {
        at: Vec2 { x: 0., y: 0. },
        rotation: 0.,
    };
    let mut edges = vec![];
    for n in items(root).unwrap_or(&[]).iter().skip(1) {
        match head(n).unwrap_or("") {
            "footprint" | "module" => {
                let fp = pose(n)?;
                let side = if is_back_layer(n) {
                    Side::Back
                } else {
                    Side::Front
                };
                let reference = component_reference(n).unwrap_or("Component").to_owned();
                for node in items(n).unwrap_or(&[]).iter().skip(1) {
                    match head(node).unwrap_or("") {
                        "pad" => pad(node, &fp, &mut out)?,
                        "model" => {
                            if child(node, "hide").is_none() {
                                out.models.push(PcbModel {
                                    id: format!("{}:{}", reference, out.models.len()),
                                    reference: reference.clone(),
                                    path: value(node, 1).into(),
                                    pose: fp,
                                    side: side.clone(),
                                    offset: xyz(node, "offset", 0.)?,
                                    rotation: xyz(node, "rotate", 0.)?,
                                    scale: xyz(node, "scale", 1.)?,
                                });
                            }
                        }
                        tag if tag.starts_with("fp_") || tag == "property" => {
                            graphic(source, node, &fp, &mut out, &mut edges, false)?
                        }
                        _ => {}
                    }
                }
            }
            "via" => {
                let at = xy(n, "at")?;
                let size = scalar(n, "size", 0.6)?;
                let drill = scalar(n, "drill", 0.3)?;
                for layer in ["F.Cu", "B.Cu"] {
                    out.surfaces.push(surface(
                        layer.into(),
                        regular_polygon(at, size / 2., size / 2., 64, true),
                        0.,
                        true,
                    ));
                }
                out.holes
                    .push(regular_polygon(at, drill / 2., drill / 2., 64, true));
            }
            "zone" => {
                let layer = child(n, "layer").map(|n| value(n, 1)).unwrap_or("F.Cu");
                let fills: Vec<_> = children(n, "filled_polygon").collect();
                if fills.is_empty() {
                    out.diagnostics.push(
                        "Zone has no saved fill; refill it in KiCad to preview copper".into(),
                    );
                }
                for fill in fills {
                    let layer = child(fill, "layer").map(|n| value(n, 1)).unwrap_or(layer);
                    let points = child(fill, "pts")
                        .map(|n| children(n, "xy").map(point).collect())
                        .unwrap_or(Ok(vec![]))?;
                    out.surfaces.push(surface(layer.into(), points, 0., true));
                }
            }
            tag if tag.starts_with("gr_") || tag == "segment" || tag == "arc" => {
                graphic(source, n, &origin, &mut out, &mut edges, false)?
            }
            _ => {}
        }
    }
    out.contours = contours(edges)?;
    if out.contours.is_empty() {
        return Err(error("PCB has no closed Edge.Cuts outline"));
    }
    out.diagnostics
        .extend(gasket_tab_diagnostics(root, &out.contours));
    out.diagnostics.sort();
    out.diagnostics.dedup();
    Ok((out, source_thickness))
}

/// Project only source-local front/back silkscreen and fabrication artwork from a footprint.
pub fn footprint_surfaces(source: &str) -> Result<Vec<PcbSurface>, ArtifactError> {
    if source.len() > 4 * 1024 * 1024 {
        return Err(error("Footprint source exceeds the 4 MiB preview limit"));
    }
    let parsed = kiutils_sexpr::parse_one(source).map_err(|e| error(e.to_string()))?;
    let root = parsed
        .nodes
        .first()
        .ok_or_else(|| error("Empty footprint source"))?;
    if !matches!(head(root), Some("footprint" | "module")) {
        return Err(error("Expected a KiCad footprint source"));
    }
    let mut out = PcbPreview {
        revision: 0,
        thickness: 0.,
        contours: Vec::new(),
        surfaces: Vec::new(),
        holes: Vec::new(),
        models: Vec::new(),
        diagnostics: Vec::new(),
    };
    let identity = Pose2 {
        at: Vec2 { x: 0., y: 0. },
        rotation: 0.,
    };
    let mut edges = Vec::new();
    for node in items(root).unwrap_or(&[]).iter().skip(1) {
        let tag = head(node).unwrap_or("");
        if tag.starts_with("fp_") || tag == "property" {
            graphic(source, node, &identity, &mut out, &mut edges, true)?;
        }
    }
    out.surfaces.retain(|surface| {
        matches!(
            surface.layer.as_str(),
            "F.SilkS" | "B.SilkS" | "F.Fab" | "B.Fab"
        )
    });
    Ok(out.surfaces)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mechanical_extract::extract_board_source;
    const EDGE: &str =
        "(gr_rect (start 0 0) (end 20 10) (layer \"Edge.Cuts\") (stroke (width 0.05)))";
    #[test]
    fn projects_copper_holes_models_and_saved_fills() {
        let input = format!(
            "(kicad_pcb (general (thickness 1.2)) {EDGE} (segment (start 1 2) (end 5 2) (width 0.3) (layer \"F.Cu\")) (via (at 5 2) (size 0.7) (drill 0.3)) (footprint \"switch\" (layer \"B.Cu\") (at 4 5 30) (property \"Reference\" \"SW1\") (pad \"1\" thru_hole oval (at 2 0 30) (size 3 2) (drill oval 1.5 0.8) (layers \"*.Cu\" \"*.Mask\")) (model \"switch.step\" (offset (xyz 1 2 3)) (rotate (xyz 20 40 70)))) (zone (layer \"B.Cu\")))"
        );
        let result = board(&input, 17).unwrap();
        assert_eq!(result.revision, 17);
        assert_eq!(result.thickness, 1.2);
        assert_eq!(result.contours.len(), 1);
        assert_eq!(result.holes.len(), 2);
        assert_eq!(result.models[0].side, Side::Back);
        assert_eq!(result.models[0].offset.y, 2.);
        assert_eq!(result.models[0].pose.at.y, -5.);
        assert!(
            result
                .diagnostics
                .iter()
                .any(|s| s.contains("no saved fill"))
        );
        assert!(result.surfaces.iter().any(|s| s.layer == "B.Mask"));
    }
    #[test]
    fn decodes_escaped_text_whitespace_in_preview() {
        let input = format!(
            "(kicad_pcb {EDGE} (gr_text \"line\\nnext\\tend\" (at 0 0 0) (layer \"F.SilkS\")) (footprint \"switch\" (layer \"F.Cu\") (at 0 0) (fp_text user \"quote: \\\" slash: \\\\\" (at 0 0) (layer \"F.SilkS\"))))"
        );
        let result = board(&input, 0).unwrap();
        let texts: Vec<&str> = result
            .surfaces
            .iter()
            .map(|surface| surface.text.as_str())
            .collect();
        assert!(texts.contains(&"line\nnext\tend"));
        assert!(texts.contains(&"quote: \" slash: \\"));
    }

    #[test]
    fn footprint_projection_includes_fab_without_changing_board_preview_layers() {
        let footprint = "(footprint \"resistor\" (layer \"B.Cu\") (at 0 0) (fp_line (start 0 0) (end 2 0) (stroke (width 0.1)) (layer \"B.SilkS\")) (fp_rect (start -1 -1) (end 1 1) (stroke (width 0.05)) (layer \"B.Fab\")))";
        let surfaces = footprint_surfaces(footprint).unwrap();
        assert!(surfaces.iter().any(|surface| surface.layer == "B.SilkS"));
        assert!(surfaces.iter().any(|surface| surface.layer == "B.Fab"));

        let board = board(&format!("(kicad_pcb {EDGE} {footprint})"), 0).unwrap();
        assert!(
            board
                .surfaces
                .iter()
                .any(|surface| surface.layer == "B.SilkS")
        );
        assert!(
            !board
                .surfaces
                .iter()
                .any(|surface| surface.layer == "B.Fab")
        );
    }
    #[test]
    fn rejects_open_edges_and_non_finite_values() {
        assert!(
            board(
                "(kicad_pcb (gr_line (start 0 0) (end 1 1) (layer \"Edge.Cuts\")))",
                0
            )
            .is_err()
        );
        assert!(
            board(
                &format!("(kicad_pcb {EDGE} (segment (start NaN 0) (end 1 1) (layer \"F.Cu\")))"),
                0
            )
            .is_err()
        );
    }
    #[test]
    fn joins_edges_and_classifies_cutouts() {
        let result = board(
            &format!("(kicad_pcb {EDGE} (gr_circle (center 5 5) (end 6 5) (layer \"Edge.Cuts\")))"),
            0,
        )
        .unwrap();
        assert_eq!(result.contours.iter().filter(|c| c.hole).count(), 1);
    }

    #[test]
    fn modern_arc_preview_preserves_the_three_authored_points_in_each_direction() {
        let s = "12 -10";
        let e = "10 -12";
        for (a, b, probe) in [
            (s, e, Vec2 { x: 12.0, y: 10.0 }),
            (e, s, Vec2 { x: 10.0, y: 12.0 }),
        ] {
            let source =
                format!("(gr_arc (start {a}) (mid 8 -10) (end {b}) (layer \"Edge.Cuts\"))");
            let parsed = kiutils_sexpr::parse_one(&source).unwrap();
            let points = arc(&parsed.nodes[0], true).unwrap();
            assert_eq!(points[0], probe);
            assert!(points.contains(&Vec2 { x: 8.0, y: 10.0 }));
            assert!(points.iter().any(|p| p.y < 8.001)); // midpoint selects the major arc
            assert!(
                points
                    .iter()
                    .all(|&p| (distance(p, Vec2 { x: 10.0, y: 10.0 }) - 2.0).abs() < 1e-10)
            );
        }
    }

    #[test]
    fn external_gasket_tabs_report_detached_contact_and_missing_root() {
        let footprint = |name, reference, at, geometry| {
            format!(
                r#"(footprint "{name}" (layer "B.Cu") (at {at}) (property "Reference" "{reference}") {geometry})"#
            )
        };
        let perimeter = r#"(gr_rect (start 0 0) (end 20 -10) (layer "Edge.Cuts") (uuid main))"#;
        let pad = r#"(pad "1" smd rect (at 0 -1 90) (size 1 2) (layers "B.Cu"))"#;
        let courtyard = r#"(fp_rect (start -1 -2) (end 1 0) (layer "B.CrtYd"))"#;
        for (at, geometry, extra, expected) in [
            ("2 -4 90", pad, "", None),
            ("10 -4 180", courtyard, "", None),
            ("30 -4 90", pad, "", Some("outside Edge.Cuts")),
            (
                "30 -4 90",
                pad,
                r#"(gr_rect (start 26 0) (end 34 -8) (layer "Edge.Cuts") (uuid island))"#,
                Some("disconnected"),
            ),
            ("0.3 -4", pad, "", Some("crosses Edge.Cuts")),
            ("10 -0.5", courtyard, "", Some("root overlap")),
        ] {
            let valid = footprint("BoardStudio:GasketTab", "GT1", "12 -6", pad);
            let candidate = footprint("GasketTab", "GT2", at, geometry);
            let text = format!("(kicad_pcb {perimeter} {extra} {valid} {candidate})");
            let parsed = parse_board(&text).unwrap();
            let (preview, _) = board_parsed(&parsed, 0).unwrap();
            let extracted = extract_board_source(&parsed, Vec2::default());
            if let Some(reason) = expected {
                assert_eq!(preview.diagnostics.len(), 1, "{at}");
                let diagnostic = &preview.diagnostics[0];
                assert!(
                    diagnostic.contains("GT2") && diagnostic.contains(reason),
                    "{diagnostic}"
                );
                assert!(diagnostic.contains("In KiCad"));
                assert_eq!(extracted.unwrap_err().message, *diagnostic);
            } else {
                assert!(preview.diagnostics.is_empty(), "{:?}", preview.diagnostics);
                let (source, _) = extracted.unwrap();
                assert_eq!(source.contours.len(), 1);
            }
        }
    }
}
