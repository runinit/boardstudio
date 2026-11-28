use boardstudio_web_ui_model::{Workspace, state::CompactPanelState};
use dioxus::prelude::{ReadableExt, Signal, WritableExt, try_consume_context};

pub const DEFAULT_PANEL_WIDTH: f64 = 360.0;
pub const MAX_PANEL_WIDTH: f64 = 640.0;
pub const DEFAULT_SHEET_HEIGHT: f64 = 400.0;
const MIN_PANEL_WIDTH: f64 = 328.0;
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PanelSide {
    Objects,
    Inspector,
}

impl PanelSide {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Objects => "Objects",
            Self::Inspector => "Inspect",
        }
    }

    pub(crate) const fn tab_value(self) -> &'static str {
        match self {
            Self::Objects => "objects",
            Self::Inspector => "inspector",
        }
    }

    pub const fn storage_side(self) -> &'static str {
        match self {
            Self::Objects => "left",
            Self::Inspector => "right",
        }
    }

    pub fn resize_width(self, requested: f64, available: f64) -> f64 {
        let minimum = self.minimum_width();
        let maximum = MAX_PANEL_WIDTH.min(available.max(minimum));
        if requested.is_finite() {
            requested.clamp(minimum, maximum)
        } else {
            minimum
        }
    }

    pub fn minimum_width(self) -> f64 {
        MIN_PANEL_WIDTH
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

    pub const fn legacy() -> Self {
        Self {
            tabs: [
                PanelTabSlot {
                    side: PanelSide::Objects,
                    label: "Objects",
                    aria_label: "Objects",
                },
                PanelTabSlot {
                    side: PanelSide::Inspector,
                    label: "Inspect",
                    aria_label: "Inspector",
                },
            ],
            default_side: PanelSide::Objects,
        }
    }

    pub const fn layout() -> Self {
        Self {
            tabs: [
                PanelTabSlot {
                    side: PanelSide::Inspector,
                    label: "Inspect",
                    aria_label: "Layout inspector",
                },
                PanelTabSlot {
                    side: PanelSide::Objects,
                    label: "Board",
                    aria_label: "Layout board",
                },
            ],
            default_side: PanelSide::Inspector,
        }
    }

    pub const fn pcb() -> Self {
        Self {
            tabs: [
                PanelTabSlot {
                    side: PanelSide::Inspector,
                    label: "Wiring",
                    aria_label: "PCB wiring",
                },
                PanelTabSlot {
                    side: PanelSide::Objects,
                    label: "Nets",
                    aria_label: "PCB nets",
                },
            ],
            default_side: PanelSide::Inspector,
        }
    }

    pub const fn parts() -> Self {
        Self {
            tabs: [
                PanelTabSlot {
                    side: PanelSide::Objects,
                    label: "Catalog",
                    aria_label: "Parts catalog",
                },
                PanelTabSlot {
                    side: PanelSide::Inspector,
                    label: "Customize",
                    aria_label: "Parts customization",
                },
            ],
            default_side: PanelSide::Objects,
        }
    }

    pub const fn keymap() -> Self {
        Self {
            tabs: [
                PanelTabSlot {
                    side: PanelSide::Inspector,
                    label: "Bindings",
                    aria_label: "Keymap bindings",
                },
                PanelTabSlot {
                    side: PanelSide::Objects,
                    label: "Layers",
                    aria_label: "Keymap layers",
                },
            ],
            default_side: PanelSide::Inspector,
        }
    }

    pub const fn keycaps() -> Self {
        Self {
            tabs: [
                PanelTabSlot {
                    side: PanelSide::Inspector,
                    label: "Style",
                    aria_label: "Keycap style",
                },
                PanelTabSlot {
                    side: PanelSide::Objects,
                    label: "Fit",
                    aria_label: "Keycap fit",
                },
            ],
            default_side: PanelSide::Inspector,
        }
    }

    pub const fn case() -> Self {
        Self {
            tabs: [
                PanelTabSlot {
                    side: PanelSide::Inspector,
                    label: "Settings",
                    aria_label: "Case settings",
                },
                PanelTabSlot {
                    side: PanelSide::Objects,
                    label: "Case parts",
                    aria_label: "Case parts",
                },
            ],
            default_side: PanelSide::Inspector,
        }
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

pub fn decode_settings(side: PanelSide, mode: Option<&str>, width: Option<f64>) -> PanelSettings {
    PanelSettings {
        mode: mode.and_then(PanelMode::parse).unwrap_or(PanelMode::Pinned),
        width: width
            .filter(|value| value.is_finite())
            .map(|value| side.resize_width(value, MAX_PANEL_WIDTH)),
    }
}

/// Open the Parts workspace with its browser panel visible.
///
/// Hook-free by design: event handlers call this from `use_callback`, where
/// taking a hook (`try_use_app_store`) would corrupt Dioxus hook indices.
/// The `WorkbenchApp` shell effect owns the resulting transition side effects.
pub fn browse_parts_workspace(
    mut workspace: Signal<Workspace>,
    compact_open: Signal<bool>,
    mut settings: Signal<PanelSettings>,
    compact: bool,
) {
    if *workspace.peek() != Workspace::Parts {
        workspace.set(Workspace::Parts);
    }
    if let Some(state) = try_consume_context::<CompactPanelState>()
        && state.objects_open == compact_open
    {
        super::select_panel(state, Some(PanelSide::Objects));
    } else if compact {
        set_bool(compact_open, true);
    } else {
        let mut current = *settings.peek();
        if current.mode != PanelMode::Pinned {
            current.mode = PanelMode::Pinned;
            settings.set(current);
        }
    }
}

/// Decide whether selecting `context` in the Objects tree should change the
/// active panel tab `(close_objects, open_inspect)`.
///
/// On desktop (where Objects and Inspect share the single right panel), clicking
/// inside the Objects tree keeps Objects visible so selecting groups or keys
/// never collapses the panel or drops keyboard tree focus; explicit routes
/// (like Outline/Bridge) pin Inspector separately. On narrow compact viewports,
/// non-group/non-board selections open Inspect in the bottom sheet.
#[must_use]
pub fn tree_selection_panel_update(
    context: &boardstudio_web_ui_model::tree::TreeContext,
    compact: bool,
) -> (bool, bool) {
    use boardstudio_web_ui_model::tree::TreeContext;
    if !compact {
        return (false, false);
    }
    match context {
        TreeContext::Board { .. } | TreeContext::LayoutGroup { .. } => (false, false),
        _ => (true, true),
    }
}

/// Only compact viewports dismiss the bottom sheet when arming matrix placement
/// from Parts; desktop keeps the unified right panel open.
#[must_use]
pub const fn should_close_panels_on_matrix_place(compact: bool) -> bool {
    compact
}

pub(crate) fn set_bool(mut signal: Signal<bool>, value: bool) {
    if *signal.peek() != value {
        signal.set(value);
    }
}

#[cfg(test)]
mod behavior_tests;
