use super::{PcbFootprints, part_pose};
use boardstudio_model::model::{Board, Net, Pose2, ProjectDoc, Side};
use dioxus::prelude::*;
use std::collections::{BTreeSet, HashMap};

pub(super) fn render(
    board: &Board,
    selected_net: Option<&Net>,
    footprints: &PcbFootprints,
    document: &ProjectDoc,
    transforms: &HashMap<&str, Pose2>,
    hidden_layers: &BTreeSet<String>,
) -> Element {
    let highlighted_pad_points: Vec<(f64, f64)> = selected_net
        .map(|net| {
            let parts_by_id: HashMap<_, _> = footprints
                .instances(document)
                .map(|(part, definition, _)| (part.id.as_str(), (part, definition)))
                .collect();
            net.pins
                .iter()
                .filter_map(|pin| {
                    let (part, definition) = parts_by_id.get(pin.part_id.as_str()).copied()?;
                    let pose = part_pose(transforms, part);
                    let pad =
                        definition.and_then(|def| def.pads.iter().find(|p| p.id == pin.pad_id));
                    let local = pad.map(|p| p.at).unwrap_or_default();
                    let lx = if matches!(&part.side, Side::Back) {
                        -local.x
                    } else {
                        local.x
                    };
                    let rad = pose.rotation.to_radians();
                    let (sin, cos) = rad.sin_cos();
                    Some((
                        pose.at.x + lx * cos - local.y * sin,
                        pose.at.y + lx * sin + local.y * cos,
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    let has_highlighted_traces = selected_net.is_some_and(|net| {
        board
            .traces
            .iter()
            .any(|t| t.net_id.as_deref() == Some(net.id.as_str()))
    });
    let highlighted_net_id = selected_net.map(|n| n.id.as_str());
    let trace_visible = |layer: &Side| match layer {
        Side::Front => !hidden_layers.contains("F.Cu"),
        Side::Back => !hidden_layers.contains("B.Cu"),
    };
    let highlighted_ratline_points = (!has_highlighted_traces && highlighted_pad_points.len() >= 2)
        .then(|| {
            highlighted_pad_points
                .iter()
                .map(|(x, y)| format!("{x:.2},{y:.2}"))
                .collect::<Vec<_>>()
                .join(" ")
        });
    rsx! {
        for trace in board.traces.iter().filter(|trace| trace_visible(&trace.layer)) {
            {
                let is_net_selected = highlighted_net_id.is_some()
                    && trace.net_id.as_deref() == highlighted_net_id;
                let stroke_w = if is_net_selected {
                    trace.width.max(0.45) * 1.4
                } else {
                    trace.width.max(0.25)
                };
                rsx! {
                    line {
                        key: "trace-{trace.id}",
                        "data-layer": if matches!(trace.layer, Side::Front) { "F.Cu" } else { "B.Cu" },
                        "data-net-selected": is_net_selected,
                        x1: "{trace.start.x}",
                        y1: "{trace.start.y}",
                        x2: "{trace.end.x}",
                        y2: "{trace.end.y}",
                        stroke_width: "{stroke_w}",
                        stroke_linecap: "round",
                        class: if is_net_selected { "stroke-primary" } else { "stroke-geometry-board opacity-85" },
                    }
                }
            }
        }
        if let Some(points) = highlighted_ratline_points {
            polyline {
                "data-net-highlight": "ratline",
                points: "{points}",
                fill: "none",
                class: "pointer-events-none stroke-primary stroke-[0.45] [stroke-dasharray:1.4_1.0]",
            }
        }
        for (index, (px, py)) in highlighted_pad_points.into_iter().enumerate() {
            circle {
                key: "net-pad-hi-{index}",
                "data-net-highlight": "pad",
                cx: "{px}",
                cy: "{py}",
                r: "1.35",
                class: "pointer-events-none fill-primary/25 stroke-primary stroke-[0.38]",
            }
        }
    }
}
