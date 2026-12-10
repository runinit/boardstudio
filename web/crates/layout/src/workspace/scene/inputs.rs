//! Leaf input and projection structs for the Layout 2D SVG scene.

use crate::objects::{self, LayoutSnapSettings, LayoutWorkspaceState};
use crate::presentation::outline_snapping;
use crate::workspace::canvas_adapter::LayoutPointer;
pub(crate) use crate::workspace::types::CanvasSelectionState;
use crate::workspace::types::LayoutRuntimeBundle;
use boardstudio_application::{AcceptedSnapshot, ReadModel, Scope, interactions::SnapGuide};
use boardstudio_model::model::{Part, Vec2};
use boardstudio_web_ui_model::AppStore;
use boardstudio_web_ui_model::selection::SelectionAdapter;
use boardstudio_web_ui_model::state::LayoutOwnerIdentity;
use boardstudio_web_ui_shared::canvas_surface::{CanvasEventHandlers, SceneBounds, SvgRef};
use dioxus::prelude::*;
use std::rc::Rc;

pub(crate) struct OutlineOverlay {
    pub outline_pitch: Vec2,
    pub outline_snap_origins: Rc<Vec<outline_snapping::Origin>>,
    pub outline_snap_settings: LayoutSnapSettings,
    pub canvas_grid: objects::LayoutCanvasGridStyle,
    pub outline_overlay_key: Option<String>,
}

pub(crate) struct LayoutCanvasInputs<'a> {
    pub store: AppStore,
    pub layout_state: LayoutWorkspaceState,
    pub scope: &'a Scope,
    pub snapshot: &'a AcceptedSnapshot,
    pub model: &'a ReadModel,
    pub owner: &'a LayoutOwnerIdentity,
    pub adapter: &'a SelectionAdapter,
    pub camera: &'a SceneBounds,
    pub svg: &'a SvgRef,
    pub zoom_surface_size: Signal<(f64, f64)>,
    pub handlers: &'a CanvasEventHandlers,
    pub pointer: &'a LayoutPointer,
    pub bundle: &'a LayoutRuntimeBundle,
    pub overlay: &'a OutlineOverlay,
    pub selection: &'a CanvasSelectionState,
    pub delete_action: Option<objects::RailDeleteAction>,
    pub canvas_aria_label: &'a str,
    pub visible: &'a [&'a Part],
    pub snap_guide: Option<&'a SnapGuide>,
}
