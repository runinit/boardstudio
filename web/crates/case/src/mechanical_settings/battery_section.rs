//! Contextual collapsible vertical cross-section for battery placement
//! (Plan 09 Phase 4).
//!
//! Renders an inline responsive SVG + accessible `<dl>` textual equivalent
//! directly from [`BatteryVerticalSection`] using semantic CSS tokens only.
//! Uses `ui::collapsible::Collapsible` with `keep_mounted: false` so collapsing
//! unmounts the diagram and leaves no stale DOM or scene artifacts.

use super::format_cap_summary_mm;
use boardstudio_core_mechanical::mechanical::battery_fit::format_mm_for_violation;
use boardstudio_core_mechanical::mechanical::live_interference::battery_section::{
    BatteryVerticalSection, SectionObstacleRole,
};
use boardstudio_web_ui_shared::ui::{
    badge::{Badge, BadgeSize, BadgeVariant},
    callout::{Callout, CalloutVariant},
    collapsible::{Collapsible, CollapsibleContent, CollapsibleTrigger},
    icons,
};
use dioxus::prelude::*;

const SVG_WIDTH: f64 = 320.0;
const SVG_HEIGHT: f64 = 196.0;
const MARGIN_LEFT: f64 = 24.0;
const MARGIN_RIGHT: f64 = 66.0;
const MARGIN_TOP: f64 = 22.0;
const MARGIN_BOTTOM: f64 = 28.0;

#[derive(Clone, Debug, PartialEq)]
struct SectionTransform {
    s_min: f64,
    z_max: f64,
    scale: f64,
    offset_x: f64,
    offset_y: f64,
}

impl SectionTransform {
    fn from_section(section: &BatteryVerticalSection) -> Option<Self> {
        let (mut s_min, mut s_max) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut z_min, mut z_max) = (f64::INFINITY, f64::NEG_INFINITY);

        let mut push_s = |s: f64| {
            if s.is_finite() {
                s_min = s_min.min(s);
                s_max = s_max.max(s);
            }
        };
        let mut push_z = |z: f64| {
            if z.is_finite() {
                z_min = z_min.min(z);
                z_max = z_max.max(z);
            }
        };

        push_s(section.cut_line.start_s_mm);
        push_s(section.cut_line.end_s_mm);
        for &(a, b) in &section.pcb_spans {
            push_s(a);
            push_s(b);
        }
        push_z(section.pcb_z_band.0);
        push_z(section.pcb_z_band.1);
        for &(s, z) in &section.battery_outline_sz {
            push_s(s);
            push_z(z);
        }
        push_z(section.battery_z_band.0);
        push_z(section.battery_z_band.1);
        for &((s0, s1), (z0, z1)) in &section.cable_spans_sz {
            push_s(s0);
            push_s(s1);
            push_z(z0);
            push_z(z1);
        }
        for &(s, z) in &section.outer_bottom_profile_sz {
            push_s(s);
            push_z(z);
        }
        if let Some(pocket) = &section.pocket_floor_profile_sz {
            for &(s, z) in pocket {
                push_s(s);
                push_z(z);
            }
        }
        for layer in &section.sandwich_layers {
            push_z(layer.z_min_mm);
            push_z(layer.z_max_mm);
        }
        for obs in &section.obstacles {
            push_s(obs.s_min_mm);
            push_s(obs.s_max_mm);
            push_z(obs.z_min_mm);
            push_z(obs.z_max_mm);
        }
        push_z(section.inner_floor_z);
        if !section.is_schematic {
            push_z(section.deepest_bottom_z);
        }
        if let Some(af) = section.accepted_floor_z {
            push_z(af);
        }
        push_z(section.enclosure_top_z);

        if !s_min.is_finite() || !s_max.is_finite() || !z_min.is_finite() || !z_max.is_finite() {
            return None;
        }
        let s_span = (s_max - s_min).max(12.0);
        let z_span = (z_max - z_min).max(6.0);
        let draw_w = (SVG_WIDTH - MARGIN_LEFT - MARGIN_RIGHT).max(20.0);
        let draw_h = (SVG_HEIGHT - MARGIN_TOP - MARGIN_BOTTOM).max(20.0);
        // Uniform scale preserves physical wedge slopes and battery tilt.
        let scale = (draw_w / s_span).min(draw_h / z_span);
        let offset_x = MARGIN_LEFT + 0.5 * (draw_w - s_span * scale);
        let offset_y = MARGIN_TOP + 0.5 * (draw_h - z_span * scale);
        Some(Self {
            s_min: s_min - 0.5 * (s_span - (s_max - s_min)),
            z_max: z_max + 0.5 * (z_span - (z_max - z_min)),
            scale,
            offset_x,
            offset_y,
        })
    }

    fn map_s(&self, s: f64) -> f64 {
        self.offset_x + (s - self.s_min) * self.scale
    }

    fn map_z(&self, z: f64) -> f64 {
        self.offset_y + (self.z_max - z) * self.scale
    }

    fn scale_bar_mm(&self) -> f64 {
        let target_px = 46.0;
        let raw = target_px / self.scale.max(0.05);
        for candidate in [2.0, 5.0, 10.0, 20.0, 50.0] {
            if candidate >= raw * 0.7 {
                return candidate;
            }
        }
        50.0
    }
}

fn format_points(points: &[(f64, f64)], tf: &SectionTransform) -> String {
    points
        .iter()
        .filter(|(s, z)| s.is_finite() && z.is_finite())
        .map(|&(s, z)| format!("{:.2},{:.2}", tf.map_s(s), tf.map_z(z)))
        .collect::<Vec<_>>()
        .join(" ")
}

fn obstacle_colors(role: SectionObstacleRole, is_limiting: bool) -> (&'static str, &'static str) {
    match (role, is_limiting) {
        (_, true) | (SectionObstacleRole::Protected, _) => {
            ("var(--destructive-light)", "var(--destructive)")
        }
        (SectionObstacleRole::Stackable, false) => ("var(--info-light)", "var(--info)"),
        (SectionObstacleRole::Unknown, false) => ("var(--warning-light)", "var(--warning)"),
        (SectionObstacleRole::Hardware, false) => ("var(--secondary)", "var(--border-strong)"),
    }
}

fn role_label(role: SectionObstacleRole) -> &'static str {
    match role {
        SectionObstacleRole::Stackable => "Stackable",
        SectionObstacleRole::Protected => "Protected",
        SectionObstacleRole::Unknown => "Unknown",
        SectionObstacleRole::Hardware => "Hardware",
    }
}

fn format_dim_mm(value: f64, section: &BatteryVerticalSection) -> String {
    match section.max_height_mm.filter(|l| l.is_finite()) {
        Some(limit) if (section.enclosure_height_mm - limit).abs() > 1e-9 => {
            format_mm_for_violation(value, section.enclosure_height_mm, limit)
        }
        Some(_) => format_cap_summary_mm(value),
        None => format!("{value:.1}"),
    }
}

fn format_signed_delta_mm(delta: f64) -> String {
    if delta.abs() < 0.005 {
        "0.0 mm".to_owned()
    } else if delta.abs() < 0.05 {
        format!("{delta:+.2} mm")
    } else {
        format!("{delta:+.1} mm")
    }
}

/// Collapsible contextual vertical section rendered alongside active battery placement.
#[component]
pub fn BatterySectionCard(
    section: BatteryVerticalSection,
    open: bool,
    on_open_change: EventHandler<bool>,
) -> Element {
    let tf = SectionTransform::from_section(&section);
    let cut_badge = section.cut_line.target_label.as_deref();
    let total_height_label = section.enclosure_height_mm.is_finite().then(|| {
        match section.height_delta_mm.filter(|d| d.is_finite()) {
            Some(delta) if delta.abs() >= 0.005 => format!(
                "{} mm ({})",
                format_dim_mm(section.enclosure_height_mm, &section),
                format_signed_delta_mm(delta)
            ),
            _ => format!(
                "{} mm",
                format_dim_mm(section.enclosure_height_mm, &section)
            ),
        }
    });

    rsx! {
        div {
            "data-testid": "battery-section-card",
            class: "min-w-0 rounded-lg border border-border-strong bg-card text-card-foreground",
            Collapsible {
                keep_mounted: false,
                open: Some(open),
                on_open_change: move |next| on_open_change.call(next),
                CollapsibleTrigger {
                    id: "battery-section-toggle",
                    class: "flex w-full min-h-9 items-center justify-between gap-2 rounded-lg border-0 bg-transparent px-2.5 py-2 text-left text-xs font-semibold text-foreground hover:bg-muted focus-visible:outline-2 focus-visible:outline-ring",
                    attributes: vec![Attribute::new("data-testid", "battery-section-toggle", None, false)],
                    span { class: "flex min-w-0 items-center gap-1.5",
                        span { "Vertical section" }
                        if let Some(target) = cut_badge {
                            Badge { variant: BadgeVariant::Secondary, size: BadgeSize::Sm,
                                "{target}"
                            }
                        }
                        if section.is_schematic {
                            Badge { variant: BadgeVariant::Warning, size: BadgeSize::Sm,
                                "Schematic"
                            }
                        }
                    }
                    icons::ChevronDown {
                        class: if open {
                            "size-4 shrink-0 text-muted-foreground transition-transform rotate-180"
                        } else {
                            "size-4 shrink-0 text-muted-foreground transition-transform"
                        }
                    }
                }
                CollapsibleContent {
                    id: "battery-section-content",
                    class: "grid min-w-0 gap-2 border-t border-border p-2.5 text-xs",
                    if section.is_schematic {
                        div { "data-testid": "battery-section-schematic", class: "min-w-0",
                            Callout { variant: CalloutVariant::Warning,
                                strong { "Schematic view" }
                                if let Some(reason) = section.schematic_reason.as_deref() {
                                    span { class: "mt-0.5 block text-[0.7rem] text-muted-foreground", "{reason}" }
                                }
                            }
                        }
                    }
                    if let Some(tf) = tf {
                        SectionSvgDiagram {
                            section: section.clone(),
                            tf,
                            total_height_label: total_height_label.clone(),
                        }
                    }
                    if !section.off_cut_obstacles.is_empty() {
                        div {
                            "data-testid": "battery-section-off-cut",
                            class: "grid min-w-0 gap-1 rounded-md border border-border bg-muted/60 p-2",
                            span { class: "text-[0.6875rem] font-semibold uppercase tracking-wide text-muted-foreground",
                                "Off cut plane"
                            }
                            ul { class: "m-0 grid min-w-0 list-none gap-1 p-0",
                                for (idx, item) in section.off_cut_obstacles.iter().enumerate() {
                                    li { key: "offcut-{idx}-{item.id}", class: "flex min-w-0 flex-wrap items-center justify-between gap-1 text-[0.72rem]",
                                        span { class: "font-medium text-foreground",
                                            "{item.label} ({role_label(item.role)})"
                                        }
                                        span { class: "text-muted-foreground",
                                            if let Some(offset) = item.cut_plane_offset_mm.filter(|v| v.is_finite()) {
                                                "{offset:.1} mm off cut plane · Z {item.z_min_mm:.1}..{item.z_max_mm:.1} mm"
                                            } else {
                                                "Z {item.z_min_mm:.1}..{item.z_max_mm:.1} mm"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    dl {
                        "data-testid": "battery-section-text",
                        class: "m-0 grid min-w-0 grid-cols-[minmax(0,auto)_minmax(0,1fr)] gap-x-3 gap-y-1 text-[0.72rem]",
                        for (term, value) in section.text_summary.iter() {
                            dt { class: "font-medium text-muted-foreground", "{term}" }
                            dd { class: "m-0 min-w-0 break-words text-right text-foreground", "{value}" }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn SectionSvgDiagram(
    section: BatteryVerticalSection,
    tf: SectionTransform,
    total_height_label: Option<String>,
) -> Element {
    let s0_px = tf.map_s(section.cut_line.start_s_mm);
    let s1_px = tf.map_s(section.cut_line.end_s_mm);
    let x_left = s0_px.min(s1_px);
    let x_right = s0_px.max(s1_px);
    let pcb_y_top = tf.map_z(section.pcb_z_band.1);
    let pcb_y_bot = tf.map_z(section.pcb_z_band.0);
    let pcb_h = (pcb_y_bot - pcb_y_top).max(2.0);
    let inner_floor_y = section
        .inner_floor_z
        .is_finite()
        .then(|| tf.map_z(section.inner_floor_z));
    let accepted_floor_y = section
        .accepted_floor_z
        .filter(|z| z.is_finite())
        .map(|z| tf.map_z(z));
    let top_y = section
        .enclosure_top_z
        .is_finite()
        .then(|| tf.map_z(section.enclosure_top_z));
    let outer_bottom_min_z = section
        .outer_bottom_profile_sz
        .iter()
        .map(|&(_, z)| z)
        .filter(|z| z.is_finite())
        .fold(f64::INFINITY, f64::min);
    let deepest_y = (!section.is_schematic && section.deepest_bottom_z.is_finite())
        .then(|| tf.map_z(section.deepest_bottom_z));
    let show_global_bottom_ref = !section.is_schematic
        && section.deepest_bottom_z.is_finite()
        && outer_bottom_min_z.is_finite()
        && section.deepest_bottom_z < outer_bottom_min_z - 0.05;
    let bracket_x = SVG_WIDTH - MARGIN_RIGHT + 10.0;
    let scale_mm = tf.scale_bar_mm();
    let scale_px = scale_mm * tf.scale;
    let battery_pts = format_points(&section.battery_outline_sz, &tf);
    let outer_pts = format_points(&section.outer_bottom_profile_sz, &tf);
    let pocket_pts = section
        .pocket_floor_profile_sz
        .as_deref()
        .map(|pts| format_points(pts, &tf))
        .filter(|s| !s.is_empty());

    let clearance_bracket = section
        .clearance_gap_mm
        .filter(|g| g.is_finite())
        .and_then(|gap| {
            let obs_z = section
                .obstacles
                .iter()
                .find(|o| o.is_limiting)
                .map(|o| o.z_min_mm)?;
            let bat_top = section.battery_z_band.1;
            if !obs_z.is_finite() || !bat_top.is_finite() {
                return None;
            }
            let x = tf.map_s(
                section
                    .obstacles
                    .iter()
                    .find(|o| o.is_limiting)
                    .map_or(0.0, |o| 0.5 * (o.s_min_mm + o.s_max_mm)),
            );
            Some((
                x,
                tf.map_z(obs_z),
                tf.map_z(bat_top),
                format!("{gap:.2} mm"),
            ))
        });

    let aria_label = if section.is_schematic {
        "Battery schematic vertical cross-section".to_owned()
    } else {
        "Battery vertical cross-section".to_owned()
    };

    rsx! {
        svg {
            "data-testid": "battery-section-svg",
            class: "block h-auto w-full rounded-md border border-border bg-muted/40",
            view_box: "0 0 {SVG_WIDTH} {SVG_HEIGHT}",
            role: "img",
            "aria-label": "{aria_label}",
            // Sandwich stack layers when present.
            for (idx, layer) in section
                .sandwich_layers
                .iter()
                .enumerate()
                .filter(|(_, layer)| layer.z_min_mm.is_finite() && layer.z_max_mm.is_finite())
            {
                rect {
                    key: "layer-{idx}",
                    x: "{x_left:.2}",
                    y: "{tf.map_z(layer.z_max_mm):.2}",
                    width: "{(x_right - x_left).max(4.0):.2}",
                    height: "{(tf.map_z(layer.z_min_mm) - tf.map_z(layer.z_max_mm)).max(1.5):.2}",
                    fill: "var(--secondary)",
                    stroke: "var(--border)",
                    stroke_width: "0.75",
                }
            }
            // Outer bottom profile polyline (captures local typing/tenting slope along cut).
            if !outer_pts.is_empty() {
                polyline {
                    points: "{outer_pts}",
                    fill: "none",
                    stroke: "var(--border-strong)",
                    stroke_width: "1.6",
                }
            }
            if show_global_bottom_ref
                && let Some(by) = deepest_y
            {
                line {
                    "data-testid": "battery-section-global-bottom",
                    x1: "{x_left:.2}",
                    y1: "{by:.2}",
                    x2: "{bracket_x:.2}",
                    y2: "{by:.2}",
                    stroke: "var(--muted-foreground)",
                    stroke_width: "0.9",
                    stroke_dasharray: "2 2",
                }
            }
            // Optional recessed pocket floor (wedge or flat-floor).
            if let Some(pocket) = pocket_pts {
                polyline {
                    points: "{pocket}",
                    fill: "none",
                    stroke: "var(--info)",
                    stroke_width: "1.4",
                    stroke_dasharray: "3 2",
                }
            }
            // Accepted floor dashed reference when available.
            if let Some(y) = accepted_floor_y {
                line {
                    x1: "{x_left:.2}",
                    y1: "{y:.2}",
                    x2: "{x_right:.2}",
                    y2: "{y:.2}",
                    stroke: "var(--muted-foreground)",
                    stroke_width: "1",
                    stroke_dasharray: "4 3",
                }
            }
            // Proposed inner floor line.
            if let Some(y) = inner_floor_y {
                line {
                    x1: "{x_left:.2}",
                    y1: "{y:.2}",
                    x2: "{x_right:.2}",
                    y2: "{y:.2}",
                    stroke: "var(--foreground)",
                    stroke_width: "1.4",
                }
            }
            // PCB cross-section spans.
            for (idx, &(a, b)) in section.pcb_spans.iter().enumerate() {
                rect {
                    key: "pcb-{idx}",
                    x: "{tf.map_s(a.min(b)):.2}",
                    y: "{pcb_y_top:.2}",
                    width: "{((tf.map_s(a.max(b)) - tf.map_s(a.min(b))).max(2.0)):.2}",
                    height: "{pcb_h:.2}",
                    fill: "var(--success-light)",
                    stroke: "var(--success)",
                    stroke_width: "1.1",
                }
            }
            // Cut-plane obstacles (excluding off-cut items).
            for (idx, obs) in section.obstacles.iter().enumerate() {
                {
                    let (fill, stroke) = obstacle_colors(obs.role, obs.is_limiting);
                    let x = tf.map_s(obs.s_min_mm.min(obs.s_max_mm));
                    let w = (tf.map_s(obs.s_min_mm.max(obs.s_max_mm)) - x).max(2.5);
                    let y = tf.map_z(obs.z_min_mm.max(obs.z_max_mm));
                    let h = (tf.map_z(obs.z_min_mm.min(obs.z_max_mm)) - y).max(2.0);
                    rsx! {
                        rect {
                            key: "obs-{idx}-{obs.id}",
                            x: "{x:.2}",
                            y: "{y:.2}",
                            width: "{w:.2}",
                            height: "{h:.2}",
                            fill: "{fill}",
                            stroke: "{stroke}",
                            stroke_width: if obs.is_limiting { "1.6" } else { "1" },
                        }
                    }
                }
            }
            // Intersected cable exit spans ((s_min, s_max), (z_min, z_max)).
            for (idx, &((s0, s1), (z0, z1))) in section.cable_spans_sz.iter().enumerate() {
                rect {
                    key: "cable-{idx}",
                    x: "{tf.map_s(s0.min(s1)):.2}",
                    y: "{tf.map_z(z0.max(z1)):.2}",
                    width: "{(tf.map_s(s0.max(s1)) - tf.map_s(s0.min(s1))).max(2.5):.2}",
                    height: "{(tf.map_z(z0.min(z1)) - tf.map_z(z0.max(z1))).max(2.0):.2}",
                    fill: "var(--primary-light)",
                    stroke: "var(--primary)",
                    stroke_width: "1",
                }
            }
            // Battery outline polygon (handles flat, tilted, and oblique cuts).
            if !battery_pts.is_empty() {
                polygon {
                    points: "{battery_pts}",
                    fill: "var(--warning-light)",
                    stroke: "var(--warning-dark)",
                    stroke_width: "1.5",
                }
            }
            // Optional clearance callout when finite.
            if let Some((cx, y0, y1, gap_label)) = clearance_bracket {
                line {
                    x1: "{cx:.2}",
                    y1: "{y0:.2}",
                    x2: "{cx:.2}",
                    y2: "{y1:.2}",
                    stroke: "var(--info)",
                    stroke_width: "1.2",
                }
                text {
                    x: "{(cx + 3.0):.2}",
                    y: "{(0.5 * (y0 + y1)):.2}",
                    fill: "var(--info)",
                    font_size: "8",
                    font_family: "var(--theme-font-mono, monospace)",
                    "{gap_label}"
                }
            }
            // Enclosure height dimension bracket + signed change.
            if let (Some(ty), Some(by), Some(label)) = (top_y, deepest_y, total_height_label.as_ref()) {
                line {
                    "data-testid": "battery-section-height-bracket",
                    x1: "{bracket_x:.2}",
                    y1: "{ty:.2}",
                    x2: "{bracket_x:.2}",
                    y2: "{by:.2}",
                    stroke: "var(--foreground)",
                    stroke_width: "1.1",
                }
                line {
                    x1: "{(bracket_x - 3.0):.2}",
                    y1: "{ty:.2}",
                    x2: "{(bracket_x + 3.0):.2}",
                    y2: "{ty:.2}",
                    stroke: "var(--foreground)",
                    stroke_width: "1.1",
                }
                line {
                    x1: "{(bracket_x - 3.0):.2}",
                    y1: "{by:.2}",
                    x2: "{(bracket_x + 3.0):.2}",
                    y2: "{by:.2}",
                    stroke: "var(--foreground)",
                    stroke_width: "1.1",
                }
                text {
                    x: "{(bracket_x + 5.0):.2}",
                    y: "{(0.5 * (ty + by) + 3.0):.2}",
                    fill: "var(--foreground)",
                    font_size: "8.5",
                    font_weight: "600",
                    font_family: "var(--theme-font-mono, monospace)",
                    "{label}"
                }
            }
            // Scale bar preserving cut-plane metric.
            line {
                x1: "{MARGIN_LEFT:.2}",
                y1: "{(SVG_HEIGHT - 11.0):.2}",
                x2: "{(MARGIN_LEFT + scale_px):.2}",
                y2: "{(SVG_HEIGHT - 11.0):.2}",
                stroke: "var(--muted-foreground)",
                stroke_width: "1.4",
            }
            text {
                x: "{(MARGIN_LEFT + scale_px + 4.0):.2}",
                y: "{(SVG_HEIGHT - 8.5):.2}",
                fill: "var(--muted-foreground)",
                font_size: "8",
                font_family: "var(--theme-font-mono, monospace)",
                "{scale_mm:.0} mm"
            }
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::cad_presentation::test_support::{
        contains_rendered_substring, contains_rendered_text, has_rendered_attr,
    };
    use boardstudio_core_mechanical::mechanical::live_interference::battery_section::{
        OffCutObstacle, SectionCutLine, SectionObstacle, SectionSandwichLayer,
    };
    use boardstudio_model::model::Vec2;

    fn sample_section(is_schematic: bool, off_cut: bool) -> BatteryVerticalSection {
        BatteryVerticalSection {
            cut_line: SectionCutLine {
                origin: Vec2 { x: 20.0, y: 20.0 },
                direction: Vec2 { x: 1.0, y: 0.0 },
                start_s_mm: -20.0,
                end_s_mm: 20.0,
                target_label: Some("SW9".to_owned()),
            },
            is_schematic,
            schematic_reason: is_schematic
                .then(|| "Board contours unavailable; proportions are schematic.".to_owned()),
            pcb_spans: vec![(-18.0, 18.0)],
            pcb_z_band: (-1.6, 0.0),
            battery_outline_sz: vec![(-10.0, -6.0), (10.0, -6.0), (10.0, -2.0), (-10.0, -2.0)],
            battery_z_band: (-6.0, -2.0),
            cable_spans_sz: vec![((10.0, 14.0), (-5.0, -3.5))],
            clearance_gap_mm: (!is_schematic).then_some(0.45),
            inner_floor_z: -6.5,
            accepted_floor_z: Some(-5.5),
            deepest_bottom_z: -8.5,
            outer_bottom_profile_sz: vec![(-20.0, -8.5), (20.0, -8.5)],
            pocket_floor_profile_sz: None,
            sandwich_layers: vec![SectionSandwichLayer {
                name: "Bottom".to_owned(),
                z_min_mm: -8.5,
                z_max_mm: -6.5,
            }],
            enclosure_top_z: 11.5,
            enclosure_height_mm: 20.0,
            accepted_enclosure_height_mm: Some(19.0),
            height_delta_mm: Some(1.0),
            max_height_mm: Some(22.0),
            obstacles: vec![SectionObstacle {
                id: "sw9".to_owned(),
                label: "SW9 pin".to_owned(),
                role: SectionObstacleRole::Stackable,
                s_min_mm: -4.0,
                s_max_mm: 4.0,
                z_min_mm: -1.55,
                z_max_mm: -1.6,
                is_limiting: true,
            }],
            off_cut_obstacles: if off_cut {
                vec![OffCutObstacle {
                    id: "m1".to_owned(),
                    label: "Mount M1".to_owned(),
                    role: SectionObstacleRole::Hardware,
                    z_min_mm: -6.0,
                    z_max_mm: -1.6,
                    cut_plane_offset_mm: Some(1.2),
                }]
            } else {
                vec![]
            },
            text_summary: vec![
                ("Cut plane".to_owned(), "Through cell and SW9".to_owned()),
                ("Total height".to_owned(), "20.0 mm (+1.0 mm)".to_owned()),
            ],
        }
    }

    #[test]
    fn collapsible_unmounts_diagram_when_closed_and_mounts_svg_plus_dl_when_open() {
        #[component]
        fn Harness(open: bool, is_schematic: bool, off_cut: bool) -> Element {
            rsx! {
                BatterySectionCard {
                    section: sample_section(is_schematic, off_cut),
                    open,
                    on_open_change: move |_| {},
                }
            }
        }

        let mut closed = VirtualDom::new_with_props(
            Harness,
            HarnessProps {
                open: false,
                is_schematic: false,
                off_cut: false,
            },
        );
        closed.rebuild_to_vec();
        assert!(has_rendered_attr(
            &closed,
            "data-testid",
            "battery-section-toggle"
        ));
        assert!(!has_rendered_attr(
            &closed,
            "data-testid",
            "battery-section-svg"
        ));
        assert!(!has_rendered_attr(
            &closed,
            "data-testid",
            "battery-section-text"
        ));

        let mut open = VirtualDom::new_with_props(
            Harness,
            HarnessProps {
                open: true,
                is_schematic: false,
                off_cut: true,
            },
        );
        open.rebuild_to_vec();
        assert!(has_rendered_attr(
            &open,
            "data-testid",
            "battery-section-svg"
        ));
        assert!(has_rendered_attr(
            &open,
            "data-testid",
            "battery-section-text"
        ));
        assert!(!has_rendered_attr(
            &open,
            "data-testid",
            "battery-section-schematic"
        ));
        assert!(has_rendered_attr(
            &open,
            "data-testid",
            "battery-section-off-cut"
        ));
        assert!(contains_rendered_substring(&open, "Mount M1"));
        assert!(contains_rendered_substring(&open, "1.2 mm off cut plane"));
        assert!(!contains_rendered_substring(&open, "1.20 mm clear"));
        assert!(contains_rendered_text(&open, "20.0 mm (+1.0 mm)"));
        assert!(contains_rendered_text(&open, "0.45 mm"));

        let mut schematic = VirtualDom::new_with_props(
            Harness,
            HarnessProps {
                open: true,
                is_schematic: true,
                off_cut: false,
            },
        );
        schematic.rebuild_to_vec();
        assert!(has_rendered_attr(
            &schematic,
            "data-testid",
            "battery-section-schematic"
        ));
        assert!(contains_rendered_text(&schematic, "Schematic"));
    }

    #[test]
    fn hides_unavailable_clearance_and_height_when_non_finite() {
        #[component]
        fn Harness() -> Element {
            let mut section = sample_section(false, false);
            section.clearance_gap_mm = None;
            section.enclosure_height_mm = f64::NAN;
            section.accepted_floor_z = None;
            rsx! {
                BatterySectionCard {
                    section,
                    open: true,
                    on_open_change: move |_| {},
                }
            }
        }
        let mut dom = VirtualDom::new(Harness);
        dom.rebuild_to_vec();
        assert!(!contains_rendered_text(&dom, "NaN"));
        assert!(!contains_rendered_text(&dom, "0.45 mm"));
    }

    fn rendered_attr_for_testid(dom: &VirtualDom, testid: &str, attr_name: &str) -> Option<String> {
        use crate::cad_presentation::test_support::element_attr;
        use dioxus::core::{DynamicNode, TemplateNode, VNode};

        fn visit(
            dom: &VirtualDom,
            node: &VNode,
            roots: &[TemplateNode],
            testid: &str,
            attr_name: &str,
        ) -> Option<String> {
            for root in roots {
                match root {
                    TemplateNode::Element {
                        attrs, children, ..
                    } => {
                        if element_attr(node, attrs, "data-testid").as_deref() == Some(testid)
                            && let Some(val) = element_attr(node, attrs, attr_name)
                        {
                            return Some(val);
                        }
                        if let Some(val) = visit(dom, node, children, testid, attr_name) {
                            return Some(val);
                        }
                    }
                    TemplateNode::Dynamic { id } => match &node.dynamic_nodes[*id] {
                        DynamicNode::Fragment(nodes) => {
                            for child in nodes {
                                if let Some(val) =
                                    visit(dom, child, child.template.roots, testid, attr_name)
                                {
                                    return Some(val);
                                }
                            }
                        }
                        DynamicNode::Component(child) => {
                            if let Some(scope) = child.mounted_scope(*id, node, dom) {
                                let root = scope.root_node();
                                if let Some(val) =
                                    visit(dom, root, root.template.roots, testid, attr_name)
                                {
                                    return Some(val);
                                }
                            }
                        }
                        _ => {}
                    },
                    TemplateNode::Text { .. } => {}
                }
            }
            None
        }

        let root = dom.base_scope().root_node();
        visit(dom, root, root.template.roots, testid, attr_name)
    }

    #[test]
    fn height_bracket_uses_global_deepest_bottom_distinct_from_local_cut_profile() {
        #[component]
        fn Harness(is_schematic: bool) -> Element {
            let mut section = sample_section(is_schematic, false);
            section.outer_bottom_profile_sz = vec![(-20.0, -8.5), (20.0, -8.5)];
            section.deepest_bottom_z = -12.5;
            section.enclosure_top_z = 7.5;
            section.enclosure_height_mm = 20.0;
            rsx! {
                BatterySectionCard {
                    section,
                    open: true,
                    on_open_change: move |_| {},
                }
            }
        }
        let mut dom = VirtualDom::new_with_props(
            Harness,
            HarnessProps {
                is_schematic: false,
            },
        );
        dom.rebuild_to_vec();
        assert!(has_rendered_attr(
            &dom,
            "data-testid",
            "battery-section-global-bottom"
        ));
        let tf = SectionTransform::from_section(&{
            let mut s = sample_section(false, false);
            s.outer_bottom_profile_sz = vec![(-20.0, -8.5), (20.0, -8.5)];
            s.deepest_bottom_z = -12.5;
            s.enclosure_top_z = 7.5;
            s
        })
        .unwrap();
        let expected_y1 = format!("{:.2}", tf.map_z(7.5));
        let expected_y2 = format!("{:.2}", tf.map_z(-12.5));
        let local_y = format!("{:.2}", tf.map_z(-8.5));
        assert_ne!(expected_y2, local_y);
        assert_eq!(
            rendered_attr_for_testid(&dom, "battery-section-height-bracket", "y1").as_deref(),
            Some(expected_y1.as_str())
        );
        assert_eq!(
            rendered_attr_for_testid(&dom, "battery-section-height-bracket", "y2").as_deref(),
            Some(expected_y2.as_str())
        );

        let mut schematic =
            VirtualDom::new_with_props(Harness, HarnessProps { is_schematic: true });
        schematic.rebuild_to_vec();
        assert!(!has_rendered_attr(
            &schematic,
            "data-testid",
            "battery-section-global-bottom"
        ));
        assert!(!has_rendered_attr(
            &schematic,
            "data-testid",
            "battery-section-height-bracket"
        ));
    }

    #[test]
    fn rerendering_open_section_updates_summary_without_key_panic() {
        use boardstudio_web_ui_model::store::PtrRc;
        use std::cell::Cell;
        use std::rc::Rc;

        #[component]
        fn Harness(slot: PtrRc<Cell<Option<Signal<BatteryVerticalSection>>>>) -> Element {
            let sig = use_signal(|| sample_section(false, true));
            slot.0.set(Some(sig));
            rsx! {
                BatterySectionCard {
                    section: sig(),
                    open: true,
                    on_open_change: move |_| {},
                }
            }
        }

        let slot = PtrRc(Rc::new(Cell::new(None)));
        let mut dom = VirtualDom::new_with_props(Harness, HarnessProps { slot: slot.clone() });
        dom.rebuild_to_vec();
        assert!(contains_rendered_text(&dom, "20.0 mm (+1.0 mm)"));

        let mut sig = slot.0.get().expect("harness initialized section signal");
        let mut next = sample_section(false, false);
        next.obstacles.push(SectionObstacle {
            id: "sw9".to_owned(),
            label: "SW10".to_owned(),
            role: SectionObstacleRole::Stackable,
            s_min_mm: -8.0,
            s_max_mm: -4.0,
            z_min_mm: -3.6,
            z_max_mm: -1.6,
            is_limiting: false,
        });
        next.text_summary = vec![
            ("Cut plane".to_owned(), "Through cell and SW10".to_owned()),
            ("Inner floor".to_owned(), "-6.5 mm".to_owned()),
            ("Total height".to_owned(), "19.0 mm (Unchanged)".to_owned()),
        ];
        sig.set(next);
        dom.render_immediate_to_vec();
        assert!(contains_rendered_text(&dom, "19.0 mm (Unchanged)"));

        let mut shrunk = sample_section(true, false);
        shrunk.obstacles.clear();
        shrunk.text_summary = vec![("Cut plane".to_owned(), "Schematic fallback".to_owned())];
        sig.set(shrunk);
        dom.render_immediate_to_vec();
        assert!(contains_rendered_text(&dom, "Schematic fallback"));
    }
}
