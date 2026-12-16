use boardstudio_web_ui_model::{
    Workspace,
    state::{CompactPanelState, PanelSide},
};
use dioxus::prelude::{ReadableExt, Signal, WritableExt};

pub const DEFAULT_PANEL_WIDTH: f64 = 396.0;
pub const MAX_PANEL_WIDTH: f64 = 640.0;
pub const DEFAULT_SHEET_HEIGHT: f64 = 400.0;
const MIN_PANEL_WIDTH: f64 = 361.0;
const MIN_SHEET_HEIGHT: f64 = 224.0;

/// Short viewports can lower the floor so the default still fits at 45dvh.
pub fn sheet_height_bounds(available: f64, viewport_height: f64) -> (f64, f64) {
    let maximum = (available - (available * 0.38).min(192.0)).max(0.0);
    let minimum = MIN_SHEET_HEIGHT.min(initial_sheet_height(viewport_height));
    (minimum.min(maximum), maximum)
}

pub fn initial_sheet_height(viewport_height: f64) -> f64 {
    DEFAULT_SHEET_HEIGHT.min(viewport_height * 0.45)
}

/// Decode a persisted narrow bottom-sheet height. `None` for missing,
/// malformed, non-finite, or non-positive values.
pub fn decode_sheet_height(raw: Option<&str>) -> Option<f64> {
    raw.and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value > 0.0)
}

/// Encode a committed sheet height for browser storage. `None` for values
/// that must never persist (non-finite or non-positive).
pub fn encode_sheet_height(height: f64) -> Option<String> {
    (height.is_finite() && height > 0.0).then(|| height.to_string())
}

/// Resolve the narrow bottom-sheet height: the stored value clamped into the
/// live viewport/available bounds, or the default when missing or non-finite.
pub fn resolve_sheet_height(stored: Option<f64>, available: f64, viewport_height: f64) -> f64 {
    let (minimum, maximum) = sheet_height_bounds(available, viewport_height);
    stored
        .filter(|value| value.is_finite())
        .unwrap_or_else(|| initial_sheet_height(viewport_height))
        .clamp(minimum, maximum)
}

pub const fn minimum_panel_width() -> f64 {
    MIN_PANEL_WIDTH
}

pub fn clamp_panel_width(requested: f64, available: f64) -> f64 {
    let minimum = minimum_panel_width();
    let maximum = MAX_PANEL_WIDTH.min(available.max(minimum));
    if requested.is_finite() {
        requested.clamp(minimum, maximum)
    } else {
        minimum
    }
}

/// One semantic tab slot inside the workspace right panel.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PanelTabSlot {
    pub side: PanelSide,
    pub label: &'static str,
    pub aria_label: &'static str,
}

/// Per-workspace semantic panel tabs replacing hardcoded `Objects | Inspect`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WorkspacePanelTabs {
    pub tabs: [PanelTabSlot; 2],
    pub default_side: PanelSide,
}

impl Default for WorkspacePanelTabs {
    fn default() -> Self {
        Self::legacy()
    }
}

impl WorkspacePanelTabs {
    pub const fn for_workspace(workspace: Workspace) -> Self {
        match workspace {
            Workspace::Layout => Self::layout(),
            Workspace::Pcb => Self::pcb(),
            Workspace::Keymap => Self::keymap(),
            Workspace::Keycaps => Self::keycaps(),
            Workspace::Case => Self::case(),
            Workspace::Parts => Self::parts(),
            Workspace::Export => Self::legacy(),
        }
    }

    const fn of(
        first: (PanelSide, &'static str, &'static str),
        second: (PanelSide, &'static str, &'static str),
        default_side: PanelSide,
    ) -> Self {
        Self {
            tabs: [
                PanelTabSlot {
                    side: first.0,
                    label: first.1,
                    aria_label: first.2,
                },
                PanelTabSlot {
                    side: second.0,
                    label: second.1,
                    aria_label: second.2,
                },
            ],
            default_side,
        }
    }

    pub const fn legacy() -> Self {
        Self::of(
            (PanelSide::Objects, "Objects", "Objects"),
            (PanelSide::Inspector, "Inspect", "Inspector"),
            PanelSide::Objects,
        )
    }

    pub const fn layout() -> Self {
        Self::of(
            (PanelSide::Inspector, "Inspect", "Layout inspector"),
            (PanelSide::Objects, "Board", "Layout board"),
            PanelSide::Inspector,
        )
    }

    pub const fn pcb() -> Self {
        Self::of(
            (PanelSide::Inspector, "Wiring", "PCB wiring"),
            (PanelSide::Objects, "Nets", "PCB nets"),
            PanelSide::Inspector,
        )
    }

    pub const fn parts() -> Self {
        Self::of(
            (PanelSide::Objects, "Catalog", "Parts catalog"),
            (PanelSide::Inspector, "Customize", "Parts customization"),
            PanelSide::Objects,
        )
    }

    pub const fn keymap() -> Self {
        Self::of(
            (PanelSide::Inspector, "Bindings", "Keymap bindings"),
            (PanelSide::Objects, "Layers", "Keymap layers"),
            PanelSide::Inspector,
        )
    }

    pub const fn keycaps() -> Self {
        Self::of(
            (PanelSide::Inspector, "Style", "Keycap style"),
            (PanelSide::Objects, "Fit", "Keycap fit"),
            PanelSide::Inspector,
        )
    }

    pub const fn case() -> Self {
        Self::of(
            (PanelSide::Inspector, "Settings", "Case settings"),
            (PanelSide::Objects, "Case parts", "Case parts"),
            PanelSide::Inspector,
        )
    }

    pub const fn slot_for(self, side: PanelSide) -> PanelTabSlot {
        if self.tabs[0].side as u8 == side as u8 {
            self.tabs[0]
        } else {
            self.tabs[1]
        }
    }

    pub const fn slot_index(self, side: PanelSide) -> usize {
        if self.tabs[0].side as u8 == side as u8 {
            0
        } else {
            1
        }
    }
}

/// Default panel tab side for a workspace when no user selection is remembered yet.
pub const fn default_panel_side(workspace: Workspace) -> PanelSide {
    WorkspacePanelTabs::for_workspace(workspace).default_side
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PanelMode {
    Pinned,
    Collapsed,
}

impl PanelMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pinned" => Some(Self::Pinned),
            "autohide" => Some(Self::Pinned),
            "collapsed" => Some(Self::Collapsed),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pinned => "pinned",
            Self::Collapsed => "collapsed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelSettings {
    pub mode: PanelMode,
    pub width: Option<f64>,
}

impl PanelSettings {
    pub const fn default_pinned() -> Self {
        Self {
            mode: PanelMode::Pinned,
            width: None,
        }
    }
}

pub fn decode_settings(mode: Option<&str>, width: Option<f64>) -> PanelSettings {
    PanelSettings {
        mode: mode.and_then(PanelMode::parse).unwrap_or(PanelMode::Pinned),
        width: width
            .filter(|value| value.is_finite())
            .map(|value| clamp_panel_width(value, MAX_PANEL_WIDTH)),
    }
}

/// Open the Parts workspace with its browser panel visible.
///
/// Hook-free by design: event handlers call this from `use_callback`, where
/// taking a hook (`try_use_app_store`) would corrupt Dioxus hook indices.
pub fn browse_parts_workspace(mut workspace: Signal<Workspace>, panels: CompactPanelState) {
    if *workspace.peek() != Workspace::Parts {
        workspace.set(Workspace::Parts);
    }
    super::select_panel(panels, Some(PanelSide::Objects));
}

/// Decide whether selecting `context` in the Objects tree should change the
/// active panel tab.
///
/// On desktop (where Objects and Inspect share the single right panel), clicking
/// inside the Objects tree keeps Objects visible so selecting groups or keys
/// never collapses the panel or drops keyboard tree focus; explicit routes
/// (like Outline/Bridge) reveal Inspector separately. On narrow compact viewports,
/// non-group/non-board selections open Inspect in the bottom sheet.
#[must_use]
pub fn tree_selection_panel_update(
    context: &boardstudio_web_ui_model::tree::TreeContext,
    compact: bool,
) -> Option<PanelSide> {
    use boardstudio_web_ui_model::tree::TreeContext;
    if !compact {
        return None;
    }
    match context {
        TreeContext::Board { .. } | TreeContext::LayoutGroup { .. } => None,
        _ => Some(PanelSide::Inspector),
    }
}

/// Only compact viewports dismiss the bottom sheet when arming matrix placement
/// from Parts; desktop keeps the unified right panel open.
#[must_use]
pub const fn should_close_panels_on_matrix_place(compact: bool) -> bool {
    compact
}

#[cfg(test)]
mod behavior_tests;
