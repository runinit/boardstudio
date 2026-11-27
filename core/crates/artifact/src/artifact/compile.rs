use crate::model::{CompiledFootprint, FootprintGeometry, PadShape, PartDefinition, Side, Vec2};
use std::collections::BTreeSet;

/// Compile authored geometry. Generated parts must use their generator pipeline.
pub fn compile_authored(
    definition: &PartDefinition,
    side: Side,
) -> Result<CompiledFootprint, String> {
    let geometry = authored_geometry(definition, side)?;
    let preview_svg = Some(preview_svg(&geometry)?);
    Ok(CompiledFootprint {
        definition: definition.clone(),
        geometry,
        diagnostics: vec![],
        preview_svg,
    })
}

pub(super) fn authored_geometry(
    definition: &PartDefinition,
    side: Side,
) -> Result<FootprintGeometry, String> {
    if definition.kicad_source.is_some() {
        return Err(format!(
            "Footprint '{}' has authoritative KiCad source and must use source projection",
            definition.id
        ));
    }
    if let Some(generator) = &definition.generator {
        return Err(format!(
            "Unsupported authored-footprint generator: {}",
            generator.source
        ));
    }
    let mut geometry = FootprintGeometry {
        side,
        courtyard: definition.courtyard.clone(),
        pads: definition.pads.clone(),
        traces: vec![],
        vias: vec![],
    };
    for pad in &mut geometry.pads {
        pad.net_id = None;
    }
    validate_geometry(definition, &geometry)?;
    // Infer a fallback courtyard when an authored definition has no closed
    // courtyard polygon (from pads -> keycap -> traces/vias) so 3D previews,
    // Parts samples, and KiCad exports never hard-fail on bare footprints.
    if geometry.courtyard.len() < 3 {
        geometry.courtyard = infer_courtyard(definition, &geometry);
    }
    Ok(geometry)
}

const INFERRED_COURTYARD_MARGIN: f64 = 0.25;

fn infer_courtyard(definition: &PartDefinition, geometry: &FootprintGeometry) -> Vec<Vec2> {
    if let Some(rect) = bounds_rect(pad_corners(&geometry.pads), INFERRED_COURTYARD_MARGIN) {
        return rect;
    }
    if let Some(keycap) = definition.keycap
        && keycap.x.is_finite()
        && keycap.y.is_finite()
        && keycap.x > 0.0
        && keycap.y > 0.0
    {
        let hx = keycap.x * 0.5;
        let hy = keycap.y * 0.5;
        return vec![
            Vec2 { x: -hx, y: -hy },
            Vec2 { x: hx, y: -hy },
            Vec2 { x: hx, y: hy },
            Vec2 { x: -hx, y: hy },
        ];
    }
    let mut copper = Vec::new();
    for trace in &geometry.traces {
        let half = trace.width * 0.5;
        for pt in [trace.start, trace.end] {
            copper.push(Vec2 {
                x: pt.x - half,
                y: pt.y - half,
            });
            copper.push(Vec2 {
                x: pt.x + half,
                y: pt.y + half,
            });
        }
    }
    for via in &geometry.vias {
        let half = via.size * 0.5;
        copper.push(Vec2 {
            x: via.at.x - half,
            y: via.at.y - half,
        });
        copper.push(Vec2 {
            x: via.at.x + half,
            y: via.at.y + half,
        });
    }
    bounds_rect(copper, INFERRED_COURTYARD_MARGIN).unwrap_or_default()
}

fn pad_corners(pads: &[crate::model::Pad]) -> Vec<Vec2> {
    let mut corners = Vec::with_capacity(pads.len() * 4);
    for pad in pads {
        let hx = pad.size.x * 0.5;
        let hy = pad.size.y * 0.5;
        let angle = pad.rotation.unwrap_or(0.0).to_radians();
        let (sin, cos) = angle.sin_cos();
        for (dx, dy) in [(-hx, -hy), (hx, -hy), (hx, hy), (-hx, hy)] {
            corners.push(Vec2 {
                x: pad.at.x + dx * cos - dy * sin,
                y: pad.at.y + dx * sin + dy * cos,
            });
        }
    }
    corners
}

fn bounds_rect(points: Vec<Vec2>, margin: f64) -> Option<Vec<Vec2>> {
    let mut iter = points.into_iter().filter(|point| finite_point(*point));
    let first = iter.next()?;
    let (mut min_x, mut max_x, mut min_y, mut max_y) = (first.x, first.x, first.y, first.y);
    for point in iter {
        min_x = min_x.min(point.x);
        max_x = max_x.max(point.x);
        min_y = min_y.min(point.y);
        max_y = max_y.max(point.y);
    }
    min_x -= margin;
    max_x += margin;
    min_y -= margin;
    max_y += margin;
    ((max_x - min_x) > 0.0 && (max_y - min_y) > 0.0).then(|| {
        vec![
            Vec2 { x: min_x, y: min_y },
            Vec2 { x: max_x, y: min_y },
            Vec2 { x: max_x, y: max_y },
            Vec2 { x: min_x, y: max_y },
        ]
    })
}

pub fn validate_geometry(
    definition: &PartDefinition,
    geometry: &FootprintGeometry,
) -> Result<(), String> {
    if geometry.courtyard.iter().any(|point| !finite_point(*point)) {
        return Err(format!("Invalid courtyard coordinate: {}", definition.id));
    }

    let mut ids = BTreeSet::new();
    for pad in &geometry.pads {
        if !ids.insert(pad.id.as_str()) {
            return Err(format!("Duplicate footprint pad id: {}", pad.id));
        }
        if pad.number.trim().is_empty() && pad.plated != Some(false) {
            return Err(format!("Empty electrical pad number: {}", pad.id));
        }
        if !finite_point(pad.at)
            || !finite_point(pad.size)
            || pad.size.x <= 0.0
            || pad.size.y <= 0.0
            || pad
                .drill
                .is_some_and(|drill| !drill.is_finite() || drill <= 0.0)
            || pad.rotation.is_some_and(|rotation| !rotation.is_finite())
        {
            return Err(format!("Invalid pad geometry: {}", pad.id));
        }
    }

    for trace in &geometry.traces {
        if !finite_point(trace.start)
            || !finite_point(trace.end)
            || !trace.width.is_finite()
            || trace.width <= 0.0
            || trace
                .pad_id
                .as_ref()
                .is_some_and(|id| !ids.contains(id.as_str()))
        {
            return Err(format!("Invalid footprint trace: {}", trace.id));
        }
    }
    for via in &geometry.vias {
        if !finite_point(via.at)
            || !via.size.is_finite()
            || !via.drill.is_finite()
            || via.size <= 0.0
            || via.drill <= 0.0
            || via.drill >= via.size
            || via
                .pad_id
                .as_ref()
                .is_some_and(|id| !ids.contains(id.as_str()))
        {
            return Err(format!("Invalid footprint via: {}", via.id));
        }
    }
    Ok(())
}

pub fn preview_svg(geometry: &FootprintGeometry) -> Result<String, String> {
    validate_geometry_for_preview(geometry)?;
    let mut points = geometry.courtyard.clone();
    for pad in &geometry.pads {
        points.push(Vec2 {
            x: pad.at.x - pad.size.x / 2.0,
            y: pad.at.y - pad.size.y / 2.0,
        });
        points.push(Vec2 {
            x: pad.at.x + pad.size.x / 2.0,
            y: pad.at.y + pad.size.y / 2.0,
        });
    }
    for trace in &geometry.traces {
        points.extend([trace.start, trace.end]);
    }
    for via in &geometry.vias {
        points.push(Vec2 {
            x: via.at.x - via.size / 2.0,
            y: via.at.y - via.size / 2.0,
        });
        points.push(Vec2 {
            x: via.at.x + via.size / 2.0,
            y: via.at.y + via.size / 2.0,
        });
    }

    let (min_x, max_x, min_y, max_y) = if points.is_empty() {
        (-5.0, 5.0, -5.0, 5.0)
    } else {
        (
            points.iter().map(|point| point.x).fold(0.0_f64, f64::min) - 1.0,
            points.iter().map(|point| point.x).fold(0.0_f64, f64::max) + 1.0,
            points.iter().map(|point| point.y).fold(0.0_f64, f64::min) - 1.0,
            points.iter().map(|point| point.y).fold(0.0_f64, f64::max) + 1.0,
        )
    };
    let courtyard = if geometry.courtyard.len() >= 3 {
        let poly = geometry
            .courtyard
            .iter()
            .map(|point| format!("{},{}", number(point.x), number(-point.y)))
            .collect::<Vec<_>>()
            .join(" ");
        format!(
            "<polygon points=\"{poly}\" fill=\"none\" stroke=\"#527d76\" stroke-width=\"0.2\"/>"
        )
    } else {
        String::new()
    };
    let pads = geometry.pads.iter().map(|pad| {
        let x = pad.at.x - pad.size.x / 2.0;
        let y = -pad.at.y - pad.size.y / 2.0;
        let radius = match &pad.shape {
            PadShape::Circle => pad.size.x / 2.0,
            PadShape::Oval => pad.size.x.min(pad.size.y) / 2.0,
            PadShape::Roundrect => pad.size.x.min(pad.size.y) / 4.0,
            PadShape::Rect => 0.0,
        };
        format!(
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\" fill=\"#bd8e52\"/><title>{}</title>",
            number(x), number(y), number(pad.size.x), number(pad.size.y), number(radius), escape_xml(&pad.number)
        )
    }).collect::<String>();
    let traces = geometry.traces.iter().map(|trace| format!(
        "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#bd8e52\" stroke-width=\"{}\"/>",
        number(trace.start.x), number(-trace.start.y), number(trace.end.x), number(-trace.end.y), number(trace.width)
    )).collect::<String>();
    let vias = geometry.vias.iter().map(|via| format!(
        "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"none\" stroke=\"#bd8e52\" stroke-width=\"0.2\"/>",
        number(via.at.x), number(-via.at.y), number(via.size / 2.0)
    )).collect::<String>();
    Ok(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{} {} {} {}\" role=\"img\" aria-label=\"Footprint preview\">{courtyard}{traces}{vias}{pads}</svg>",
        number(min_x),
        number(-max_y),
        number(max_x - min_x),
        number(max_y - min_y),
    ))
}

fn validate_geometry_for_preview(geometry: &FootprintGeometry) -> Result<(), String> {
    if geometry.courtyard.iter().any(|point| !finite_point(*point)) {
        return Err("Footprint preview contains non-finite courtyard coordinates".into());
    }
    if geometry.pads.iter().any(|pad| {
        !finite_point(pad.at) || !finite_point(pad.size) || pad.size.x <= 0.0 || pad.size.y <= 0.0
    }) || geometry.traces.iter().any(|trace| {
        !finite_point(trace.start)
            || !finite_point(trace.end)
            || !trace.width.is_finite()
            || trace.width <= 0.0
    }) || geometry
        .vias
        .iter()
        .any(|via| !finite_point(via.at) || !via.size.is_finite() || via.size <= 0.0)
    {
        return Err("Footprint preview contains invalid geometry".into());
    }
    Ok(())
}

fn finite_point(point: Vec2) -> bool {
    point.x.is_finite() && point.y.is_finite()
}

fn number(value: f64) -> String {
    if value == 0.0 {
        "0".into()
    } else {
        value.to_string()
    }
}

fn escape_xml(value: &str) -> String {
    value
        .chars()
        .map(|character| match character {
            '&' => "&amp;".to_owned(),
            '<' => "&lt;".to_owned(),
            '>' => "&gt;".to_owned(),
            '"' => "&quot;".to_owned(),
            '\'' => "&apos;".to_owned(),
            _ => character.to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn definition() -> PartDefinition {
        serde_json::from_value(serde_json::json!({
            "id":"authored-diode", "name":"Authored diode", "kind":"passive",
            "courtyard":[{"x":-3,"y":-1.5},{"x":3,"y":-1.5},{"x":3,"y":1.5},{"x":-3,"y":1.5}],
            "pads":[{"id":"anode","number":"1","at":{"x":-1.5,"y":0},"size":{"x":1,"y":1},"shape":"rect"}]
        })).unwrap()
    }

    #[test]
    fn retired_generators_cannot_fall_back_to_saved_pad_geometry() {
        let mut definition = definition();
        definition.generator = Some(crate::model::PartGenerator {
            source: "builtin:rgb-led".into(),
            version: "builtin-1".into(),
            parameters: Default::default(),
        });
        assert!(
            compile_authored(&definition, Side::Front)
                .unwrap_err()
                .contains("Unsupported")
        );
    }

    #[test]
    fn preview_svg_matches_expected_orientation_and_escapes_pad_numbers() {
        let mut definition = definition();
        definition.generator = None;
        definition.pads[0].number = "1<&".into();
        let output = compile_authored(&definition, Side::Back).unwrap();
        let svg = output.preview_svg.unwrap();
        assert!(svg.contains("viewBox=\"-4 -2.5 8 5\""));
        assert!(svg.contains("<polygon points=\"-3,1.5 3,1.5 3,-1.5 -3,-1.5\""));
        assert!(svg.contains("<title>1&lt;&amp;</title>"));
    }

    #[test]
    fn net_label_changes_do_not_change_compiled_geometry() {
        let mut definition = definition();
        let without_net = compile_authored(&definition, Side::Front).unwrap().geometry;
        definition.pads[0].net_id = Some("row".into());
        let with_net = compile_authored(&definition, Side::Front).unwrap().geometry;
        assert_eq!(without_net, with_net);
    }

    #[test]
    fn missing_courtyard_infers_from_pads_then_keycap_and_allows_bare_parts() {
        let mut from_pads = definition();
        from_pads.courtyard.clear();
        let compiled_pads = compile_authored(&from_pads, Side::Front).unwrap();
        assert_eq!(compiled_pads.geometry.courtyard.len(), 4);
        assert!(compiled_pads.preview_svg.is_some());

        let mut from_keycap = definition();
        from_keycap.courtyard.clear();
        from_keycap.pads.clear();
        from_keycap.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
        let compiled_keycap = compile_authored(&from_keycap, Side::Front).unwrap();
        assert_eq!(
            compiled_keycap.geometry.courtyard,
            vec![
                Vec2 { x: -9.0, y: -9.0 },
                Vec2 { x: 9.0, y: -9.0 },
                Vec2 { x: 9.0, y: 9.0 },
                Vec2 { x: -9.0, y: 9.0 },
            ]
        );

        let mut bare = definition();
        bare.courtyard.clear();
        bare.pads.clear();
        bare.keycap = None;
        let compiled_bare = compile_authored(&bare, Side::Front).unwrap();
        assert!(compiled_bare.geometry.courtyard.is_empty());
        assert!(compiled_bare.preview_svg.is_some());
    }
}
