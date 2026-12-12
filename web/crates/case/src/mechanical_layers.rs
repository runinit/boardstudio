//! Resolved stack, per-layer measurements and gasket support measurements.
use crate::mechanical_projection::{
    MechanicalLayerRow, body_role_slug, live_dimension_value, stackup_preview_rows_with_stack,
};
use crate::mechanical_rules::{GASKET_SUPPORT_LENGTH, GASKET_SUPPORT_WIDTH};
use crate::mechanical_settings::{
    Fields, MechanicalGasketSupportRow, MechanicalSettingsPatch, Sender, dimension, finding_list,
    number,
};
use boardstudio_core_mechanical::mechanical::change::GasketSupportChange;
use boardstudio_model::model::{BodyRole, Finding, MechanicalAssembly, MechanicalConfiguration};
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertVariant},
    button::{Button, ButtonSize, ButtonVariant},
    callout::Callout,
    toggle_group::{ToggleGroup, ToggleItem},
};
use dioxus::prelude::*;
use std::{collections::HashSet, rc::Rc};

/// The stack layers drawn to scale, each labelled with its thickness. Resolved
/// descriptors render as dynamic Z-sorted rows; otherwise the configured dimensions stand in.
#[component]
pub(crate) fn StackupPreview(
    configuration: Rc<MechanicalConfiguration>,
    assembly: Option<Rc<MechanicalAssembly>>,
) -> Element {
    if let Some(resolved) = assembly
        .as_deref()
        .filter(|assembly| !assembly.part_descriptors.is_empty())
    {
        let rows = stackup_preview_rows_with_stack(
            &resolved.part_descriptors,
            &resolved.stack,
            configuration.pcb_thickness,
        );
        let height = 12 + rows.len() * 24;
        return rsx! {
            figure { class: "m-0 mb-3 [&_svg]:block [&_svg]:max-h-[180px] [&_svg]:w-full [&_rect]:fill-surface [&_rect]:stroke-primary [&_text]:fill-foreground [&_text]:text-[11px]",
                svg { view_box: "0 0 240 {height}", role: "img", "aria-label": "Mechanical stackup preview",
                    for (index, row) in rows.iter().enumerate() {
                        g { key: "{row.id}", "data-layer": row.label.clone(), "data-role": body_role_slug(row.role),
                            rect { x: "8", y: "{8 + index * 24}", width: "64", height: "{(row.thickness * 4.0).clamp(3.0, 18.0)}", rx: "2" }
                            text { x: "84", y: "{20 + index * 24}", "{row.label} · {row.thickness:.2} mm" }
                        }
                    }
                }
                figcaption { "Stackup preview · layer thicknesses labelled" }
            }
        };
    }
    let c = &configuration;
    let rows = [
        ("Plate", c.plate_thickness),
        ("Plate foam", c.plate_foam_thickness),
        (
            "Switch clearance",
            (c.plate_to_pcb - c.plate_foam_thickness).max(0.0),
        ),
        ("PCB", c.pcb_thickness),
        ("Bottom foam", c.bottom_foam_thickness),
        ("Bottom", c.bottom_thickness),
    ];
    rsx! {
        figure { class: "m-0 mb-3 [&_svg]:block [&_svg]:max-h-[180px] [&_svg]:w-full [&_rect]:fill-surface [&_rect]:stroke-primary [&_text]:fill-foreground [&_text]:text-[11px]",
            svg { view_box: "0 0 240 156", role: "img", "aria-label": "Mechanical stackup preview",
                for (index, (name, thickness)) in rows.iter().enumerate().filter(|(_, (_, thickness))| *thickness > 0.0) {
                    g { "data-layer": *name,
                        rect { x: "8", y: "{8 + index * 24}", width: "64", height: "{(thickness * 4.0).clamp(3.0, 18.0)}", rx: "2" }
                        text { x: "84", y: "{20 + index * 24}", "{name} · {thickness:.2} mm" }
                    }
                }
            }
            figcaption { "Stackup preview · layer thicknesses labelled" }
        }
    }
}

/// Single display row in `Resolved stack height`: either a discrete stack layer
/// or a Z-plane summary of all gaskets sitting on that plane.
#[derive(Clone, PartialEq)]
pub(crate) struct ResolvedStackRow {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) thickness: f64,
    pub(crate) z: f64,
    pub(crate) is_previous: bool,
    pub(crate) gasket_count: usize,
}

/// Collapses individual gasket pads into one summary row per Z plane so the
/// stack list stays readable while still showing where gaskets sit in Z.
pub(crate) fn resolved_stack_rows(layers: &[MechanicalLayerRow]) -> Vec<ResolvedStackRow> {
    let mut rows = Vec::with_capacity(layers.len());
    // Group gaskets by quantized (z, thickness) in 0.01 mm steps so upper and
    // lower gasket planes stay separate while coplanar pads collapse into one row.
    let mut gasket_planes: Vec<(i64, i64, usize, usize, f64, f64, bool)> = Vec::new();
    for layer in layers {
        let is_gasket = layer.id == "gaskets" || layer.id.starts_with("gasket:");
        if is_gasket {
            let z_key = (layer.z * 100.0).round() as i64;
            let t_key = (layer.thickness * 100.0).round() as i64;
            let is_upper = layer.id.contains("upper");
            let is_lower = layer.id.contains("lower");
            if let Some(plane) = gasket_planes
                .iter_mut()
                .find(|p| p.0 == z_key && p.1 == t_key)
            {
                plane.2 += 1;
                if is_upper {
                    plane.3 += 1;
                }
                plane.6 |= layer.is_previous;
            } else {
                gasket_planes.push((
                    z_key,
                    t_key,
                    1,
                    usize::from(is_upper && !is_lower),
                    layer.z,
                    layer.thickness,
                    layer.is_previous,
                ));
            }
            continue;
        }
        rows.push(ResolvedStackRow {
            id: layer.id.clone(),
            label: layer.label.clone(),
            thickness: layer.thickness,
            z: layer.z,
            is_previous: layer.is_previous,
            gasket_count: 0,
        });
    }
    let multi_plane = gasket_planes.len() > 1;
    for (_, _, count, upper_count, z, thickness, is_previous) in gasket_planes {
        let base_label = if multi_plane {
            if upper_count > 0 {
                "Upper gaskets"
            } else {
                "Lower gaskets"
            }
        } else {
            "Gaskets"
        };
        rows.push(ResolvedStackRow {
            id: "gaskets".to_owned(),
            label: format!("{base_label} ({count})"),
            thickness,
            z,
            is_previous,
            gasket_count: count,
        });
    }
    rows.sort_by(|a, b| (b.z + b.thickness).total_cmp(&(a.z + a.thickness)));
    rows
}

#[component]
pub(crate) fn ResolvedStack(
    layers: Rc<[MechanicalLayerRow]>,
    selected: String,
    on_select_layer: EventHandler<String>,
) -> Element {
    let stack_rows = resolved_stack_rows(&layers);
    if stack_rows.is_empty() {
        return rsx! { div { role: "status", Callout { "The stack appears after the current revision resolves." } } };
    }
    rsx! {
        ToggleGroup {
            aria_label: "Resolved mechanical layers", horizontal: false, class: "w-full flex-col",
            pressed: Some(stack_rows.iter().position(|row| row.id == selected).into_iter().collect::<HashSet<_>>()),
            on_pressed_change: {
                let stack_rows = stack_rows.clone();
                move |next: HashSet<usize>| on_select_layer.call(next.iter().next().and_then(|index| stack_rows.get(*index)).map(|row| row.id.clone()).unwrap_or_default())
            },
            for (index, row) in stack_rows.iter().enumerate() {
                ToggleItem { key: "{row.id}-{index}", index, class: "w-full h-auto flex-wrap justify-start py-2",
                    aria_label: format!("{}, {:.2} mm, Z {:.2}{}", row.label, row.thickness, row.z, if row.is_previous { ", previous revision" } else { "" }),
                    strong { "{row.label}" }
                    span { "{row.thickness:.2} mm" }
                    small { "Z {row.z:.2}" }
                    if row.is_previous { small { "Previous revision" } }
                }
            }
        }
    }
}

#[component]
pub(crate) fn ContextualLayerInspector(
    configuration: Rc<MechanicalConfiguration>,
    layer: MechanicalLayerRow,
    editable: bool,
    banner: Element,
    findings: Rc<[Finding]>,
    send: Sender,
    on_select_layer: EventHandler<String>,
    on_show_finding: EventHandler<String>,
) -> Element {
    rsx! {
        section { class: "grid gap-3 [&_h3]:m-0 [&_p]:m-0", aria_label: "Mechanical stack settings",
            Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, onclick: move |_| on_select_layer.call(String::new()), "Assembly settings" }
            h2 { "{layer.label}" }
            if layer.is_previous { div { role: "status", Callout { "Showing previous generated geometry. Measurements describe the prior accepted revision; settings below reflect the current configuration." } } }
            {banner}
            Fields { editable,
                for descriptor in layer.editable_fields.iter() {
                    {dimension(
                        &descriptor.label,
                        descriptor.field,
                        live_dimension_value(&configuration, descriptor.field, descriptor.value),
                        {
                            let field = descriptor.field;
                            move |value| send.send(MechanicalSettingsPatch::SetDimension { field, value })
                        },
                    )}
                }
            }
            if let Some(thickness) = layer.resolved_body_thickness { p { class: "text-muted-foreground text-sm", "Resolved thickness {thickness:.2} mm." } }
            if configuration.architecture.is_gasket()
                && matches!(layer.role, Some(BodyRole::TopCase | BodyRole::BottomCase))
            {
                Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, onclick: move |_| on_select_layer.call(String::new()), "Edit shared closure hardware" }
            }
            FitIssues { findings, on_show_finding }
        }
    }
}

#[component]
fn FitIssues(findings: Rc<[Finding]>, on_show_finding: EventHandler<String>) -> Element {
    if !findings
        .iter()
        .any(|finding| finding.severity == boardstudio_model::model::Severity::Error)
    {
        return rsx! {};
    }
    rsx! { section { class: "grid gap-2 border-t border-border py-2.5", aria_label: "Fit issues", h3 { "Fit issues" } {finding_list(&findings, on_show_finding, true)} } }
}

#[component]
pub(crate) fn GasketSupportInspector(
    support: MechanicalGasketSupportRow,
    pcb_tab: bool,
    supports: Rc<[MechanicalGasketSupportRow]>,
    editable: bool,
    banner: Element,
    findings: Rc<[Finding]>,
    send: Sender,
    on_select_layer: EventHandler<String>,
    on_show_finding: EventHandler<String>,
) -> Element {
    // A linked support resizes together with its mirrored pair.
    let anchors: Vec<_> = supports
        .iter()
        .filter(|candidate| {
            candidate.id == support.id
                || (!support.unlinked
                    && (support.pair_id.as_deref() == Some(candidate.id.as_str())
                        || candidate.pair_id.as_deref() == Some(support.id.as_str()))
                    && !candidate.unlinked)
        })
        .map(MechanicalGasketSupportRow::saved_anchor)
        .collect();
    let index = supports
        .iter()
        .position(|candidate| candidate.id == support.id)
        .unwrap_or_default()
        + 1;
    rsx! {
        section { class: "grid gap-3 [&_h3]:m-0 [&_p]:m-0", aria_label: "Mechanical stack settings",
            Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, onclick: move |_| on_select_layer.call(String::new()), "Assembly settings" }
            h2 { "Gasket {index}" }
            if support.is_previous {
                div { role: "status", Callout { "Showing previous generated geometry. Gasket measurements cannot be edited until the current assembly resolves." } }
            } else {
                if support.unlinked {
                    p { class: "text-muted-foreground text-sm", "This gasket is unlinked from its pair." }
                } else if support.pair_id.is_some() {
                    p { class: "text-muted-foreground text-sm", "Matching supports in this pair resize together." }
                }
                if let Some(error) = support.fit_error.as_deref() {
                    Alert { variant: AlertVariant::Destructive, "{error} Preview and export stay blocked until it fits." }
                } else {
                    p { class: "text-muted-foreground text-sm", "Fits at this position." }
                }
                {banner}
                if pcb_tab {
                    p { class: "text-muted-foreground text-sm", "The PCB tab footprint sets this contact to {support.length:.2} × {support.width:.2} mm." }
                } else {
                    Fields { editable,
                        {number("Cut length", "mm", GASKET_SUPPORT_LENGTH, support.length, { let (id, anchors) = (support.id.clone(), anchors.clone()); move |value| send.send(MechanicalSettingsPatch::GasketSupport(GasketSupportChange::SetLength { support_id: id.clone(), anchors: anchors.clone(), value })) })}
                        {number("Pad width", "mm", GASKET_SUPPORT_WIDTH, support.width, { let (id, anchors) = (support.id.clone(), anchors.clone()); move |value| send.send(MechanicalSettingsPatch::GasketSupport(GasketSupportChange::SetWidth { support_id: id.clone(), anchors: anchors.clone(), value })) })}
                    }
                    p { class: "text-muted-foreground text-sm", "Use 10 mm increments with a 20 mm minimum cut length." }
                }
                Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, onclick: move |_| on_select_layer.call("gaskets".to_owned()), "All gasket settings" }
                FitIssues { findings, on_show_finding }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::resolved_stack_rows;
    use crate::mechanical_projection::MechanicalLayerRow;
    use boardstudio_model::model::BodyRole;

    fn row(
        id: &str,
        label: &str,
        z: f64,
        thickness: f64,
        role: Option<BodyRole>,
    ) -> MechanicalLayerRow {
        MechanicalLayerRow {
            id: id.into(),
            label: label.into(),
            z,
            thickness,
            resolved_body_thickness: None,
            is_previous: false,
            role,
            editable_fields: vec![],
            process_configurable: false,
            preset_configurable: false,
            thickness_configurable: false,
        }
    }

    #[test]
    fn resolved_stack_rows_collapses_gaskets_per_plane_with_counts() {
        let layers = vec![
            row("top", "Top case", 6.7, 4.4, Some(BodyRole::TopCase)),
            row("gasket:left-0-upper", "gasket left 0 upper", 5.0, 1.7, None),
            row("gasket:left-1-upper", "gasket left 1 upper", 5.0, 1.7, None),
            row(
                "gasket:left-0-lower",
                "gasket left 0 lower",
                -3.0,
                1.7,
                None,
            ),
            row("pcb", "PCB", -1.6, 1.6, None),
        ];
        let collapsed = resolved_stack_rows(&layers);
        assert_eq!(collapsed.len(), 4);
        assert_eq!(collapsed[0].label, "Top case");
        assert_eq!(collapsed[1].label, "Upper gaskets (2)");
        assert_eq!(collapsed[1].id, "gaskets");
        assert_eq!(collapsed[2].label, "PCB");
        assert_eq!(collapsed[3].label, "Lower gaskets (1)");
        assert_eq!(collapsed[3].id, "gaskets");
    }
}
