use crate::case_display::CaseDisplay;
use crate::inspector_fields::{SelectField, SwitchField};
use crate::inspector_primitives::PanelAccordion;
use crate::ui::{
    button::{Button as UiButton, ButtonSize as UiButtonSize, ButtonVariant as UiButtonVariant},
    field::Field,
    input::InputType,
    input_group::{InputGroup, InputGroupInput},
    label::Label,
    popover::{Popover, PopoverContent, PopoverTrigger},
    slider::Slider,
    toggle_group::{ToggleGroup, ToggleItem},
    tooltip::{Tooltip, TooltipContent, TooltipTrigger},
};
use crate::viewport_3d::assembly_layers::{
    CaseAssemblyLayer, CaseAssemblyLayers, CaseComponentLayer,
};
use crate::viewport_3d::bridge::{CameraViewPreset, Viewport3dCommand, Viewport3dControlBridge};
use crate::viewport_3d::camera::CameraDragTool;
use boardstudio_web_host::renderer_host::RendererPageHost;
use dioxus::prelude::*;

/// Geometry-only edit handle projected into the renderer. Workspaces keep
/// their own typed handle targets and map them onto `edit_group`, the
/// edit-mode toggle index that reveals the handle.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewportHandle {
    pub id: String,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub tangent_x: f32,
    pub tangent_y: f32,
    pub normal_x: f32,
    pub normal_y: f32,
    pub length: f32,
    pub invalid: bool,
    pub edit_group: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, strum::IntoStaticStr)]
#[strum(serialize_all = "lowercase")]
pub enum AssemblyView {
    Assembled,
    Exploded,
    Section,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, strum::IntoStaticStr)]
#[strum(serialize_all = "lowercase")]
pub enum RenderMode {
    Shaded,
    Wireframe,
    Hybrid,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransientView {
    pub assembly: AssemblyView,
    pub mode: RenderMode,
    pub explode_amount: f32,
    pub section_plane: &'static str,
    pub section_position: f32,
    /// Exact world-Z slice plane (mm) for `"XY"` layer-aligned placement slicing.
    /// `None` uses the percentage `section_position` slider over scene bounds.
    pub section_z_mm: Option<f32>,
    pub show_section_plane: bool,
    pub show_hidden: bool,
    /// Render shell, PCB, plate, and switches translucently while keeping
    /// controllers, connectors, ports, and edit handles opaque.
    pub translucent_assembly: bool,
    /// Soften/desaturate non-selected scene objects during placement/drag modes
    /// so the moving part stands out clearly while keeping cavity walls legible.
    pub dim_non_selected: bool,
    /// Transiently show a companion half in two-half assemblies (e.g. Case placement).
    pub show_companion_half: bool,
    /// Transiently force controller/connector/port hardware visible without altering
    /// persisted `CaseDisplay` hidden settings.
    pub force_show_hardware: bool,
}

impl Default for TransientView {
    fn default() -> Self {
        Self {
            assembly: AssemblyView::Assembled,
            mode: RenderMode::Hybrid,
            explode_amount: 1.0,
            section_plane: "YZ",
            section_position: 0.0,
            section_z_mm: None,
            show_section_plane: true,
            show_hidden: false,
            translucent_assembly: false,
            dim_non_selected: false,
            show_companion_half: false,
            force_show_hardware: false,
        }
    }
}

/// Snapshot of transient viewport visibility flags and optional camera pose
/// captured before entering a temporary mode (such as translucent two-half placement)
/// so Cancel/Escape restores view state without mutating persisted preferences.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransientViewSnapshot {
    pub transient: TransientView,
    pub camera_pose: Option<[f32; 7]>,
}

impl TransientView {
    /// Capture an isolated snapshot of transient display overrides without touching `CaseDisplay`.
    #[must_use]
    pub const fn snapshot(self) -> Self {
        self
    }

    /// Restore previously captured transient display overrides without touching `CaseDisplay`.
    pub fn apply_snapshot(&mut self, snapshot: Self) {
        *self = snapshot;
    }

    /// Configure translucent two-half placement mode without mutating `CaseDisplay`.
    #[must_use]
    pub const fn with_translucent_placement(mut self, show_both_halves: bool) -> Self {
        self.translucent_assembly = true;
        self.dim_non_selected = true;
        self.show_companion_half = show_both_halves;
        self.force_show_hardware = true;
        self
    }

    /// Configure layer-sliced placement mode at `slice_z_mm` (clipping shells above
    /// the active layer via horizontal `"XY"` section) with non-selected parts dimmed.
    /// Falls back to translucent placement when `slice_z_mm` is `None`.
    #[must_use]
    pub const fn with_layer_slice_placement(
        mut self,
        slice_z_mm: Option<f32>,
        show_both_halves: bool,
    ) -> Self {
        self.dim_non_selected = true;
        self.show_companion_half = show_both_halves;
        self.force_show_hardware = true;
        match slice_z_mm {
            Some(z_mm) => {
                self.assembly = AssemblyView::Section;
                self.section_plane = "XY";
                self.section_z_mm = Some(z_mm);
                self.show_section_plane = false;
                self.translucent_assembly = false;
            }
            None => {
                self.assembly = AssemblyView::Assembled;
                self.section_z_mm = None;
                self.translucent_assembly = true;
            }
        }
        self
    }

    /// Snapshot both transient visibility overrides and live camera pose together.
    #[must_use]
    pub fn capture_session(self, bridge: &Viewport3dControlBridge) -> TransientViewSnapshot {
        TransientViewSnapshot {
            transient: self,
            camera_pose: bridge.snapshot_camera_pose(),
        }
    }
}

impl TransientViewSnapshot {
    /// Restore only the captured camera pose on the mounted viewport, if present.
    pub fn restore_camera(self, bridge: &Viewport3dControlBridge) -> bool {
        self.camera_pose
            .is_some_and(|pose| bridge.restore_camera_pose(pose))
    }

    /// Restore both transient visibility overrides and the captured camera pose
    /// without altering persisted `CaseDisplay` preferences.
    pub fn restore_with(
        self,
        transient: &mut TransientView,
        bridge: &Viewport3dControlBridge,
    ) -> bool {
        transient.apply_snapshot(self.transient);
        self.restore_camera(bridge)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ViewerCanvasContext {
    Case,
    Parts,
    Layout,
    Pcb,
    Keymap,
    Keycaps,
}

impl ViewerCanvasContext {
    pub(crate) fn accessible_name(self) -> &'static str {
        match self {
            Self::Case => {
                "Interactive 3D Case preview. Click a visible body to select its current mapped item; use the controls to navigate and change display."
            }
            Self::Parts => {
                "Interactive 3D Parts sample preview. Navigate the isolated read-only sample; it cannot edit the active project."
            }
            Self::Layout => {
                "Interactive 3D Layout PCB assembly. Click a visible component to select its current Layout part; use the controls to navigate and change display."
            }
            Self::Pcb => {
                "Interactive 3D PCB assembly. Click a visible component to select its current PCB part; use the controls to navigate and change display."
            }
            Self::Keymap => {
                "Interactive 3D Keymap board preview. Click a visible current-board component or key to select it."
            }
            Self::Keycaps => {
                "Interactive 3D Keycaps board preview. Click a visible current-board component or key to select it."
            }
        }
    }

    pub(crate) fn fit_label(self) -> &'static str {
        match self {
            Self::Parts => "Fit sample",
            Self::Case => "Fit case",
            Self::Layout => "Fit layout",
            Self::Pcb => "Fit PCB",
            Self::Keymap => "Fit Keymap",
            Self::Keycaps => "Fit Keycaps",
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Parts => "Parts sample",
            Self::Case => "Case",
            Self::Layout => "Layout",
            Self::Pcb => "PCB",
            Self::Keymap => "Keymap",
            Self::Keycaps => "Keycaps",
        }
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct ViewerOverlayConfig {
    pub(crate) assembly_layers: Vec<CaseAssemblyLayer>,
    pub(crate) component_layers: Vec<CaseComponentLayer>,
    pub(crate) selectable_layers: Vec<String>,
    pub(crate) layers: Vec<(String, String)>,
    pub(crate) selected_layer: String,
    pub(crate) selected_reference: Option<String>,
    pub(crate) display: CaseDisplay,
    pub(crate) toolbar_extra: Option<Element>,
    pub(crate) edit_labels: Vec<&'static str>,
    pub(crate) toolbar_leading: Option<Element>,
    pub(crate) handles: Vec<ViewportHandle>,
    pub(crate) gesture_message: Option<String>,
}

#[component]
pub(crate) fn ViewerChrome(
    overlay: ViewerOverlayConfig,
    context: ViewerCanvasContext,
    mut transient: Signal<TransientView>,
    mut edit_mode: Signal<Option<usize>>,
    status: Signal<String>,
    camera: EventHandler<Viewport3dCommand>,
    drag_tool: Signal<CameraDragTool>,
    #[props(default)] drag_tool_in_dock: bool,
    select_layer: EventHandler<String>,
    change_display: EventHandler<CaseDisplay>,
    #[props(default)] hide_inline_toolbar: bool,
    #[props(default)] stage_overlay: Option<Element>,
    children: Element,
) -> Element {
    let edit_groups = overlay
        .edit_labels
        .iter()
        .enumerate()
        .filter(|(group, _)| {
            overlay
                .handles
                .iter()
                .any(|handle| handle.edit_group == *group)
        })
        .map(|(group, _)| group)
        .collect::<Vec<_>>();
    let has_edit_groups = !edit_groups.is_empty();
    let case_edit_controls = rsx! {
        if has_edit_groups {
            ToggleGroup {
                aria_label: "Edit mode",
                pressed: Some(edit_mode().into_iter().collect()),
                on_pressed_change: move |next: std::collections::HashSet<usize>| {
                    let next = next.into_iter().min();
                    if next != edit_mode() {
                        edit_mode.set(next);
                        if next.is_some() { camera.call(CAMERA_VIEWS[0].2); }
                    }
                },
                for group in edit_groups { {icon_toggle(group, overlay.edit_labels[group])} }
            }
        }
    };
    let show_assembly_controls = overlay.layers.iter().any(|(id, _)| id != "pcb");
    let inline = context == ViewerCanvasContext::Case;

    let display_mode = view_choices(
        if inline {
            "Display mode".to_owned()
        } else {
            format!("{} display mode", context.name())
        },
        inline,
        transient().mode,
        [
            ("Shaded", RenderMode::Shaded),
            ("Wireframe", RenderMode::Wireframe),
            ("Hybrid", RenderMode::Hybrid),
        ],
        move |mode| transient.with_mut(|view| view.mode = mode),
    );
    let assembly_view = view_choices(
        if inline {
            "Mechanical assembly view".to_owned()
        } else if context == ViewerCanvasContext::Parts {
            "Parts sample view".to_owned()
        } else {
            format!("{} assembly view", context.name())
        },
        inline,
        transient().assembly,
        [
            ("Assembled", AssemblyView::Assembled),
            ("Exploded", AssemblyView::Exploded),
            ("Section", AssemblyView::Section),
        ],
        move |assembly| {
            transient.with_mut(|view| {
                view.assembly = assembly;
                view.section_z_mm = None;
            })
        },
    );
    let inline_hidden_toggle = rsx! {
        ToggleGroup {
            aria_label: "Hidden lines",
            pressed: Some(if transient().show_hidden { [0].into_iter().collect() } else { Default::default() }),
            on_pressed_change: move |next: std::collections::HashSet<usize>| {
                if next.contains(&0) != transient().show_hidden {
                    transient.with_mut(|view| view.show_hidden = !view.show_hidden);
                }
            },
            Tooltip {
                TooltipTrigger { as: move |attributes: Vec<Attribute>| rsx! {
                        ToggleItem { index: 0usize, aria_label: "Show hidden lines",
                            class: ICON_CONTROL,
                            attributes,
                            svg { view_box: "0 0 24 24", "aria-hidden": "true",
                                path { d: "m12 2 9 5v10l-9 5-9-5V7ZM3 7l9 5 9-5M12 12v10" }
                                path { stroke_dasharray: "2 2", d: "M12 2v10M3 17l9-5 9 5" }
                            }
                        }
                    } }
                TooltipContent { "Show hidden lines" }
            }
        }
    };
    let show_hidden = rsx! {
        SwitchField {
            label: "Show hidden lines",
            checked: transient().show_hidden,
            on_commit: move |checked| transient.with_mut(|view| view.show_hidden = checked),
        }
    };
    let assembly_adjustments = assembly_adjustments(transient, inline);
    let docked_layers = if inline {
        rsx! {}
    } else {
        crate::layer_dock::use_docked_layers(rsx! {
            CaseAssemblyLayers {
                assembly: overlay.assembly_layers,
                components: overlay.component_layers,
                selectable_layers: overlay.selectable_layers,
                selected_layer: overlay.selected_layer.clone(),
                on_select_layer: select_layer,
                display: overlay.display.clone(),
                on_display_change: change_display,
            }
            if context != ViewerCanvasContext::Parts {
                {layer_controls(&overlay.layers, &overlay.selected_layer, &overlay.display, select_layer, change_display)}
            }
        })
    };

    let show_toolbar_row = !hide_inline_toolbar
        || overlay.toolbar_leading.is_some()
        || has_edit_groups
        || overlay.toolbar_extra.is_some();

    rsx! {
        div { class: "viewport-3d-host gap-1.5",
            style: (!inline).then_some("container-type: size"),
            if show_toolbar_row {
                div { class: if inline { "relative z-[5] m-3 flex w-max max-w-[calc(100%-24px)] flex-none flex-wrap items-center self-start gap-1 overflow-visible rounded-2xl bg-toolbar p-[5px] shadow-[0_6px_18px_rgb(0_0_0/16%)] [&_[role=group]]:m-0 [&_[role=group]]:flex-none [&_[role=group]]:gap-0.5 [&_[role=group]]:p-0" } else { "relative flex flex-none flex-wrap items-center justify-center gap-1 rounded-md bg-toolbar p-1" },
                    {overlay.toolbar_leading}
                    if !hide_inline_toolbar && inline {
                        div { class: "static flex flex-wrap items-center gap-0.5 border-0 bg-transparent p-0", role: "group", "aria-label": "Assembly camera",
                            {camera_button("Fit", "Fit", "Fit model", camera, Viewport3dCommand::Fit)}
                            for (name, label, command) in CAMERA_VIEWS {
                                {camera_button(name, name, label, camera, command)}
                            }
                        }
                        {display_mode.clone()}
                        {inline_hidden_toggle}
                        if show_assembly_controls { {assembly_view.clone()} }
                    }
                    {case_edit_controls}
                    {overlay.toolbar_extra}
                    if !hide_inline_toolbar && !inline {
                        {compact_view_controls(context, camera, show_hidden, display_mode, assembly_view, assembly_adjustments.clone())}
                    }
                }
            }
            if (inline || hide_inline_toolbar) && show_assembly_controls {
                {assembly_adjustments}
            }
            div { class: "viewport-3d-canvas-wrap",
                if let Some(reference) = overlay.selected_reference.as_deref() {
                    div { class: "pointer-events-none absolute bottom-14 left-3 z-[2] max-w-[min(70%,320px)] overflow-hidden truncate rounded-sm border border-border bg-card px-[9px] py-[7px] font-mono text-sm leading-[1.45] text-foreground", "aria-hidden": "true", "{reference}" }
                }
                {children}
                {stage_overlay}
                if !drag_tool_in_dock {
                    CameraDragControls { drag_tool }
                }
                if let Some(message) = overlay.gesture_message.as_deref() {
                    p { class: "pointer-events-none absolute top-14 left-3 z-[3] m-0 max-w-[calc(100%-24px)] rounded-sm border border-border bg-card px-2 py-1.5 text-foreground", role: "status", "aria-label": "Case edit guidance", "{message}" }
                }
                if !status().is_empty() && !matches!(status().as_str(), "3D preview updated." | "3D preview ready." | "Starting the 3D renderer…" | "A stale 3D scene update was ignored.") {
                    p { class: "pointer-events-none absolute top-3 left-3 z-[3] m-0 max-w-[min(70%,420px)] rounded-md bg-card px-[7px] py-1 text-sm text-muted-foreground [&[role=alert]]:pointer-events-auto [&[role=alert]]:text-destructive", role: if status().to_ascii_lowercase().contains("unavailable") || status().contains("failed") { "alert" } else { "status" }, "aria-live": "polite", "{status()}" }
                }
            }
            {docked_layers}
        }
    }
}

#[component]
fn CameraDragControls(mut drag_tool: Signal<CameraDragTool>) -> Element {
    let index = usize::from(drag_tool() == CameraDragTool::Pan);
    rsx! {
        div {
            class: "absolute bottom-3 right-3 z-[3]",
            onkeydown: crate::keyboard::stop_space_pan,
            ToggleGroup {
                aria_label: "Camera drag tool",
                horizontal: true,
                pressed: Some([index].into_iter().collect()),
                on_pressed_change: move |next: std::collections::HashSet<usize>| {
                    if next.contains(&0) {
                        drag_tool.set(CameraDragTool::Orbit);
                    } else if next.contains(&1) {
                        drag_tool.set(CameraDragTool::Pan);
                    }
                },
                {icon_toggle(0, "Orbit")}
                {icon_toggle(1, "Pan")}
            }
        }
    }
}

fn assembly_adjustments(mut transient: Signal<TransientView>, inline: bool) -> Element {
    const SLIDER_CLASS: &str = "min-h-control max-[960px]:min-h-11 [&_[data-slot=slider-track]]:overflow-visible [&_[data-slot=slider-thumb]]:absolute [&_[data-slot=slider-thumb]]:top-1/2 [&_[data-slot=slider-thumb]]:-translate-x-1/2 [&_[data-slot=slider-thumb]]:-translate-y-1/2 [&_[data-slot=slider-thumb]]:scroll-m-1";
    if transient().assembly == AssemblyView::Exploded {
        return rsx! {
            Slider {
                label: "Explode amount", min: 0.0, max: 10.0, step: 0.1, class: SLIDER_CLASS,
                value: Some(f64::from(transient().explode_amount)),
                on_value_change: move |value: f64| transient.with_mut(|state| state.explode_amount = (value as f32).clamp(0.0, 10.0)),
            }
        };
    }
    if transient().assembly != AssemblyView::Section || transient().section_z_mm.is_some() {
        return rsx! {};
    }
    let show_plane = if inline {
        "Show plane"
    } else {
        "Show section plane"
    };
    let section = rsx! {
        SelectField::<&'static str> {
            label: "Section plane",
            value: transient().section_plane,
            options: ["XY", "XZ", "YZ"].map(|plane| (plane, plane.to_owned())).into(),
            on_commit: move |plane| transient.with_mut(|state| {
                state.section_plane = plane;
                state.section_z_mm = None;
            }),
        }
        Slider {
            label: "Section position", min: -100.0, max: 100.0, step: 1.0, class: SLIDER_CLASS,
            value: Some(f64::from(transient().section_position)),
            on_value_change: move |value: f64| transient.with_mut(|state| {
                state.section_position = (value as f32).clamp(-100.0, 100.0);
                state.section_z_mm = None;
            }),
        }
        SwitchField {
            label: show_plane,
            checked: transient().show_section_plane,
            on_commit: move |checked| transient.with_mut(|state| state.show_section_plane = checked),
        }
    };
    if inline {
        rsx! { div { class: "flex flex-wrap items-center gap-3 border-b border-border px-2.5 py-1.5", {section} } }
    } else {
        section
    }
}

fn layer_controls(
    layers: &[(String, String)],
    selected_layer: &str,
    display: &CaseDisplay,
    select_layer: EventHandler<String>,
    change_display: EventHandler<CaseDisplay>,
) -> Element {
    rsx! {
        PanelAccordion { title: "Case layers and colors".to_owned(), lazy: true,
            div { class: "max-[960px]:[&_[data-slot=button]]:min-h-11 max-[960px]:[&_[data-slot=toggle-group-item]]:min-h-11",
                div { role: "group", "aria-label": "Case layers",
                    for (id, label) in layers {
                        {
                            let visible = crate::case_display::is_visible(display, id);
                            let color = display.color(id).unwrap_or("#b0b5bd").to_owned();
                            let has_color = display.has_color(id);
                            let toggle_next = display.clone();
                            let color_next = display.clone();
                            let select_id = id.clone();
                            let aliases = crate::case_display::preference_ids(id);
                            let color_id = id.clone();
                            let set_color = move |color: &str| {
                                let mut next = color_next.clone();
                                next.set_color(&color_id, color);
                                change_display.call(next);
                            };
                            let reset_color = set_color.clone();
                            rsx! {
                                div { class: "flex flex-wrap items-center gap-1.5 border-b border-border py-2 [&_label]:flex [&_label]:gap-1.5 [&_label]:text-muted-foreground [&_input[type=color]]:w-11 [&_input[type=color]]:p-[3px]", key: "{id}",
                                    UiButton { variant: UiButtonVariant::Ghost,
                                        class: "{VIEWER_ACTION_HOVER} aria-pressed:bg-[var(--choice-fill)] aria-pressed:text-[var(--choice-ink)] aria-pressed:hover:bg-[var(--choice-fill)] aria-pressed:hover:text-[var(--choice-ink)]",
                                        aria_pressed: selected_layer == id.as_str(),
                                        onclick: move |_| select_layer.call(select_id.clone()),
                                        "Select {label}"
                                    }
                                    ToggleGroup {
                                        aria_label: format!("Visibility for {label}"), horizontal: true,
                                        pressed: Some(if visible { [0].into_iter().collect() } else { Default::default() }),
                                        on_pressed_change: move |_| {
                                            let mut next_display = toggle_next.clone();
                                            if !visible {
                                                next_display.hidden.retain(|entry| !aliases.contains(entry));
                                            } else {
                                                next_display.hidden.extend(aliases.iter().filter(|id| !toggle_next.hidden.contains(id)).cloned());
                                            }
                                            change_display.call(next_display);
                                        },
                                        ToggleItem { index: 0usize, aria_label: format!("Toggle visibility for {label}"),
                                            if visible { "Visible" } else { "Hidden" }
                                        }
                                    }
                                    Field {
                                        Label { html_for: format!("viewer-color-{}-{id}", dioxus::core::current_scope_id().0), "Color for {label}" }
                                        InputGroup {
                                            InputGroupInput {
                                                id: format!("viewer-color-{}-{id}", dioxus::core::current_scope_id().0),
                                                aria_label: format!("Color for {label}"),
                                                r#type: InputType::Color, value: "{color}",
                                                oninput: move |event: FormEvent| set_color(&event.value()),
                                            }
                                        }
                                    }
                                    UiButton { variant: UiButtonVariant::Secondary,
                                        class: VIEWER_ACTION_HOVER,
                                        disabled: !has_color,
                                        onclick: move |_| reset_color(""),
                                        "Reset color"
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn compact_view_controls(
    context: ViewerCanvasContext,
    camera: EventHandler<Viewport3dCommand>,
    show_hidden: Element,
    display_mode: Element,
    assembly_view: Element,
    adjustments: Element,
) -> Element {
    rsx! {
        {camera_button(context.fit_label(), "Fit", context.fit_label(), camera, Viewport3dCommand::Fit)}
        Popover { is_modal: false,
            Tooltip {
                TooltipTrigger { as: move |attributes| rsx! {
                        PopoverTrigger {
                            aria_label: "View controls",
                            class: "{ICON_CONTROL} {VIEWER_ACTION_HOVER} size-control-compact justify-center aria-expanded:bg-[var(--choice-fill)] aria-expanded:text-[var(--choice-ink)] aria-expanded:hover:bg-[var(--choice-fill)] aria-expanded:hover:text-[var(--choice-ink)]",
                            attributes,
                            {viewer_control_icon("View controls")}
                        }
                    } }
                TooltipContent { "View controls" }
            }
            PopoverContent { class: "viewport-view-popover max-[960px]:[&_[data-slot=button]]:min-h-11 max-[960px]:[&_[data-slot=toggle-group-item]]:min-h-11 max-[960px]:[&_[data-slot=select-trigger]]:min-h-11",
                div { role: "group", "aria-label": format!("{} camera", context.name()),
                    for (_, label, command) in CAMERA_VIEWS {
                        UiButton { variant: UiButtonVariant::Ghost, class: VIEWER_ACTION_HOVER, onclick: move |_| camera.call(command), "{label}" }
                    }
                    for (label, command) in CAMERA_NAVIGATION {
                        UiButton { variant: UiButtonVariant::Ghost, class: VIEWER_ACTION_HOVER, onclick: move |_| camera.call(command), "{label}" }
                    }
                }
                {display_mode}
                {assembly_view}
                {adjustments}
                {show_hidden}
            }
        }
    }
}

pub(crate) type CameraAction = fn(&RendererPageHost) -> Result<(), String>;

pub(crate) const fn viewport_command_action(command: Viewport3dCommand) -> CameraAction {
    match command {
        Viewport3dCommand::Fit => RendererPageHost::fit,
        Viewport3dCommand::ZoomIn => |host| host.zoom(0.85),
        Viewport3dCommand::ZoomOut => |host| host.zoom(1.15),
        Viewport3dCommand::OrbitLeft => |host| host.orbit(-50.0, 0.0),
        Viewport3dCommand::OrbitRight => |host| host.orbit(50.0, 0.0),
        Viewport3dCommand::View(CameraViewPreset::Top) => |host| host.view("top"),
        Viewport3dCommand::View(CameraViewPreset::Bottom) => |host| host.view("bottom"),
        Viewport3dCommand::View(CameraViewPreset::Isometric) => |host| host.view("isometric"),
        Viewport3dCommand::View(CameraViewPreset::Front) => |host| host.view("front"),
        Viewport3dCommand::View(CameraViewPreset::Side) => |host| host.view("side"),
        Viewport3dCommand::SetPose(_) => |_| Ok(()),
        // Handled in `run_camera_command` (carries a payload, so it cannot
        // name a `fn` pointer here); unreachable through this map.
        Viewport3dCommand::SetInteractive(_) => |_| Ok(()),
    }
}

pub(crate) const CAMERA_VIEWS: [(&str, &str, Viewport3dCommand); 5] = [
    (
        "Top",
        "Top view",
        Viewport3dCommand::View(CameraViewPreset::Top),
    ),
    (
        "Bottom",
        "Bottom view",
        Viewport3dCommand::View(CameraViewPreset::Bottom),
    ),
    (
        "Isometric",
        "Isometric view",
        Viewport3dCommand::View(CameraViewPreset::Isometric),
    ),
    (
        "Front",
        "Front view",
        Viewport3dCommand::View(CameraViewPreset::Front),
    ),
    (
        "Side",
        "Side view",
        Viewport3dCommand::View(CameraViewPreset::Side),
    ),
];

const CAMERA_NAVIGATION: [(&str, Viewport3dCommand); 4] = [
    ("Rotate left", Viewport3dCommand::OrbitLeft),
    ("Rotate right", Viewport3dCommand::OrbitRight),
    ("Zoom in", Viewport3dCommand::ZoomIn),
    ("Zoom out", Viewport3dCommand::ZoomOut),
];

const VIEWER_ACTION_HOVER: &str = "hover:bg-[var(--hover-surface)] hover:text-foreground";

const ICON_CONTROL: &str = "max-[960px]:min-h-11 max-[960px]:min-w-11 [@media(pointer:coarse)]:min-h-11 [@media(pointer:coarse)]:min-w-11 [&_svg]:size-4 [&_svg]:shrink-0 [&_svg]:fill-none [&_svg]:stroke-current [&_svg]:stroke-[1.5]";

pub(crate) fn camera_button(
    name: &'static str,
    icon: &'static str,
    tooltip: &'static str,
    camera: EventHandler<Viewport3dCommand>,
    command: Viewport3dCommand,
) -> Element {
    rsx! {
        Tooltip {
            TooltipTrigger { as: move |attributes| rsx! {
                UiButton { attributes, variant: UiButtonVariant::Secondary, size: UiButtonSize::IconSm,
                    class: "{ICON_CONTROL} {VIEWER_ACTION_HOVER}", aria_label: name, onclick: move |_| camera.call(command),
                    {viewer_control_icon(icon)}
                }
            } }
            TooltipContent { "{tooltip}" }
        }
    }
}

fn view_choices<T: Copy + PartialEq + 'static>(
    label: String,
    inline: bool,
    selected: T,
    choices: [(&'static str, T); 3],
    on_change: impl FnMut(T) + 'static,
) -> Element {
    let mut on_change = on_change;
    let pressed = choices.iter().position(|(_, choice)| *choice == selected);
    rsx! {
        ToggleGroup {
            aria_label: label, horizontal: true,
            pressed: Some(pressed.into_iter().collect()),
            on_pressed_change: move |next: std::collections::HashSet<usize>| {
                if let Some((_, choice)) = next.iter().next().and_then(|index| choices.get(*index)) {
                    on_change(*choice);
                }
            },
            for (index, (name, _)) in choices.into_iter().enumerate() {
                if inline {
                    {icon_toggle(index, name)}
                } else {
                    ToggleItem { index, "{name.to_ascii_lowercase()}" }
                }
            }
        }
    }
}

pub(crate) fn icon_toggle(index: usize, name: &'static str) -> Element {
    rsx! {
        Tooltip {
            TooltipTrigger { as: move |attributes: Vec<Attribute>| rsx! {
                ToggleItem { index, aria_label: name, class: ICON_CONTROL, attributes,
                    {viewer_control_icon(name)}
                }
            } }
            TooltipContent { "{name}" }
        }
    }
}

fn viewer_control_icon(label: &str) -> Element {
    let path = match label {
        "Fit" => "M7 2H2v5M13 2h5v5M2 13v5h5M18 13v5h-5M6 6h8v8H6z",
        "Top" => "M3 5h14v11H3zM3 5l7-3 7 3M7 8h6",
        "Bottom" => "M3 4h14v11H3zM3 15l7 3 7-3M7 12h6",
        "Front" => "M3 4h14v12H3zM3 10h14M7 7h6",
        "Side" => "M4 3h12v14H4zM10 3v14M7 7h6",
        "Orbit" => "M16 6a7 7 0 1 0 1 7M16 2v4h-4M10 8v4M8 10h4",
        "Pan" => "M10 2v16M2 10h16M7 5l3-3 3 3M7 15l3 3 3-3M5 7l-3 3 3 3M15 7l3 3-3 3",
        "Shaded" => "m10 2 7 4v8l-7 4-7-4V6ZM3 6l7 4 7-4M10 10v8",
        "Wireframe" => "m10 2 7 4v8l-7 4-7-4V6ZM3 6l7 4 7-4M10 10v8M10 2v8M3 14l7-4 7 4",
        "Hybrid" => "m10 2 7 4v8l-7 4-7-4V6ZM3 6l7 4 7-4M10 10v8M13 8v8",
        "Assembled" => "m10 2 7 4v8l-7 4-7-4V6ZM3 6l7 4 7-4M10 10v8M3 10l7 4 7-4",
        "Exploded" => "m3 5 7-3 7 3-7 3ZM3 10l7 3 7-3M3 15l7 3 7-3",
        "Section" => "M3 3h14v14H3zM10 1v18M12 5l3 3M12 10l3 3",
        "Edit gaskets" => "M5 3h10l3 4v6l-3 4H5l-3-4V7ZM6 7h8v6H6z",
        "Edit mounts" => {
            "M10 2v4M10 14v4M2 10h4M14 10h4M15 10a5 5 0 1 1-10 0 5 5 0 0 1 10 0ZM12 10a2 2 0 1 1-4 0 2 2 0 0 1 4 0Z"
        }
        "Edit battery" => "M2 6h14v8H2zM16 8h2v4h-2M5 9v2M8 9v2",
        "View controls" => "M2 5h16M2 10h16M2 15h16M6 3v4M14 8v4M8 13v4",
        _ => "m10 2 7 4v8l-7 4-7-4V6ZM3 6l7 4 7-4M10 10v8",
    };
    rsx! {
        svg { view_box: "0 0 20 20", "aria-hidden": "true", path { d: path } }
        span { class: "sr-only", "{label}" }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewport_3d::bridge::{Viewport3dControlBridge, Viewport3dQueries};
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

    #[test]
    fn transient_snapshot_restore_preserves_saved_case_display() {
        let bridge = Viewport3dControlBridge::new();
        let live_pose = Rc::new(Cell::new([12.0_f32, -4.0, 2.0, 0.8, 0.65, 190.0, 34.0]));
        let dispatched = Rc::new(RefCell::new(Vec::new()));
        let token = bridge.register_viewport(Viewport3dQueries {
            dispatch: {
                let live_pose = live_pose.clone();
                let dispatched = dispatched.clone();
                Rc::new(move |cmd| {
                    if let Viewport3dCommand::SetPose(pose) = cmd {
                        live_pose.set(pose);
                    }
                    dispatched.borrow_mut().push(cmd);
                })
            },
            project_points: Rc::new(|_| Vec::new()),
            canvas_css_size: Rc::new(|| (800.0, 600.0)),
            pick_at_client: Rc::new(|_, _| None),
            point_on_plane_at_client: Rc::new(|_, _, _| None),
            camera_pose: {
                let live_pose = live_pose.clone();
                Rc::new(move || Some(live_pose.get()))
            },
        });

        let saved_display = CaseDisplay {
            hidden: vec!["bottom-shell".to_owned()],
            colors: [("top-shell".to_owned(), "#243040".to_owned())]
                .into_iter()
                .collect(),
        };
        let initial_display = saved_display.clone();

        let mut transient = TransientView {
            mode: RenderMode::Hybrid,
            assembly: AssemblyView::Exploded,
            ..TransientView::default()
        };
        let snapshot = transient.capture_session(&bridge);
        assert_eq!(snapshot.camera_pose, Some(live_pose.get()));

        // Enter transient translucent placement mode and orbit camera elsewhere.
        transient = transient.with_translucent_placement(true);
        live_pose.set([0.0, 0.0, 0.0, 1.5, 0.2, 120.0, 34.0]);
        assert!(transient.translucent_assembly);
        assert!(transient.show_companion_half);
        assert!(transient.force_show_hardware);

        // Persisted CaseDisplay is never mutated by entering/exiting transient view.
        assert_eq!(saved_display, initial_display);

        assert!(snapshot.restore_with(&mut transient, &bridge));
        assert!(!transient.translucent_assembly);
        assert!(!transient.show_companion_half);
        assert!(!transient.force_show_hardware);
        assert_eq!(transient.assembly, AssemblyView::Exploded);
        assert_eq!(
            dispatched.borrow().last(),
            Some(&Viewport3dCommand::SetPose([
                12.0, -4.0, 2.0, 0.8, 0.65, 190.0, 34.0
            ]))
        );
        assert_eq!(live_pose.get(), [12.0, -4.0, 2.0, 0.8, 0.65, 190.0, 34.0]);
        assert_eq!(saved_display, initial_display);

        bridge.unregister(token);
        assert_eq!(bridge.snapshot_camera_pose(), None);
        assert!(!bridge.restore_camera_pose([0.0, 0.0, 0.0, 0.5, 0.5, 100.0, 34.0]));
    }

    #[test]
    fn camera_views_include_front_and_side_presets() {
        assert_eq!(CAMERA_VIEWS.len(), CameraViewPreset::ALL.len());
        for preset in CameraViewPreset::ALL {
            assert!(
                CAMERA_VIEWS
                    .iter()
                    .any(|(_, _, command)| *command == Viewport3dCommand::View(preset)),
                "missing CAMERA_VIEWS entry for {}",
                preset.as_str()
            );
            // Every preset must dispatch to a renderer view name.
            let _action: CameraAction = viewport_command_action(Viewport3dCommand::View(preset));
        }
        assert_eq!(
            CAMERA_VIEWS
                .iter()
                .filter(|(name, _, _)| matches!(*name, "Front" | "Side"))
                .count(),
            2
        );
    }
}
