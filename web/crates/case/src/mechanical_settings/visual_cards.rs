//! Visual cross-section option cards for Case mechanical settings.
//!
//! Renders the 104×40 cross-section SVG diagrams and data-driven 2-column
//! [`VisualChoiceGrid`] pickers styled by `.case-option-*` / `.case-section-*`
//! rules in `web/assets/docks.css`.
use boardstudio_web_ui_shared::ui::icons::Check;
use dioxus::prelude::*;

/// Cross-section SVG diagram rendered inside a visual choice card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CaseSectionDiagram {
    RecessedPreset,
    TopPreset,
    FloatingPreset,
    TabbedPreset,
    SandwichPreset,
    Tray,
    TrayLow,
    Top,
    Gasket,
    Sandwich,
    BottomTray,
    FlatSheet,
    CarrierPlate,
    CarrierPcb,
    GasketPoron,
    GasketSock,
    Tadpole,
    ORing,
    LeafSpring,
    PlateFull,
    Plateless,
    ClosureScrews,
    ClosureMagnets,
    ProcessPrinted,
    ProcessCnc,
    CutSheet,
    Fr4,
}

const SHELL: &str = "case-section-shell";
const PLATE: &str = "case-option-plate";
const PCB: &str = "case-section-pcb";
const PAD: &str = "case-section-pad";
const GAP: &str = "case-section-gap";

fn diagram_paths(diagram: CaseSectionDiagram) -> &'static [(&'static str, &'static str)] {
    use CaseSectionDiagram::*;
    match diagram {
        RecessedPreset => &[
            (SHELL, "M8 5h7v15h13v5H15v7h74v-7H76v-5h13V5h7v33H8z"),
            (PLATE, "M20 18h64"),
            (PCB, "M30 28h44"),
        ],
        TopPreset => &[
            (SHELL, "M8 6h22v9H16v18h72V15H74V6h22v33H8z"),
            (PLATE, "M22 17h60"),
            (PCB, "M29 27h46"),
            ("", "M25 9v10m54-10v10"),
        ],
        FloatingPreset => &[
            (
                SHELL,
                "M8 7h26v6H8zM70 7h26v6H70zM8 24h22v11H8zM74 24h22v11H74z",
            ),
            (
                PAD,
                "M20 14h12v4H20zM72 14h12v4H72zM20 20h12v4H20zM72 20h12v4H72z",
            ),
            (PLATE, "M18 19h68"),
            (PCB, "M35 30h34"),
        ],
        TabbedPreset => &[
            (SHELL, "M8 6h8v16h14v5H16v10H8zM96 6h-8v16H74v5h14v10h8z"),
            (PAD, "M17 16h11v6H17zM76 16h11v6H76z"),
            (PLATE, "M16 16h12l8-7h32l8 7h12"),
            (PCB, "M33 27h38"),
        ],
        SandwichPreset => &[
            (
                SHELL,
                "M8 9h23v6H8zM73 9h23v6H73zM8 23h23v6H8zM73 23h23v6H73z",
            ),
            (PLATE, "M9 19h86"),
            (PCB, "M33 28h38"),
            ("", "M15 7v24M89 7v24"),
        ],
        Tray => &[
            (SHELL, "M9 9h7v12h16v6H16v7h72v-7H72v-6h16V9h7v30H9z"),
            (PLATE, "M20 20h64"),
        ],
        TrayLow => &[
            (SHELL, "M9 20h7v7h16v5H16v4h72v-4H72v-5h16v-7h7v19H9z"),
            (PLATE, "M20 24h64"),
            ("", "M26 24v-6h10v6M46 24v-6h10v6M68 24v-6h10v6"),
        ],
        Top => &[
            (
                SHELL,
                "M9 8h25v10H9zM70 8h25v10H70zM9 23h7v12h72V23h7v16H9z",
            ),
            (PLATE, "M22 20h60"),
            ("", "M27 11v11m50-11v11"),
        ],
        Gasket => &[
            (
                SHELL,
                "M9 8h22v6H9zM73 8h22v6H73zM9 26h23v6H9zM72 26h23v6H72z",
            ),
            (
                PAD,
                "M19 15h12v4H19zM73 15h12v4H73zM19 22h12v4H19zM73 22h12v4H73z",
            ),
            (PLATE, "M18 20h68"),
        ],
        Sandwich => &[
            (SHELL, "M9 8h86v5H9zM9 18h86v5H9zM9 28h86v5H9z"),
            (PLATE, "M9 20h86"),
        ],
        BottomTray => &[(SHELL, "M9 16h7v15h72V16h7v22H9z"), (PCB, "M23 13h58")],
        FlatSheet => &[
            (SHELL, "M12 30h80v4H12z"),
            (PLATE, "M18 15h68"),
            (PCB, "M28 23h48"),
        ],
        CarrierPlate => &[
            (PLATE, "M12 14h14v8h52v-8h14"),
            (PAD, "M18 22h10v4H18zM76 22h10v4H76z"),
            (PCB, "M34 28h36"),
            (SHELL, "M9 33h86v4H9z"),
        ],
        CarrierPcb => &[
            (PLATE, "M16 11h72"),
            (PCB, "M14 20h16v5h44v-5h16"),
            (PAD, "M18 25h10v4H18zM76 25h10v4H76z"),
            (SHELL, "M9 34h86"),
        ],
        GasketPoron => &[
            (PLATE, "M16 12h72"),
            (PAD, "M20 17h64v6H20z"),
            (SHELL, "M9 27h18v8H9zM77 27h18v8H77z"),
            (PCB, "M33 30h38"),
        ],
        GasketSock => &[
            (PLATE, "M16 12h72"),
            (PAD, "M18 16h68v9H18z"),
            (PCB, "M33 31h38"),
            (SHELL, "M9 28h18v7H9zM77 28h18v7H77z"),
        ],
        Tadpole => &[
            (PLATE, "M16 12h72"),
            (
                PAD,
                "M24 17h8a5 5 0 0 1 0 10h-8zM72 17h8a5 5 0 0 1 0 10h-8z",
            ),
            (PCB, "M33 30h38"),
        ],
        ORing => &[(PLATE, "M16 12h72"), (PCB, "M36 29h32")],
        LeafSpring => &[
            (PLATE, "M16 12h72"),
            (PAD, "M18 24q10-8 20 0M66 24q10-8 20 0"),
            (PCB, "M33 30h38"),
        ],
        PlateFull => &[
            (PLATE, "M14 15h20v5h8v-5h20v5h8v-5h20"),
            (PCB, "M28 28h48"),
            (SHELL, "M9 24h12v11H9zM83 24h12v11H83z"),
        ],
        Plateless => &[
            (PCB, "M14 20h76"),
            ("", "M24 20v-6h10v6M46 20v-6h10v6M68 20v-6h10v6"),
            (GAP, "M14 32h76"),
        ],
        ClosureScrews => &[
            ("", "M18 7h4m62 0h4M20 10v22m64-22v22"),
            (PLATE, "M16 15h72"),
            (PCB, "M28 22h48"),
            (SHELL, "M12 28h80v7H12z"),
        ],
        ClosureMagnets => &[
            (PLATE, "M16 13h72"),
            (PCB, "M28 20h48"),
            (
                PAD,
                "M15 23h10v4H15zM79 23h10v4H79zM15 29h10v4H15zM79 29h10v4H79z",
            ),
            (SHELL, "M12 27h80v8H12z"),
        ],
        ProcessPrinted => &[
            (SHELL, "M14 9h76M14 16h76M14 23h76M14 30h76"),
            (
                "",
                "M30 9v7m22-7v7m22-7v7M24 16v7m24-7v7m24-7v7M36 23v7m22-7v7",
            ),
        ],
        ProcessCnc => &[
            (SHELL, "M12 11h80v25H12z"),
            ("", "M24 11v9m56-9v9"),
            (PLATE, "M24 20h56"),
            (PCB, "M32 28h40"),
        ],
        CutSheet => &[
            (PLATE, "M14 13h76"),
            (SHELL, "M14 21h76v4H14z"),
            (GAP, "M14 32h76"),
            ("", "M52 4v7m-4-3 4 3 4-3"),
        ],
        Fr4 => &[
            (PCB, "M14 11h76M14 18h76M14 25h76"),
            ("", "M24 11v14m56-14v14"),
        ],
    }
}

#[component]
fn SectionDrawing(diagram: CaseSectionDiagram) -> Element {
    rsx! {
        svg {
            class: "case-section-drawing",
            width: "104",
            height: "40",
            view_box: "0 0 104 40",
            "aria-hidden": "true",
            g {
                fill: "none",
                stroke: "currentColor",
                stroke_width: "1.6",
                stroke_linecap: "round",
                stroke_linejoin: "round",
                for (class_name, d) in diagram_paths(diagram) {
                    path { class: (!class_name.is_empty()).then_some(*class_name), d: *d }
                }
                if diagram == CaseSectionDiagram::GasketPoron {
                    path {
                        d: "M28 20h.01M38 20h.01M48 20h.01M58 20h.01M68 20h.01M78 20h.01",
                        stroke_width: "2.4",
                    }
                } else if diagram == CaseSectionDiagram::ORing {
                    circle { class: PAD, cx: "28", cy: "21", r: "5" }
                    circle { class: PAD, cx: "76", cy: "21", r: "5" }
                } else if diagram == CaseSectionDiagram::ClosureScrews {
                    circle { cx: "20", cy: "7", r: "2.5" }
                    circle { cx: "84", cy: "7", r: "2.5" }
                }
            }
        }
    }
}

/// One typed card entry rendered by [`VisualChoiceGrid`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct VisualChoice<T: Clone + PartialEq + 'static> {
    pub value: T,
    pub label: &'static str,
    pub detail: &'static str,
    pub diagram: CaseSectionDiagram,
    pub aria_label: Option<String>,
    pub disabled_reason: Option<&'static str>,
}

impl<T: Clone + PartialEq + 'static> VisualChoice<T> {
    pub(crate) fn new(
        value: T,
        label: &'static str,
        detail: &'static str,
        diagram: CaseSectionDiagram,
    ) -> Self {
        Self {
            value,
            label,
            detail,
            diagram,
            aria_label: None,
            disabled_reason: None,
        }
    }

    pub(crate) fn with_aria_label(mut self, aria_label: impl Into<String>) -> Self {
        self.aria_label = Some(aria_label.into());
        self
    }

    pub(crate) fn with_disabled_reason(mut self, reason: Option<&'static str>) -> Self {
        self.disabled_reason = reason;
        self
    }
}

/// Data-driven 2-column grid of cross-section visual choice cards.
///
/// Omit `label` to render a bare grid (e.g. under a `PanelSection` heading).
#[component]
pub(crate) fn VisualChoiceGrid<T: Clone + PartialEq + 'static>(
    #[props(optional)] label: Option<&'static str>,
    #[props(optional)] hint: Option<&'static str>,
    #[props(optional)] aria_label: Option<&'static str>,
    selected: Option<T>,
    options: Vec<VisualChoice<T>>,
    on_select: EventHandler<T>,
) -> Element {
    let group_label = aria_label.or(label).unwrap_or("Options");
    rsx! {
        div { class: "case-option-group",
            if label.is_some() || hint.is_some() {
                div { class: "case-option-intro",
                    if let Some(label) = label {
                        span { "{label}" }
                    }
                    if let Some(hint) = hint {
                        small { "{hint}" }
                    }
                }
            }
            div { class: "case-option-grid", role: "group", aria_label: "{group_label}",
                for option in options {
                    {
                        let is_selected = selected.as_ref() == Some(&option.value);
                        let value = option.value.clone();
                        rsx! {
                            button {
                                key: "{option.label}",
                                r#type: "button",
                                class: "case-option-card",
                                aria_pressed: is_selected,
                                aria_label: option.aria_label,
                                disabled: option.disabled_reason.is_some(),
                                title: option.disabled_reason,
                                onclick: move |_| on_select.call(value.clone()),
                                span { class: "case-option-figure",
                                    SectionDrawing { diagram: option.diagram }
                                    if is_selected {
                                        span { class: "case-option-check", "aria-hidden": "true", Check {} }
                                    }
                                }
                                span { class: "case-option-name", "{option.label}" }
                                span { class: "case-option-note", "{option.detail}" }
                            }
                        }
                    }
                }
            }
        }
    }
}
