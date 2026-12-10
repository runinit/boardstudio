//! Shared unified bottom canvas dock, findings summary, and camera controls.
use crate::canvas_surface::CameraActions;
use crate::findings_inspector::FindingNavigator;
use crate::ui::toggle_group::{ToggleGroup, ToggleItem};
use crate::viewport_3d::Viewport3dControlBridge;
use boardstudio_model::model::{Finding, Severity};
use dioxus::prelude::*;
use std::collections::HashSet;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatusFooter {
    pub errors: usize,
    pub warnings: usize,
    pub detail: String,
}

#[component]
pub fn ZoomReadout(scale_ratio: f64, fallback_percent: f64) -> Element {
    let percent = boardstudio_web_ui_model::try_use_app_store().map_or(fallback_percent, |store| {
        store.camera.read().zoom * scale_ratio * 100.0
    });
    rsx! {
        span { class: "shell-zoom-label", "{percent:.0}%" }
    }
}

impl StatusFooter {
    #[must_use]
    pub fn from_findings(findings: &[Finding]) -> Self {
        let mut errors = 0;
        let mut warnings = 0;
        let mut first_error = None;
        let mut first_warning = None;
        for finding in findings {
            if finding.severity == Severity::Error {
                errors += 1;
                if first_error.is_none() {
                    first_error = Some(finding.message.as_str());
                }
            } else {
                warnings += 1;
                if first_warning.is_none() {
                    first_warning = Some(finding.message.as_str());
                }
            }
        }
        let total = errors + warnings;
        let detail = match first_error.or(first_warning) {
            None => "All checks clear.".to_owned(),
            Some(msg) if total > 1 => format!("{msg} (+{} more)", total - 1),
            Some(msg) => msg.to_owned(),
        };
        Self {
            errors,
            warnings,
            detail,
        }
    }

    pub fn summary(
        &self,
        zoom_percent: f64,
        view_mode: Option<bool>,
        on_view_mode: Option<EventHandler<bool>>,
    ) -> Element {
        rsx! {
            CanvasBottomDock {
                findings_errors: self.errors,
                findings_warnings: self.warnings,
                findings_detail: self.detail.clone(),
                view_mode,
                on_view_mode,
                zoom_percent,
            }
        }
    }
}

pub struct CanvasDockState {
    pub selection_available: bool,
    pub zoom_percent: f64,
    pub zoom_scale_ratio: f64,
    pub snap_guide: Option<String>,
    pub anchor: Option<AnchorStatus>,
    pub view_mode: Option<bool>,
    pub on_view_mode: Option<EventHandler<bool>>,
    pub actions: CameraActions,
}

impl StatusFooter {
    pub fn dock(&self, state: CanvasDockState) -> Element {
        rsx! {
            CanvasBottomDock {
                findings_errors: self.errors,
                findings_warnings: self.warnings,
                findings_detail: self.detail.clone(),
                anchor: state.anchor,
                snap_guide: state.snap_guide,
                view_mode: state.view_mode,
                on_view_mode: state.on_view_mode,
                zoom_percent: state.zoom_percent,
                zoom_scale_ratio: state.zoom_scale_ratio,
                selection_available: state.selection_available,
                on_zoom_out: Some(state.actions.zoom_out),
                on_zoom_in: Some(state.actions.zoom_in),
                on_zoom_reset: Some(state.actions.zoom_reset),
                on_fit_board: Some(state.actions.fit_board),
                on_fit_selection: Some(state.actions.fit_selection),
                on_toggle_pan: state.actions.toggle_pan,
            }
        }
    }
}

/// Short + full anchor readout for the dock's optional Layout-only anchor lane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnchorStatus {
    pub label: String,
    pub detail: String,
}

/// Mutually exclusive accordion lane in [`CanvasBottomDock`]'s left status group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusLane {
    Findings,
    Anchor,
}

/// Aggregate findings state driving the severity dot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindingsSeverity {
    Ok,
    Warning,
    Error,
}

/// Toggle one accordion lane: opening `lane` closes any other lane, and toggling
/// the open lane closes it.
#[must_use]
pub fn toggle_status_lane(open: Option<StatusLane>, lane: StatusLane) -> Option<StatusLane> {
    if open == Some(lane) { None } else { Some(lane) }
}

/// The anchor lane exists only while anchor info is provided (Layout only).
#[must_use]
pub fn anchor_lane_visible(anchor: Option<&AnchorStatus>) -> bool {
    anchor.is_some()
}

/// Drop a stale open lane whose content disappeared (e.g. leaving Layout clears Anchor).
#[must_use]
pub fn sanitize_open_lane(
    open: Option<StatusLane>,
    anchor: Option<&AnchorStatus>,
) -> Option<StatusLane> {
    if open == Some(StatusLane::Anchor) && !anchor_lane_visible(anchor) {
        None
    } else {
        open
    }
}

/// The `2D | 3D` switch renders only when both a view mode and its handler are
/// provided; 3D-only consumers (Case) omit both.
#[must_use]
pub const fn show_view_switch(view_mode: Option<bool>, has_handler: bool) -> bool {
    view_mode.is_some() && has_handler
}

/// Aggregate error/warning counts into one severity: any error wins, then warnings.
#[must_use]
pub const fn findings_severity(errors: usize, warnings: usize) -> FindingsSeverity {
    if errors > 0 {
        FindingsSeverity::Error
    } else if warnings > 0 {
        FindingsSeverity::Warning
    } else {
        FindingsSeverity::Ok
    }
}

/// CSS modifier for the severity dot: `ok` | `warn` | `error`.
#[must_use]
pub const fn severity_dot_class(severity: FindingsSeverity) -> &'static str {
    match severity {
        FindingsSeverity::Ok => "ok",
        FindingsSeverity::Warning => "warn",
        FindingsSeverity::Error => "error",
    }
}

const fn plural_suffix(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

/// Short trigger summary, e.g. `2 warnings` or `1 error · 3 warnings`.
#[must_use]
pub fn findings_summary(errors: usize, warnings: usize) -> String {
    match (errors, warnings) {
        (0, 0) => "No findings".to_owned(),
        (count, 0) => format!("{count} error{}", plural_suffix(count)),
        (0, count) => format!("{count} warning{}", plural_suffix(count)),
        (errors, warnings) => format!(
            "{errors} error{} · {warnings} warning{}",
            plural_suffix(errors),
            plural_suffix(warnings)
        ),
    }
}

/// Source driving Zoom/Fit buttons in [`CanvasBottomDock`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockCameraSource {
    None,
    Explicit2D,
    Bridge3D { active: bool },
}

/// Resolve whether dock Zoom/Fit actions come from explicit 2D handlers or the
/// context/prop [`Viewport3dControlBridge`] when in 3D (or 3D-only Case) mode.
/// When `view_mode` is `None` (no `2D | 3D` switch), only an active 3D viewport
/// activates the bridge so 2D-only views without a switch (e.g. Parts module
/// source previews) never show permanently disabled Zoom/Fit buttons.
#[must_use]
pub const fn resolve_dock_camera_source(
    view_mode: Option<bool>,
    has_explicit_actions: bool,
    bridge_active: Option<bool>,
) -> DockCameraSource {
    if has_explicit_actions {
        DockCameraSource::Explicit2D
    } else {
        match (view_mode, bridge_active) {
            (Some(true), Some(active)) => DockCameraSource::Bridge3D { active },
            (None, Some(true)) => DockCameraSource::Bridge3D { active: true },
            _ => DockCameraSource::None,
        }
    }
}

/// Center control between Zoom out/in: the live 2D percentage readout, or omitted
/// in 3D mode (where the adjacent Fit button already resets the 3D view).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockZoomControl {
    Readout2D,
    None,
}

/// Select the zoom-center control: 2D renders the live percentage readout while
/// 3D omits the stale 2D percentage (relying on the adjacent Fit control).
#[must_use]
pub const fn dock_zoom_control(using_3d_bridge: bool) -> DockZoomControl {
    if using_3d_bridge {
        DockZoomControl::None
    } else {
        DockZoomControl::Readout2D
    }
}

/// Collapse the dock's inline zoom lane while a left status lane is expanded so
/// both bottom pills stay on a single clean row without wrapping or colliding.
#[must_use]
pub const fn dock_zoom_collapsed(open: Option<StatusLane>) -> bool {
    open.is_some()
}

#[derive(Props, Clone, PartialEq)]
pub struct CanvasBottomDockProps {
    /// Error/warning counts driving the severity dot + summary.
    #[props(default)]
    pub findings_errors: usize,
    #[props(default)]
    pub findings_warnings: usize,
    /// Expanded detail text; falls back to the summary when empty.
    #[props(default)]
    pub findings_detail: String,
    /// Overrides the default `FindingNavigator` review action.
    #[props(default)]
    pub on_review_findings: Option<EventHandler<()>>,
    /// Anchor readout; `None` outside Layout hides the anchor lane entirely.
    #[props(default)]
    pub anchor: Option<AnchorStatus>,
    /// Optional snap-guide status readout.
    #[props(default)]
    pub snap_guide: Option<String>,
    /// Optional leading pill content inside the right viewport pill (e.g. Parts generator status/Apply).
    #[props(default)]
    pub leading_pill: Option<Element>,
    /// Current view mode (`false` = 2D, `true` = 3D); `None` hides the switch (Case).
    #[props(default)]
    pub view_mode: Option<bool>,
    #[props(default)]
    pub on_view_mode: Option<EventHandler<bool>>,
    /// Optional Split view toggle (Parts workspace) rendered inside the `2D | 3D` segment.
    #[props(default)]
    pub split_view: Option<bool>,
    #[props(default)]
    pub on_split_view: Option<EventHandler<()>>,
    #[props(default = 100.0)]
    pub zoom_percent: f64,
    #[props(default = 1.0)]
    pub zoom_scale_ratio: f64,
    #[props(default)]
    pub on_zoom_out: Option<EventHandler<()>>,
    #[props(default)]
    pub on_zoom_in: Option<EventHandler<()>>,
    /// Makes the zoom readout a reset button when provided.
    #[props(default)]
    pub on_zoom_reset: Option<EventHandler<()>>,
    #[props(default = true)]
    pub board_available: bool,
    #[props(default)]
    pub selection_available: bool,
    #[props(default)]
    pub on_fit_board: Option<EventHandler<()>>,
    #[props(default)]
    pub on_fit_selection: Option<EventHandler<()>>,
    /// Shows the 2D Pan tool toggle (`H`) when provided.
    #[props(default)]
    pub on_toggle_pan: Option<EventHandler<()>>,
    /// Optional 3D viewport control bridge (falls back to context in 3D mode).
    #[props(default)]
    pub viewport_3d: Option<Viewport3dControlBridge>,
}

/// Pan tool toggle. It reads the narrow pan signal itself so toggling the tool
/// repaints only this button, never the workspace that rendered the dock.
#[component]
fn PanToggle(on_toggle: EventHandler<()>) -> Element {
    let pressed = try_use_context::<crate::canvas_surface::PanUiSignal>()
        .is_some_and(|pan| pan.0.read().tool);
    rsx! {
        button {
            class: "dock-ctrl",
            r#type: "button",
            aria_label: "Pan canvas",
            aria_pressed: pressed,
            title: "Pan (H, or hold Space / middle-drag)",
            onkeydown: crate::keyboard::stop_space_pan,
            onclick: move |_| on_toggle.call(()),
            crate::ui::icons::Hand { class: "dock-icon" }
        }
    }
}

/// Single unified bottom canvas dock: accordion Findings/Anchor status on the left,
/// `2D | 3D` + Zoom + Fit pill on the right. The wrapper is `pointer-events: none`
/// with `auto` on both groups so status and viewport controls never overlap.
#[component]
pub fn CanvasBottomDock(props: CanvasBottomDockProps) -> Element {
    let mut open_lane = use_signal(|| None::<StatusLane>);
    let open = sanitize_open_lane(open_lane(), props.anchor.as_ref());
    let severity = findings_severity(props.findings_errors, props.findings_warnings);
    let dot = severity_dot_class(severity);
    let summary = findings_summary(props.findings_errors, props.findings_warnings);
    let detail = if props.findings_detail.is_empty() {
        summary.clone()
    } else {
        props.findings_detail.clone()
    };
    let findings_nav = try_use_context::<FindingNavigator>();
    let on_review_findings = props.on_review_findings;
    let show_switch = show_view_switch(props.view_mode, props.on_view_mode.is_some());
    let bridge_3d = props
        .viewport_3d
        .clone()
        .or_else(try_use_context::<Viewport3dControlBridge>);
    let has_explicit_actions = props.on_zoom_out.is_some()
        || props.on_zoom_in.is_some()
        || props.on_fit_board.is_some()
        || props.on_fit_selection.is_some();
    let camera_source = resolve_dock_camera_source(
        props.view_mode,
        has_explicit_actions,
        bridge_3d.as_ref().map(Viewport3dControlBridge::is_active),
    );
    let using_3d_bridge = matches!(camera_source, DockCameraSource::Bridge3D { .. });
    let bridge_active = matches!(camera_source, DockCameraSource::Bridge3D { active: true });
    let zoom_control = dock_zoom_control(using_3d_bridge);
    let bridge_command = |command: fn(&Viewport3dControlBridge) -> bool| {
        let bridge = bridge_3d.clone();
        move |()| {
            if let Some(bridge) = &bridge {
                let _ = command(bridge);
            }
        }
    };
    let bridge_zoom_out = use_callback(bridge_command(Viewport3dControlBridge::zoom_out));
    let bridge_zoom_in = use_callback(bridge_command(Viewport3dControlBridge::zoom_in));
    let bridge_fit = use_callback(bridge_command(Viewport3dControlBridge::fit));
    let on_zoom_out = props
        .on_zoom_out
        .or(using_3d_bridge.then_some(bridge_zoom_out));
    let on_zoom_in = props
        .on_zoom_in
        .or(using_3d_bridge.then_some(bridge_zoom_in));
    let on_fit_board = props.on_fit_board.or(using_3d_bridge.then_some(bridge_fit));
    let zoom_disabled = using_3d_bridge && !bridge_active;
    let fit_board_disabled = !props.board_available || zoom_disabled;
    let on_toggle_pan = props.on_toggle_pan.filter(|_| !using_3d_bridge);
    let has_leading_pill = props.leading_pill.is_some();
    let split_active = props.split_view == Some(true);
    let has_right_controls = has_leading_pill
        || show_switch
        || on_toggle_pan.is_some()
        || on_zoom_out.is_some()
        || on_zoom_in.is_some()
        || on_fit_board.is_some()
        || props.on_fit_selection.is_some();
    let status_expanded = dock_zoom_collapsed(open);
    let view_3d = props.view_mode == Some(true);
    let on_view_mode = props.on_view_mode;

    rsx! {
        div { class: "canvas-bottom-dock", "data-status-expanded": status_expanded,
            div { class: "status-accordion", role: "region", aria_label: "Canvas status",
                button {
                    id: "m1-layout-findings-trigger",
                    class: "status-trigger",
                    r#type: "button",
                    aria_expanded: open == Some(StatusLane::Findings),
                    aria_controls: "canvas-dock-findings-lane",
                    onkeydown: crate::keyboard::stop_space_pan,
                    onclick: move |_| open_lane.set(toggle_status_lane(open_lane(), StatusLane::Findings)),
                    span { class: "status-dot {dot}", aria_hidden: "true" }
                    span { "{summary}" }
                    crate::ui::icons::ChevronRight { class: "chevron" }
                }
                div {
                    id: "canvas-dock-findings-lane",
                    class: if open == Some(StatusLane::Findings) { "status-lane open" } else { "status-lane" },
                    "aria-hidden": if open == Some(StatusLane::Findings) { "false" } else { "true" },
                    inert: (open != Some(StatusLane::Findings)).then_some(""),
                    div { class: "status-lane-inner",
                        span { "{detail}" }
                        button {
                            class: "status-link",
                            r#type: "button",
                            onkeydown: crate::keyboard::stop_space_pan,
                            onclick: move |_| {
                                if let Some(review) = &on_review_findings {
                                    review.call(());
                                } else if let Some(nav) = &findings_nav {
                                    nav.toggle_layout_findings();
                                }
                            },
                            "Review"
                        }
                    }
                }
                if let Some(anchor) = props.anchor.as_ref() {
                    span { class: "ctrl-sep", aria_hidden: "true" }
                    button {
                        class: "status-trigger status-anchor-trigger",
                        r#type: "button",
                        aria_expanded: open == Some(StatusLane::Anchor),
                        aria_controls: "canvas-dock-anchor-lane",
                        aria_label: "Anchor: {anchor.label}",
                        onkeydown: crate::keyboard::stop_space_pan,
                        onclick: move |_| open_lane.set(toggle_status_lane(open_lane(), StatusLane::Anchor)),
                        crate::ui::icons::Crosshair { class: "status-anchor-icon" }
                        span { "{anchor.label}" }
                        crate::ui::icons::ChevronRight { class: "chevron" }
                    }
                    div {
                        id: "canvas-dock-anchor-lane",
                        class: if open == Some(StatusLane::Anchor) { "status-lane open" } else { "status-lane" },
                        "aria-hidden": if open == Some(StatusLane::Anchor) { "false" } else { "true" },
                        inert: (open != Some(StatusLane::Anchor)).then_some(""),
                        div { class: "status-lane-inner",
                            span { class: "anchor-readout", "{anchor.detail}" }
                        }
                    }
                }
                if let Some(guide) = props
                    .snap_guide
                    .as_deref()
                    .map(str::trim)
                    .filter(|guide| !guide.is_empty())
                {
                    span { class: "ctrl-sep", aria_hidden: "true" }
                    span {
                        class: "canvas-dock-snap",
                        role: "status",
                        title: "{guide}",
                        "{guide}"
                    }
                }
            }
            if has_right_controls {
                div { class: "canvas-dock-pill", role: "group", aria_label: "Canvas view controls",
                    if let Some(leading) = props.leading_pill {
                        {leading}
                    }
                    if show_switch {
                        div { class: "view-seg-wrap",
                            onkeydown: crate::keyboard::stop_space_pan,
                            ToggleGroup {
                                aria_label: "View mode",
                                class: "view-seg",
                                horizontal: true,
                                pressed: Some(if split_active {
                                    HashSet::new()
                                } else if view_3d {
                                    [1].into_iter().collect()
                                } else {
                                    [0].into_iter().collect()
                                }),
                                on_pressed_change: move |next: HashSet<usize>| {
                                    if let Some(handler) = &on_view_mode {
                                        if next.contains(&1) {
                                            handler.call(true);
                                        } else if next.contains(&0) {
                                            handler.call(false);
                                        }
                                    }
                                },
                                ToggleItem { index: 0usize, title: "2D view", "2D" }
                                ToggleItem { index: 1usize, title: "3D view", "3D" }
                            }
                            if let Some(on_split) = props.on_split_view {
                                span { class: "ctrl-sep", aria_hidden: "true" }
                                button {
                                    class: "dock-ctrl parts-split",
                                    r#type: "button",
                                    aria_pressed: split_active,
                                    title: "Split footprint and 3D model",
                                    onclick: move |_| on_split.call(()),
                                    "Split"
                                }
                            }
                        }
                    }
                    if on_zoom_out.is_some() || on_zoom_in.is_some() {
                        div {
                            class: if status_expanded { "dock-zoom-lane is-collapsed" } else { "dock-zoom-lane" },
                            "aria-hidden": status_expanded.then_some("true"),
                            inert: status_expanded.then_some(""),
                            div { class: "dock-zoom-lane-inner",
                                if show_switch {
                                    span { class: "ctrl-sep", aria_hidden: "true" }
                                }
                                if let Some(zoom_out) = on_zoom_out {
                                    button {
                                        class: "dock-ctrl",
                                        r#type: "button",
                                        aria_label: "Zoom out",
                                        title: "Zoom out",
                                        disabled: zoom_disabled,
                                        onkeydown: crate::keyboard::stop_space_pan,
                                        onclick: move |_| zoom_out.call(()),
                                        "−"
                                    }
                                }
                                if zoom_control == DockZoomControl::Readout2D {
                                    if let Some(zoom_reset) = props.on_zoom_reset {
                                        button {
                                            class: "dock-ctrl dock-zoom-reset",
                                            r#type: "button",
                                            aria_label: "Reset zoom",
                                            title: "Reset zoom",
                                            onkeydown: crate::keyboard::stop_space_pan,
                                            onclick: move |_| zoom_reset.call(()),
                                            ZoomReadout { scale_ratio: props.zoom_scale_ratio, fallback_percent: props.zoom_percent }
                                        }
                                    } else {
                                        ZoomReadout { scale_ratio: props.zoom_scale_ratio, fallback_percent: props.zoom_percent }
                                    }
                                }
                                if let Some(zoom_in) = on_zoom_in {
                                    button {
                                        class: "dock-ctrl",
                                        r#type: "button",
                                        aria_label: "Zoom in",
                                        title: "Zoom in",
                                        disabled: zoom_disabled,
                                        onkeydown: crate::keyboard::stop_space_pan,
                                        onclick: move |_| zoom_in.call(()),
                                        "+"
                                    }
                                }
                            }
                        }
                    }
                    if let Some(toggle) = on_toggle_pan {
                        if show_switch || on_zoom_out.is_some() || on_zoom_in.is_some() {
                            span { class: "ctrl-sep", aria_hidden: "true" }
                        }
                        PanToggle { on_toggle: toggle }
                    }
                    if on_fit_board.is_some() || props.on_fit_selection.is_some() {
                        if show_switch || on_toggle_pan.is_some() || on_zoom_out.is_some() || on_zoom_in.is_some() {
                            span { class: "ctrl-sep", aria_hidden: "true" }
                        }
                        if let Some(fit_board) = on_fit_board {
                            button {
                                class: "dock-ctrl dock-fit-board",
                                r#type: "button",
                                aria_label: "Fit board",
                                title: "Fit board",
                                disabled: fit_board_disabled,
                                onkeydown: crate::keyboard::stop_space_pan,
                                onclick: move |_| fit_board.call(()),
                                crate::ui::icons::Maximize { class: "dock-icon" }
                                span { class: "ctrl-label", "Fit" }
                            }
                        }
                        if let Some(fit_selection) = props.on_fit_selection {
                            button {
                                class: "dock-ctrl dock-fit-selection",
                                r#type: "button",
                                aria_label: "Fit selection",
                                title: "Fit selection",
                                disabled: !props.selection_available,
                                onkeydown: crate::keyboard::stop_space_pan,
                                onclick: move |_| fit_selection.call(()),
                                crate::ui::icons::Crosshair { class: "dock-icon" }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod dock_tests {
    use super::*;

    fn anchor_fixture() -> AnchorStatus {
        AnchorStatus {
            label: "R2C3".to_owned(),
            detail: "Placed from R2C3".to_owned(),
        }
    }

    #[test]
    fn status_lane_toggle_is_mutually_exclusive() {
        let mut open = None;
        open = toggle_status_lane(open, StatusLane::Findings);
        assert_eq!(open, Some(StatusLane::Findings));
        open = toggle_status_lane(open, StatusLane::Anchor);
        assert_eq!(open, Some(StatusLane::Anchor));
        open = toggle_status_lane(open, StatusLane::Findings);
        assert_eq!(open, Some(StatusLane::Findings));
        open = toggle_status_lane(open, StatusLane::Anchor);
        assert_eq!(open, Some(StatusLane::Anchor));
        open = toggle_status_lane(open, StatusLane::Anchor);
        assert_eq!(open, None);
    }

    #[test]
    fn toggling_the_open_lane_closes_it() {
        assert_eq!(
            toggle_status_lane(Some(StatusLane::Findings), StatusLane::Findings),
            None
        );
        assert_eq!(
            toggle_status_lane(Some(StatusLane::Anchor), StatusLane::Anchor),
            None
        );
    }

    #[test]
    fn anchor_lane_hides_without_anchor() {
        assert!(!anchor_lane_visible(None));
        let anchor = anchor_fixture();
        assert!(anchor_lane_visible(Some(&anchor)));
    }

    #[test]
    fn stale_anchor_lane_is_cleared() {
        assert_eq!(sanitize_open_lane(Some(StatusLane::Anchor), None), None);
        assert_eq!(
            sanitize_open_lane(Some(StatusLane::Findings), None),
            Some(StatusLane::Findings)
        );
        assert_eq!(sanitize_open_lane(None, None), None);
        let anchor = anchor_fixture();
        assert_eq!(
            sanitize_open_lane(Some(StatusLane::Anchor), Some(&anchor)),
            Some(StatusLane::Anchor)
        );
    }

    #[test]
    fn view_switch_hides_for_3d_only_case() {
        assert!(!show_view_switch(None, false));
        assert!(!show_view_switch(Some(true), false));
        assert!(!show_view_switch(None, true));
        assert!(show_view_switch(Some(false), true));
        assert!(show_view_switch(Some(true), true));
    }

    #[test]
    fn severity_mapping_prefers_errors_then_warnings() {
        assert_eq!(findings_severity(0, 0), FindingsSeverity::Ok);
        assert_eq!(findings_severity(0, 2), FindingsSeverity::Warning);
        assert_eq!(findings_severity(1, 0), FindingsSeverity::Error);
        assert_eq!(findings_severity(1, 5), FindingsSeverity::Error);
        assert_eq!(severity_dot_class(FindingsSeverity::Ok), "ok");
        assert_eq!(severity_dot_class(FindingsSeverity::Warning), "warn");
        assert_eq!(severity_dot_class(FindingsSeverity::Error), "error");
    }

    #[test]
    fn findings_summary_counts_read_cleanly() {
        assert_eq!(findings_summary(0, 0), "No findings");
        assert_eq!(findings_summary(0, 1), "1 warning");
        assert_eq!(findings_summary(0, 2), "2 warnings");
        assert_eq!(findings_summary(1, 0), "1 error");
        assert_eq!(findings_summary(1, 3), "1 error · 3 warnings");
        assert_eq!(findings_summary(2, 1), "2 errors · 1 warning");
    }

    #[test]
    fn dock_camera_source_selects_explicit_2d_or_3d_bridge() {
        assert_eq!(
            resolve_dock_camera_source(Some(false), true, Some(true)),
            DockCameraSource::Explicit2D
        );
        assert_eq!(
            resolve_dock_camera_source(Some(false), false, Some(true)),
            DockCameraSource::None
        );
        assert_eq!(
            resolve_dock_camera_source(Some(true), false, Some(false)),
            DockCameraSource::Bridge3D { active: false }
        );
        assert_eq!(
            resolve_dock_camera_source(Some(true), false, Some(true)),
            DockCameraSource::Bridge3D { active: true }
        );
        assert_eq!(
            resolve_dock_camera_source(None, false, Some(true)),
            DockCameraSource::Bridge3D { active: true }
        );
        assert_eq!(
            resolve_dock_camera_source(None, false, Some(false)),
            DockCameraSource::None
        );
        assert_eq!(
            resolve_dock_camera_source(Some(true), false, None),
            DockCameraSource::None
        );
    }

    #[test]
    fn zoom_center_control_selects_readout_2d_or_none_3d() {
        assert_eq!(dock_zoom_control(false), DockZoomControl::Readout2D);
        assert_eq!(dock_zoom_control(true), DockZoomControl::None);
        let source_2d = resolve_dock_camera_source(Some(false), true, Some(true));
        assert_eq!(
            dock_zoom_control(matches!(source_2d, DockCameraSource::Bridge3D { .. })),
            DockZoomControl::Readout2D
        );
        for active in [false, true] {
            let source_3d = resolve_dock_camera_source(Some(true), false, Some(active));
            assert_eq!(
                dock_zoom_control(matches!(source_3d, DockCameraSource::Bridge3D { .. })),
                DockZoomControl::None
            );
        }
    }

    #[test]
    fn zoom_lane_collapses_while_status_lane_is_expanded() {
        assert!(!dock_zoom_collapsed(None));
        assert!(dock_zoom_collapsed(Some(StatusLane::Findings)));
        assert!(dock_zoom_collapsed(Some(StatusLane::Anchor)));
    }

    #[test]
    fn snap_guide_footer_readout_renders_non_empty_and_hides_when_blank_or_none() {
        use boardstudio_application::interactions::{SnapGuide, SnapGuideKind, SnapGuideLine};
        use boardstudio_model::model::Vec2;

        let guide = SnapGuide {
            at: Vec2::default(),
            from: Vec2::default(),
            to: Vec2::default(),
            label: "SW1 · align X · SW1 · align Y".into(),
            lines: vec![
                SnapGuideLine {
                    from: Vec2::default(),
                    to: Vec2 { x: 0.0, y: 10.0 },
                    kind: SnapGuideKind::AlignmentX,
                    label: "SW1 · align X".into(),
                },
                SnapGuideLine {
                    from: Vec2::default(),
                    to: Vec2 { x: 10.0, y: 0.0 },
                    kind: SnapGuideKind::AlignmentY,
                    label: "SW1 · align Y".into(),
                },
            ],
        };
        let text = crate::canvas_surface::format_snap_guide_readout(&guide);
        assert_eq!(text.as_deref(), Some("SW1 · align X + Y"));

        #[derive(Clone, Copy)]
        struct DockProbe(Signal<Option<String>>);

        #[derive(Clone, Default)]
        struct ProbeSlot(std::rc::Rc<std::cell::RefCell<Option<Signal<Option<String>>>>>);

        fn dock_host() -> Element {
            let probe = use_context::<DockProbe>();
            rsx! {
                CanvasBottomDock {
                    snap_guide: (probe.0)(),
                }
            }
        }

        fn dock_root() -> Element {
            let slot = use_context::<ProbeSlot>();
            let sig = use_signal(|| None::<String>);
            *slot.0.borrow_mut() = Some(sig);
            use_context_provider(|| DockProbe(sig));
            rsx! { dock_host {} }
        }

        let slot = ProbeSlot::default();
        let mut dom = VirtualDom::new(dock_root);
        dom.provide_root_context(slot.clone());
        let initial = format!("{:?}", dom.rebuild_to_vec());
        assert!(!initial.contains("SW1 · align X + Y"));

        let mut sig = slot.0.borrow().expect("signal initialized");
        dom.in_runtime(|| sig.set(text));
        let with_guide = format!("{:?}", dom.render_immediate_to_vec());
        assert!(with_guide.contains("SW1 · align X + Y"));

        dom.in_runtime(|| sig.set(Some("   ".into())));
        let blank_cleared = dom.render_immediate_to_vec();
        let blank_rendered = format!("{blank_cleared:?}");
        assert!(
            blank_cleared.edits.iter().any(|edit| matches!(
                edit,
                dioxus::core::Mutation::Remove { .. } | dioxus::core::Mutation::ReplaceWith { .. }
            )),
            "expected blank snap guide to remove readout: {blank_rendered}"
        );
        assert!(!blank_rendered.contains("SW1 · align X + Y"));
    }
}
