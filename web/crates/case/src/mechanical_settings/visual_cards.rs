//! Visual cross-section option cards for Case mechanical settings.
//!
//! Renders the 104×40 cross-section SVG diagrams and the [`VisualChoicePicker`]
//! dropdowns styled by `.case-choice-*` / `.case-section-*` rules in
//! `web/assets/docks.css`.
use boardstudio_web_ui_shared::inspector_fields::SelectFieldView;
use dioxus::prelude::*;
use std::rc::Rc;

/// Cross-section SVG diagram rendered inside a visual choice card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CaseSectionDiagram {
    Tray,
    TrayLow,
    Top,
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
    ClosureMagneticRails,
    ProcessPrinted,
    ProcessCnc,
    CutSheet,
    Fr4,
    Overlap,
    OverlapGasket,
}

const SHELL: &str = "case-section-shell";
const PLATE: &str = "case-option-plate";
const PCB: &str = "case-section-pcb";
const PAD: &str = "case-section-pad";
const GAP: &str = "case-section-gap";

fn diagram_paths(diagram: CaseSectionDiagram) -> &'static [(&'static str, &'static str)] {
    use CaseSectionDiagram::*;
    match diagram {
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
        ClosureMagneticRails => &[
            (PLATE, "M16 13h72"),
            (PCB, "M28 20h48"),
            (
                PAD,
                "M15 23h30v4H15zM59 23h30v4H59zM15 29h30v4H15zM59 29h30v4H59z",
            ),
            (SHELL, "M12 27h80v8H12z"),
            (GAP, "M45 25h14M45 31h14"),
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
        Overlap => &[
            (
                SHELL,
                "M9 8h7v20H9zM88 8h7v20h-7zM24 18h7v16h-7zM73 18h7v16h-7z",
            ),
            (PLATE, "M31 20h42"),
        ],
        OverlapGasket => &[
            (
                SHELL,
                "M9 8h7v20H9zM88 8h7v20h-7zM24 18h7v16h-7zM73 18h7v16h-7z",
            ),
            (PLATE, "M31 20h42"),
            (PAD, "M16 24h8v4h-8zM80 24h8v4h-8z"),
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

/// One typed option rendered by [`VisualChoicePicker`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct VisualChoice<T> {
    pub value: T,
    pub label: &'static str,
    pub detail: &'static str,
    pub diagram: CaseSectionDiagram,
}

impl<T> VisualChoice<T> {
    pub(crate) const fn new(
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
        }
    }
}

pub(crate) fn visual_choice_label<T: PartialEq>(
    choices: &[VisualChoice<T>],
    value: &T,
) -> Option<&'static str> {
    choices
        .iter()
        .find_map(|choice| (choice.value == *value).then_some(choice.label))
}

/// Compact cross-section preview: the diagram beside its name and one-line detail.
#[component]
pub(crate) fn CaseSectionPreview(
    diagram: CaseSectionDiagram,
    #[props(optional)] title: Option<String>,
    detail: String,
    #[props(optional)] extra: Option<String>,
) -> Element {
    rsx! {
        div { class: "case-choice-preview",
            span { class: "case-choice-figure", SectionDrawing { diagram } }
            span { class: "case-choice-text",
                if let Some(title) = title {
                    strong { "{title}" }
                }
                small { "{detail}" }
                if let Some(extra) = extra {
                    small { "{extra}" }
                }
            }
        }
    }
}

/// Labelled dropdown for one construction decision, with a cross-section
/// preview and one-line description of the selected option beneath it.
#[component]
pub(crate) fn VisualChoicePicker<T: Clone + PartialEq + 'static>(
    label: &'static str,
    selected: Option<T>,
    options: Vec<VisualChoice<T>>,
    #[props(default)] disabled: bool,
    #[props(default = true)] preview: bool,
    on_select: EventHandler<T>,
) -> Element {
    let selected_index = selected
        .as_ref()
        .and_then(|value| options.iter().position(|option| &option.value == value));
    let preview = selected_index
        .filter(|_| preview)
        .map(|index| (options[index].diagram, options[index].detail));
    let labels: Rc<[String]> = options
        .iter()
        .map(|option| option.label.to_owned())
        .collect();
    let values: Vec<T> = options.into_iter().map(|option| option.value).collect();
    rsx! {
        div { class: "case-choice",
            SelectFieldView {
                label: label.to_owned(),
                selected_index,
                labels,
                placeholder: "Choose…",
                disabled,
                on_select_index: move |index: usize| {
                    if let Some(value) = values.get(index) {
                        on_select.call(value.clone());
                    }
                },
            }
            if let Some((diagram, detail)) = preview {
                CaseSectionPreview { diagram, detail: detail.to_owned() }
            }
        }
    }
}
