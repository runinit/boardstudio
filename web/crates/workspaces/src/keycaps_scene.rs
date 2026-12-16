//! Accepted-snapshot projection and physical 2D scene for the Keycaps workspace.
use crate::keycap_support::{is_supported_key, keycap_size};
use boardstudio_application::{AcceptedSnapshot, ReadModel, Scope};
use boardstudio_model::keycaps::{classify_key_role, resolve_keycap_colors};
use boardstudio_model::model::{
    Board, Contour, KeyBinding, KeycapBoardSettings, KeycapMatrixSettings, Part, PartDefinition,
    PartKind, Pose2, ProjectDoc, Vec2,
};
use boardstudio_web_ui_model::PtrArc;
use boardstudio_web_ui_model::state::{CompactPanelState, LayerVisibility};
use boardstudio_web_ui_model::use_app_store;
use boardstudio_web_ui_shared::panels::{PanelSide, select_panel};
use boardstudio_web_ui_shared::tool_dock::{DockIcon, DockMenu, DockMenuItem};
use boardstudio_web_ui_shared::viewport_3d::sources::use_layout_preview_retention;
use boardstudio_web_ui_shared::workbench_actions::toggle_footprints;
use dioxus::prelude::*;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq)]
pub struct KeycapsView {
    pub board_id: Rc<str>,
    pub board_settings: KeycapBoardSettings,
    pub keys: Vec<KeycapsKey>,
    pub matrices: Vec<KeycapsMatrix>,
    pub assigned_count: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct KeycapsKey {
    pub id: Rc<str>,
    pub reference: Rc<str>,
    pub pose: Pose2,
    pub size: Vec2,
    pub color: Rc<str>,
    /// Legend ink resolved from the key's role palette, readable on `color`.
    pub legend_color: Rc<str>,
    pub legend: Rc<str>,
    pub legend_source: LegendSource,
    pub binding_label: Rc<str>,
    pub search_text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegendSource {
    Binding,
    Explicit,
}

#[derive(Clone, Debug, PartialEq)]
pub struct KeycapsMatrix {
    pub id: Rc<str>,
    pub name: Rc<str>,
    pub settings: KeycapMatrixSettings,
}

/// Index the shared Keymap and Keycaps eligibility rules once per board projection.
pub(crate) struct BoardKeys<'a> {
    members: HashSet<&'a str>,
    definitions: HashMap<&'a str, &'a PartDefinition>,
    matrix_keys: HashSet<&'a str>,
}

impl<'a> BoardKeys<'a> {
    pub(crate) fn new(doc: &'a ProjectDoc, board: &'a Board) -> Self {
        Self {
            members: board.part_ids.iter().map(String::as_str).collect(),
            definitions: doc
                .definitions
                .iter()
                .rev()
                .map(|def| (def.id.as_str(), def))
                .collect(),
            matrix_keys: doc
                .matrices
                .iter()
                .flat_map(|matrix| {
                    let prefix = format!("matrix/{}/", matrix.id);
                    matrix.part_ids.iter().filter_map(move |id| {
                        id.strip_prefix(&prefix)
                            .filter(|suffix| !suffix.contains('/'))
                            .map(|_| id.as_str())
                    })
                })
                .collect(),
        }
    }

    pub(crate) fn iter(
        &self,
        parts: &'a [Part],
    ) -> impl Iterator<Item = (&'a Part, Option<&'a PartDefinition>)> {
        parts.iter().filter_map(|part| {
            let definition = self.definitions.get(part.definition_id.as_str()).copied();
            (self.members.contains(part.id.as_str())
                && (definition.is_some_and(|def| def.kind == PartKind::Switch)
                    || self.matrix_keys.contains(part.id.as_str())))
            .then_some((part, definition))
        })
    }
}

/// Mounted scope for the Keymap/Keycaps design workspaces: keeps the canonical
/// Layout preview warm and pairs the render scope with its accepted snapshot.
pub(crate) fn use_design_workspace_scope() -> Option<(Scope, AcceptedSnapshot)> {
    let store = use_app_store();
    // Keep the canonical Layout preview warm across this workspace's 2D <-> 3D toggles.
    use_layout_preview_retention(store.runtime());
    store.scope.read().clone().zip(store.accepted_snapshot())
}

/// Shared `View` ToolDock lane for the Keymap/Keycaps design workspaces: 2D/3D
/// mode, footprint visibility, and the Layers panel shortcut.
pub(crate) fn use_view_dock_menu(
    panels: CompactPanelState,
    layers: LayerVisibility,
    is_3d: bool,
    on_view_mode: EventHandler<bool>,
) -> Element {
    let on_toggle_footprints = toggle_footprints(layers);
    let footprints_visible = (layers.footprints)() && !(layers.hidden)().contains("Footprints");
    let on_open_layers = use_callback(move |()| {
        select_panel(panels, Some(PanelSide::Objects));
    });
    rsx! {
        DockMenu { id: "view", label: "View".to_owned(), icon: DockIcon::Eye,
            DockMenuItem {
                label: "2D".to_owned(), icon: Some(DockIcon::Grid),
                checked: Some(!is_3d),
                onclick: move |_| on_view_mode.call(false),
            }
            DockMenuItem {
                label: "3D".to_owned(), icon: Some(DockIcon::Cube),
                checked: Some(is_3d),
                onclick: move |_| on_view_mode.call(true),
            }
            if !is_3d {
                DockMenuItem {
                    label: "Footprints".to_owned(), icon: Some(DockIcon::Layers),
                    checked: Some(footprints_visible),
                    keep_open: true,
                    onclick: move |_| on_toggle_footprints.call(()),
                }
            }
            DockMenuItem {
                label: "Layers…".to_owned(), icon: Some(DockIcon::Layers),
                onclick: move |_| on_open_layers.call(()),
            }
        }
    }
}

pub(crate) fn key_transforms(snapshot: &AcceptedSnapshot) -> HashMap<&str, Pose2> {
    snapshot
        .scene
        .transforms
        .iter()
        .rev()
        .map(|transform| (transform.id.as_str(), transform.pose))
        .collect()
}

pub(crate) fn use_board_key_selection(
    snapshot: &AcceptedSnapshot,
    board_id: &str,
) -> impl Fn(&ReadModel, &Scope, &str) -> bool + Clone + 'static {
    let document = PtrArc(snapshot.document.clone());
    let board_id = board_id.to_owned();
    let supported_ids = use_memo(use_reactive((&document, &board_id), |(doc, board_id)| {
        let doc = boardstudio_application::resolved_document(&doc);
        let ids: HashSet<_> = doc
            .boards
            .iter()
            .find(|board| board.id == board_id)
            .map(|board| {
                let keys = BoardKeys::new(&doc, board);
                keys.iter(&doc.parts)
                    .map(|(part, _)| part.id.clone())
                    .collect()
            })
            .unwrap_or_default();
        Rc::new(ids)
    }))();
    move |model, scope, key_id| {
        let Some(snapshot) = model.accepted.as_ref() else {
            return false;
        };
        if Arc::ptr_eq(&snapshot.document, &document.0) && scope.board_id == board_id {
            return supported_ids.contains(key_id);
        }
        // A commit may reach the runtime before the workspace renders its new index.
        let resolved = boardstudio_application::resolved_document(&snapshot.document);
        let doc: &ProjectDoc = &resolved;
        doc.boards
            .iter()
            .find(|board| board.id == scope.board_id)
            .is_some_and(|board| {
                board.part_ids.iter().any(|id| id == key_id)
                    && doc
                        .parts
                        .iter()
                        .any(|part| part.id == key_id && is_supported_key(doc, part))
            })
    }
}

pub fn project(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
    active_board_id: &str,
) -> Option<Rc<KeycapsView>> {
    if scope.session_epoch != snapshot.session_epoch
        || scope.document_id != snapshot.document.id
        || scope.board_id != active_board_id
    {
        return None;
    }
    let resolved = boardstudio_application::resolved_document(&snapshot.document);
    let doc: &ProjectDoc = &resolved;
    let board = doc.boards.iter().find(|b| b.id == active_board_id)?;
    let board_settings = doc
        .keycaps
        .as_ref()
        .and_then(|k| k.boards.get(active_board_id))
        .cloned()
        .unwrap_or_default();
    let board_keys = BoardKeys::new(doc, board);
    let transforms = key_transforms(snapshot);
    let saved_bindings = doc
        .keymap
        .as_ref()
        .and_then(|k| k.layers.first())
        .map(|layer| &layer.bindings);
    let hardware_bindings = hardware_key_bindings(doc, active_board_id);
    let mut assigned_count = 0;
    let keys = board_keys
        .iter(&doc.parts)
        .map(|(p, def)| {
            let s = doc.keycaps.as_ref().and_then(|k| k.keys.get(&p.id));
            let binding = key_binding(saved_bindings, hardware_bindings, &p.id);
            assigned_count += usize::from(binding != "&none");
            let binding_label = key_binding_label(&binding);
            let (legend, legend_source) = s.and_then(|s| s.legend.as_deref()).map_or_else(
                || (binding_label.clone(), LegendSource::Binding),
                |l| (l.to_owned(), LegendSource::Explicit),
            );
            let role = classify_key_role(
                saved_bindings.and_then(|bindings| bindings.get(&p.id)),
                hardware_bindings
                    .and_then(|bindings| bindings.get(&p.id))
                    .map(String::as_str),
            );
            let colors = resolve_keycap_colors(
                &board_settings.color,
                &board_settings.legend_color,
                s.and_then(|s| s.color.as_deref()),
                role,
            );
            let pose = transforms.get(p.id.as_str()).copied().unwrap_or(p.pose);
            KeycapsKey {
                id: Rc::from(p.id.as_str()),
                reference: Rc::from(p.reference.as_str()),
                pose,
                size: keycap_size(p, def, s),
                color: Rc::from(colors.cap.as_str()),
                legend_color: Rc::from(colors.legend.as_str()),
                legend: Rc::from(legend.as_str()),
                legend_source,
                binding_label: Rc::from(binding_label.as_str()),
                search_text: format!("{} {binding_label}", p.reference).to_lowercase(),
            }
        })
        .collect();
    let matrices = doc
        .matrices
        .iter()
        .filter(|m| {
            m.board_id.as_deref() == Some(active_board_id)
                || m.part_ids
                    .iter()
                    .any(|id| board_keys.members.contains(id.as_str()))
        })
        .map(|m| KeycapsMatrix {
            id: Rc::from(m.id.as_str()),
            name: Rc::from(m.name.as_deref().unwrap_or(&m.id)),
            settings: doc
                .keycaps
                .as_ref()
                .and_then(|k| k.matrices.get(&m.id))
                .cloned()
                .unwrap_or_default(),
        })
        .collect();
    Some(Rc::new(KeycapsView {
        board_id: Rc::from(active_board_id),
        board_settings,
        keys,
        matrices,
        assigned_count,
    }))
}

pub(crate) fn hardware_key_bindings<'a>(
    doc: &'a ProjectDoc,
    board_id: &str,
) -> Option<&'a BTreeMap<String, String>> {
    doc.hardware
        .as_ref()
        .and_then(|h| h.boards.iter().find(|b| b.board_id == board_id))
        .map(|b| &b.key_bindings)
}

fn key_binding(
    saved_bindings: Option<&BTreeMap<String, KeyBinding>>,
    hardware_bindings: Option<&BTreeMap<String, String>>,
    key_id: &str,
) -> String {
    if let Some(b) = saved_bindings.and_then(|bindings| bindings.get(key_id)) {
        return match b {
            KeyBinding::KeyPress { keycode } | KeyBinding::StickyKey { keycode } => {
                format!("&kp {keycode}")
            }
            KeyBinding::ModTap { tap, .. } | KeyBinding::LayerTap { tap, .. } => {
                format!("&kp {tap}")
            }
            KeyBinding::Transparent => "&trans".into(),
            _ => "&none".into(),
        };
    }
    hardware_bindings
        .and_then(|bindings| bindings.get(key_id))
        .cloned()
        .unwrap_or_else(|| "&none".into())
}

fn key_binding_label(b: &str) -> String {
    if b == "&none" || b == "&trans" {
        return String::new();
    }
    let Some(c) = b.strip_prefix("&kp ") else {
        return b.to_owned();
    };
    match c {
        "SPACE" => "Space",
        "ENTER" => "Enter",
        "ESC" => "Esc",
        "TAB" => "Tab",
        "BSPC" => "Backspace",
        "LSHFT" => "Shift",
        "LCTRL" => "Ctrl",
        "LALT" => "Alt",
        "LGUI" => "Super",
        "UP" => "Up",
        "DOWN" => "Down",
        "LEFT" => "Left",
        "RIGHT" => "Right",
        "MINUS" => "-",
        "EQUAL" => "=",
        "LBKT" => "[",
        "RBKT" => "]",
        "BSLH" => "\\",
        "SEMI" => ";",
        "SQT" => "'",
        "COMMA" => ",",
        "DOT" => ".",
        "FSLH" => "/",
        "GRAVE" => "`",
        _ if c.len() == 2 && c.starts_with('N') && c.as_bytes()[1].is_ascii_digit() => &c[1..],
        _ => c,
    }
    .to_owned()
}

#[component]
pub(crate) fn DesignBoardOutline(contours: Rc<[Contour]>) -> Element {
    rsx! {
        g { "aria-hidden": "true", "pointer-events": "none",
            for (i, c) in contours.iter().enumerate() {
                polygon {
                    key: "outline-{i}",
                    points: boardstudio_web_ui_shared::svg_points::polygon_points_display(&c.points),
                    class: if c.hole { "fill-canvas stroke-destructive stroke-[0.3]" } else { "fill-geometry-fill stroke-geometry-board stroke-[0.3]" },
                }
            }
        }
    }
}

#[component]
pub fn KeycapsCanvas(
    view: Rc<KeycapsView>,
    contours: Rc<[Contour]>,
    selected_ids: BTreeSet<String>,
    on_select_key: EventHandler<String>,
) -> Element {
    rsx! {
        g { "data-board-id": "{view.board_id}",
            DesignBoardOutline { contours }
            for (index, key) in view.keys.iter().enumerate() {
                KeycapsKeyTile {
                    key: "{key.id}",
                    key_item: KeycapsTileKey { view: view.clone(), index },
                    selected: selected_ids.contains(key.id.as_ref()),
                    on_select_key,
                }
            }
        }
    }
}

/// Memoized per-key tile mirroring `KeymapKeyTile`: pointer-identity on the
/// shared view (plus index) skips re-rendering every key when only the
/// selection set changes.
#[derive(Clone)]
struct KeycapsTileKey {
    view: Rc<KeycapsView>,
    index: usize,
}

impl PartialEq for KeycapsTileKey {
    fn eq(&self, other: &Self) -> bool {
        (Rc::ptr_eq(&self.view, &other.view) && self.index == other.index)
            || self.view.keys[self.index] == other.view.keys[other.index]
    }
}

#[component]
fn KeycapsKeyTile(
    key_item: KeycapsTileKey,
    selected: bool,
    on_select_key: EventHandler<String>,
) -> Element {
    let key = &key_item.view.keys[key_item.index];
    let id = key.id.clone();
    let (click_id, kb_id) = (id.clone(), id.clone());
    let fg = key.legend_color.clone();
    let pan_armed =
        try_use_context::<boardstudio_web_ui_shared::canvas_surface::CanvasGestureHost>()
            .map(|host| host.pan_armed);
    let font_size = (4.0_f64).min(13.0 / (key.legend.encode_utf16().count().max(1) as f64) * 1.3);
    rsx! {
        g {
            class: if selected { "cursor-pointer outline-none [&_rect]:stroke-primary [&_rect]:stroke-[0.8] [&_text]:pointer-events-none" } else { "cursor-pointer outline-none [&_rect]:stroke-border-strong [&_rect]:stroke-[0.2] hover:[&_rect]:stroke-primary hover:[&_rect]:stroke-[0.5] [&_text]:pointer-events-none" },
            transform: "translate({key.pose.at.x} {key.pose.at.y}) rotate({key.pose.rotation})",
            role: "button", tabindex: "0", "aria-pressed": selected, "aria-label": "Edit key {key.reference}",
            onclick: move |e| {
                e.stop_propagation();
                // A drag that ends over a tile pans; it never selects.
                if pan_armed.as_ref().is_some_and(|armed| armed()) { return; }
                on_select_key.call(click_id.to_string());
            },
            onkeydown: move |e: KeyboardEvent| {
                let k = e.data().key().to_string();
                if k == "Enter" || k == " " { e.prevent_default(); e.stop_propagation(); on_select_key.call(kb_id.to_string()); }
            },
            rect { x: "{-key.size.x / 2.0}", y: "{-key.size.y / 2.0}", width: "{key.size.x}", height: "{key.size.y}", rx: "1.3", fill: "{key.color}" }
            g { transform: "scale(1 -1)",
                text { text_anchor: "middle", dominant_baseline: "central", fill: "{fg}", font_size: "{font_size}", if key.legend.is_empty() { "—" } else { "{key.legend}" } }
                text { text_anchor: "middle", y: "6", font_size: "2.1", fill: "{fg}", "{key.reference}" }
            }
        }
    }
}

#[cfg(test)]
mod behavior_tests;
