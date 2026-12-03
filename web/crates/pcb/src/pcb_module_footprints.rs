//! Read-only daughterboard artwork in resolved host coordinates.
//! Source pads remain module-owned; presentation never creates host circuitry.
use super::LayerVisibility;
use boardstudio_application::AcceptedSnapshot;
use boardstudio_model::model::{Pad, Severity, Vec2};
use boardstudio_web_ui_shared::footprint_graphics::{
    PadRenderStyle, pad_transform, render_pad_contents,
};
use boardstudio_web_ui_shared::svg_points::polygon_points;
use dioxus::prelude::*;
use std::collections::BTreeSet;

pub fn default_hidden_layers() -> BTreeSet<String> {
    [
        "module-outlines",
        "module-clearances",
        "module-holes",
        "module-standoffs",
        "module-findings",
        "module-fab-front",
        "module-fab-back",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

#[derive(Props, Clone, PartialEq)]
pub struct ModuleSourceFootprintsProps {
    module_id: String,
    snapshot: AcceptedSnapshot,
    on_select: EventHandler<String>,
}

#[component]
pub fn ModuleSourceFootprints(props: ModuleSourceFootprintsProps) -> Element {
    let visibility = use_context::<LayerVisibility>();
    let hidden = (visibility.modules_hidden)();
    let host_hidden = (visibility.hidden)();
    let on_select = props.on_select;
    let Some(module) = props
        .snapshot
        .scene
        .module_scenes
        .iter()
        .find(|module| module.id == props.module_id)
    else {
        return rsx! {};
    };
    let module_label = props
        .snapshot
        .document
        .modules
        .iter()
        .find(|instance| instance.id == props.module_id)
        .and_then(|instance| {
            props
                .snapshot
                .document
                .module_definitions
                .iter()
                .find(|definition| definition.id == instance.definition_id)
                .map(|definition| definition.name.clone())
        })
        .unwrap_or_else(|| props.module_id.clone());
    rsx! {
        g {
            class: "focus-visible:outline-2 focus-visible:outline-primary focus-visible:outline-offset-2",
            "data-module-id": "{props.module_id}",
            role: "button",
            tabindex: "0",
            "aria-label": "Select mounted module {module_label}",
            style: "cursor: pointer",
            onpointerdown: move |event: PointerEvent| event.stop_propagation(),
            onclick: { let id = props.module_id.clone(); move |_| on_select.call(id.clone()) },
            onkeydown: { let id = props.module_id.clone(); move |event: KeyboardEvent| {
                if event.key() == Key::Enter || event.key() == Key::Character(" ".into()) {
                    event.prevent_default();
                    on_select.call(id.clone());
                }
            } },
            if !hidden.contains("module-outlines") {
                for (index, outline) in module.board.iter().enumerate() {
                    polygon {
                        key: "outline-{index}",
                        class: "fill-none stroke-primary stroke-[0.22]",
                        points: polygon_points(&outline.points),
                    }
                }
            }
            if !hidden.contains("module-clearances") {
                for volume in module.volumes.iter().chain(&module.openings) {
                    polygon {
                        key: "clearance-{volume.id}", class: "fill-[#db9d49]/[0.045] stroke-warning-dark stroke-[0.18]",
                        points: polygon_points(&volume.geometry.points), "data-qualified": "{volume.qualified}",
                    }
                }
            }
            if !hidden.contains("module-holes") {
                for mount in &module.mounts {
                    g { key: "hole-{mount.source_id}", class: "[&_circle]:fill-canvas [&_circle]:stroke-primary [&_circle]:stroke-[0.22] [&_path]:fill-none [&_path]:stroke-primary [&_path]:stroke-[0.14]",
                        title { "Module mounting hole {mount.source_id} · source drill {mount.diameter} mm" }
                        circle { cx: "{mount.at.x}", cy: "{mount.at.y}", r: "{mount.diameter / 2.0}" }
                        path { d: "M{mount.at.x - mount.diameter / 2.0} {mount.at.y}h{mount.diameter}M{mount.at.x} {mount.at.y - mount.diameter / 2.0}v{mount.diameter}" }
                    }
                }
            }
            if !hidden.contains("module-standoffs") {
                for (index, support) in module.mount_supports.iter().enumerate() {
                    g { key: "support-{support.mount_id}-{index}", class: "[&_circle]:fill-[#69b5a8]/[0.14] [&_circle]:stroke-primary [&_circle]:stroke-[0.22]",
                        title { "Designer-selected support at {support.mount_id} · outer diameter {support.outer_diameter} mm · hole {support.hole_diameter} mm · Z {support.z} mm · height {support.height} mm" }
                        circle { cx: "{support.at.x}", cy: "{support.at.y}", r: "{support.outer_diameter / 2.0}" }
                        circle { class: "!fill-canvas", cx: "{support.at.x}", cy: "{support.at.y}", r: "{support.hole_diameter / 2.0}" }
                    }
                }
            }
            if !hidden.contains("module-footprints") {
                for footprint in &module.footprints {
                    {
                        let back = footprint.side == boardstudio_model::model::Side::Back;
                        let side_transform = if back { "scale(-1 1)" } else { "" };
                        let pose = footprint.pose;
                        let copper = if back { "B.Cu" } else { "F.Cu" };
                        let opposite = if back { "F.Cu" } else { "B.Cu" };
                        rsx! {
                            g {
                                key: "{footprint.id}",
                                class: "opacity-[0.86]",
                                transform: "translate({pose.at.x} {pose.at.y}) rotate({pose.rotation}) {side_transform}",
                                "data-source-part": "{footprint.source_part_id}",
                                polygon {
                                    class: if host_hidden.contains("Courtyards") { "fill-transparent stroke-none" } else { "fill-transparent stroke-geometry-outline stroke-[0.15]" },
                                    points: polygon_points(&footprint.courtyard),
                                }
                                for (index, surface) in footprint.surfaces.iter().enumerate() {
                                    {
                                        let front = surface.layer.starts_with("F.");
                                        let silk = surface.layer.ends_with(".SilkS");
                                        let visibility_id = match (silk, front) {
                                            (true, true) => "module-silkscreen-front",
                                            (true, false) => "module-silkscreen-back",
                                            (false, true) => "module-fab-front",
                                            (false, false) => "module-fab-back",
                                        };
                                        let is_reference = !surface.text.is_empty() && surface.text == footprint.reference;
                                        let visible = !hidden.contains(visibility_id)
                                            && !host_hidden.contains(&surface.layer)
                                            && !(is_reference && host_hidden.contains("References"));
                                        let stroke = if silk { "stroke-geometry-label" } else { "stroke-geometry-graphic" };
                                        let origin = surface.points.first().copied().unwrap_or_default();
                                        let size = if surface.text_size == 0.0 { 1.0 } else { surface.text_size };
                                        let width = if surface.width == 0.0 { 0.15 } else { surface.width };
                                        rsx! {
                                            if visible {
                                                if !surface.text.is_empty() {
                                                    text {
                                                        key: "surface-{index}", class: "fill-geometry-label stroke-none pointer-events-none",
                                                        "data-source-layer": "{surface.layer}",
                                                        x: "{origin.x}", y: "{origin.y}", font_size: "{size}",
                                                        transform: "rotate({surface.rotation} {origin.x} {origin.y}) scale(1,-1)",
                                                        "{surface.text}"
                                                    }
                                                } else if surface.filled {
                                                    polygon {
                                                        key: "surface-{index}", class: "fill-[#becbd0]/[0.08] {stroke} stroke-[0.15] pointer-events-none",
                                                        "data-source-layer": "{surface.layer}", points: polygon_points(&surface.points),
                                                    }
                                                } else {
                                                    path {
                                                        key: "surface-{index}", class: "fill-none {stroke} stroke-[0.15] pointer-events-none",
                                                        "data-source-layer": "{surface.layer}", d: path(&surface.points), stroke_width: "{width}",
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                for pad in &footprint.pads {
                                    {
                                        let copper_visible = !host_hidden.contains("Pads")
                                            && (!host_hidden.contains(copper) || (pad.drill.is_some() && !host_hidden.contains(opposite)));
                                        let rendered_pad = Pad {
                                            id: pad.id.clone(), number: pad.number.clone(), at: pad.at,
                                            size: pad.size, shape: pad.shape.clone(), drill: pad.drill,
                                            rotation: pad.rotation, plated: None, side: None, net_id: None,
                                        };
                                        let transform = pad_transform(&rendered_pad);
                                        rsx! {
                                            g { key: "{pad.id}", class: "[&_rect]:fill-geometry-part [&_rect]:[fill-opacity:0.6] [&_rect]:stroke-card [&_rect]:stroke-[0.08]", "data-pad-number": "{pad.number}",
                                                transform: "{transform}",
                                                {render_pad_contents(&rendered_pad, PadRenderStyle {
                                                    show_copper: copper_visible,
                                                    show_drill: !host_hidden.contains("Holes"),
                                                    show_number: false,
                                                    copper_layer: None, drill_layer: None, rect_class: None,
                                                    drill_class: "fill-canvas stroke-none",
                                                    require_positive_drill: false,
                                                })}
                                            }
                                        }
                                    }
                                }
                                if !host_hidden.contains("References") && !footprint.surfaces.iter().any(|surface| surface.text == footprint.reference) {
                                    text { class: "fill-geometry-label stroke-none font-mono text-[1px] [text-anchor:middle] pointer-events-none", x: "0", y: "-2", "{footprint.reference}" }
                                }
                                title { "{footprint.reference} · {footprint.name} · source module footprint" }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn PcbFindingMarkers(snapshot: AcceptedSnapshot, board_id: String) -> Element {
    let visibility = use_context::<LayerVisibility>();
    let module_findings_hidden = (visibility.modules_hidden)().contains("module-findings");
    let module_ids = snapshot
        .document
        .modules
        .iter()
        .filter(|module| module.host_board_id == board_id)
        .map(|module| module.id.as_str())
        .collect::<BTreeSet<_>>();
    // Mirror Workbench.tsx's moduleFindingIds projection: classify every
    // finding against mounted-module instance IDs on this host board, then
    // hide only those error markers when the module layer is off. Host error
    // markers stay visible in PCB independently of module-layer visibility.
    let module_finding_ids = snapshot
        .scene
        .findings
        .iter()
        .filter(|finding| {
            finding
                .target_ids
                .iter()
                .any(|id| module_ids.contains(id.as_str()))
        })
        .map(|finding| finding.id.as_str())
        .collect::<BTreeSet<_>>();
    let visible_error_ids = snapshot
        .scene
        .findings
        .iter()
        .filter(|finding| {
            finding.severity == Severity::Error
                && !(module_findings_hidden && module_finding_ids.contains(finding.id.as_str()))
        })
        .map(|finding| finding.id.as_str())
        .collect::<BTreeSet<_>>();
    rsx! {
        for marker in snapshot.scene.finding_markers.iter().filter(|marker| {
            marker.board_id == board_id
                && visible_error_ids.contains(marker.finding_id.as_str())
        }) {
            g {
                key: "{marker.finding_id}",
                class: "wb-outline-finding",
                "data-finding-id": "{marker.finding_id}",
                for (index, contour) in marker.contours.iter().enumerate() {
                    polygon { key: "contour-{index}", points: polygon_points(&contour.points) }
                }
            }
        }
    }
}

fn path(points: &[Vec2]) -> String {
    points
        .iter()
        .enumerate()
        .map(|(index, point)| {
            let command = if index == 0 { 'M' } else { 'L' };
            format!("{command}{} {}", point.x, point.y)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_application::{SessionEpoch, SnapshotToken};
    use boardstudio_model::model::{CaseOpening, ProjectDoc, ResolvedModule, SceneDelta};
    use std::{cell::RefCell, rc::Rc, sync::Arc};

    #[derive(Clone, Default)]
    struct VisibilityStash(Rc<RefCell<Option<LayerVisibility>>>);

    #[derive(Props, Clone, PartialEq)]
    struct ModuleFootprintFixtureProps {
        snapshot: AcceptedSnapshot,
    }

    #[component]
    fn ModuleFootprintFixture(props: ModuleFootprintFixtureProps) -> Element {
        let hidden = use_signal(BTreeSet::new);
        let modules_hidden = use_signal(default_hidden_layers);
        let footprints = use_signal(|| true);
        let visibility = LayerVisibility {
            hidden,
            modules_hidden,
            footprints,
        };
        use_context_provider(|| visibility);
        if let Some(stash) = try_use_context::<VisibilityStash>() {
            *stash.0.borrow_mut() = Some(visibility);
        }
        let on_select = use_callback(|_: String| {});
        rsx! {
            svg {
                ModuleSourceFootprints {
                    module_id: "mod-1".to_owned(),
                    snapshot: props.snapshot.clone(),
                    on_select,
                }
            }
        }
    }

    #[test]
    fn toggling_modules_hidden_updates_rendered_module_footprints() {
        use boardstudio_model::model::Readiness;
        let mut scene = SceneDelta {
            module_scenes: vec![],
            revision: 1,
            transaction_id: String::new(),
            changed_ids: vec![],
            transforms: vec![],
            matrix_scenes: vec![],
            contours: vec![],
            board_contours: vec![],
            board_readiness: vec![],
            board_outline_scenes: vec![],
            finding_markers: vec![],
            findings: vec![],
            readiness: Readiness {
                layout: true,
                outline: true,
                pcb: true,
                case_ready: true,
            },
        };
        scene.module_scenes.push(ResolvedModule {
            id: "mod-1".to_owned(),
            definition_id: "def-1".to_owned(),
            at: Vec2::default(),
            rotation: 0.0,
            midplane_z: 0.0,
            flipped: false,
            board: vec![CaseOpening {
                points: vec![
                    Vec2 { x: 0.0, y: 0.0 },
                    Vec2 { x: 10.0, y: 0.0 },
                    Vec2 { x: 10.0, y: 10.0 },
                ],
                z: 0.0,
                height: 1.6,
            }],
            board_holes: Vec::new(),
            pcb_source: None,
            round_drills: Vec::new(),
            volumes: Vec::new(),
            openings: Vec::new(),
            mounts: Vec::new(),
            mount_supports: Vec::new(),
            footprints: Vec::new(),
            models: Vec::new(),
            gates: Vec::new(),
        });
        let snapshot = AcceptedSnapshot {
            token: SnapshotToken(1),
            session_epoch: SessionEpoch(1),
            document: Arc::new(ProjectDoc::empty("pcb-mod", "PCB Module")),
            scene: Arc::new(scene),
        };
        let stash = VisibilityStash::default();
        let mut dom = VirtualDom::new_with_props(
            ModuleFootprintFixture,
            ModuleFootprintFixtureProps { snapshot },
        );
        dom.provide_root_context(stash.clone());
        let initial = format!("{:?}", dom.rebuild_to_vec());
        assert!(!initial.contains("0,0 10,0 10,10"));

        let visibility = stash.0.borrow().expect("visibility captured");
        let mut modules_hidden = visibility.modules_hidden;
        modules_hidden.with_mut(|set| {
            set.remove("module-outlines");
        });
        let shown = format!("{:?}", dom.render_immediate_to_vec());
        assert!(
            shown.contains("0,0 10,0 10,10"),
            "expected module outline polygon after unhiding: {shown}"
        );

        modules_hidden.with_mut(|set| {
            set.insert("module-outlines".to_owned());
        });
        let hidden_again = format!("{:?}", dom.render_immediate_to_vec());
        assert!(!hidden_again.contains("0,0 10,0 10,10"));
    }
}
