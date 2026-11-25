use boardstudio_web_ui_model::Workspace;
use dioxus::prelude::{ReadableExt, Signal, WritableExt};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PanelSide {
    Objects,
    Inspector,
}

impl PanelSide {
    pub const fn storage_side(self) -> &'static str {
        match self {
            Self::Objects => "left",
            Self::Inspector => "right",
        }
    }

    const fn width_bounds(self) -> (f64, f64) {
        match self {
            Self::Objects => (200.0, 420.0),
            Self::Inspector => (280.0, 480.0),
        }
    }

    pub fn resize_width(self, requested: f64, available: f64) -> f64 {
        let (minimum, maximum) = self.width_bounds();
        let maximum = maximum.min(available.max(minimum));
        if requested.is_finite() {
            requested.clamp(minimum, maximum)
        } else {
            minimum
        }
    }

    pub fn minimum_width(self) -> f64 {
        self.width_bounds().0
    }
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
    let (minimum, maximum) = side.width_bounds();
    PanelSettings {
        mode: mode.and_then(PanelMode::parse).unwrap_or(PanelMode::Pinned),
        width: width
            .filter(|value| value.is_finite())
            .map(|value| value.clamp(minimum, maximum)),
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
    if compact {
        set_bool(compact_open, true);
        return;
    }
    let mut current = *settings.peek();
    if current.mode != PanelMode::Pinned {
        current.mode = PanelMode::Pinned;
        settings.set(current);
    }
}

pub(crate) fn set_bool(mut signal: Signal<bool>, value: bool) {
    if *signal.peek() != value {
        signal.set(value);
    }
}

#[cfg(test)]
mod tests {
    use super::{PanelMode, PanelSettings, PanelSide, decode_settings};

    #[test]
    fn invalid_mode_keeps_and_clamps_a_valid_left_width() {
        assert_eq!(
            decode_settings(PanelSide::Objects, Some("future-mode"), Some(500.0)),
            PanelSettings {
                mode: PanelMode::Pinned,
                width: Some(420.0),
            }
        );
    }

    #[test]
    fn valid_mode_survives_an_invalid_or_missing_right_width() {
        for (side, width) in [(PanelSide::Objects, 250.0), (PanelSide::Inspector, 340.0)] {
            assert_eq!(
                decode_settings(side, Some("autohide"), Some(width)),
                PanelSettings {
                    mode: PanelMode::Pinned,
                    width: Some(width),
                }
            );
        }
        assert_eq!(
            decode_settings(PanelSide::Inspector, Some("collapsed"), None),
            PanelSettings {
                mode: PanelMode::Collapsed,
                width: None,
            }
        );
        assert_eq!(
            decode_settings(PanelSide::Inspector, Some("autohide"), Some(f64::INFINITY)),
            PanelSettings {
                mode: PanelMode::Pinned,
                width: None,
            }
        );
    }

    #[test]
    fn finite_widths_clamp_at_each_sides_exact_limits() {
        assert_eq!(
            decode_settings(PanelSide::Objects, Some("pinned"), Some(0.0)).width,
            Some(200.0)
        );
        assert_eq!(
            decode_settings(PanelSide::Inspector, Some("pinned"), Some(600.0)).width,
            Some(480.0)
        );
    }

    #[test]
    fn malformed_or_absent_fields_default_independently() {
        assert_eq!(
            decode_settings(PanelSide::Objects, None, Some(350.0)),
            PanelSettings {
                mode: PanelMode::Pinned,
                width: Some(350.0),
            }
        );
        assert_eq!(
            decode_settings(PanelSide::Objects, Some("invalid"), None),
            PanelSettings::default_pinned()
        );
    }

    #[test]
    fn resize_width_respects_panel_and_available_workspace_bounds() {
        assert_eq!(PanelSide::Objects.resize_width(350.0, 520.0), 350.0);
        assert_eq!(PanelSide::Objects.resize_width(420.0, 360.0), 360.0);
        assert_eq!(PanelSide::Inspector.resize_width(100.0, 500.0), 280.0);
        assert_eq!(PanelSide::Inspector.resize_width(600.0, 700.0), 480.0);
    }
}

#[cfg(test)]
mod workspace_tests {
    use super::{PanelMode, PanelSettings, browse_parts_workspace};
    use boardstudio_web_ui_model::Workspace;
    use dioxus::prelude::*;
    use std::{cell::Cell, rc::Rc};

    #[derive(Clone)]
    struct BrowseOut {
        callback: Rc<Cell<Option<Callback<()>>>>,
        workspace: Rc<Cell<Option<Signal<Workspace>>>>,
        compact_open: Rc<Cell<Option<Signal<bool>>>>,
        settings: Rc<Cell<Option<Signal<PanelSettings>>>>,
        renders: Rc<Cell<usize>>,
    }

    impl PartialEq for BrowseOut {
        fn eq(&self, other: &Self) -> bool {
            Rc::ptr_eq(&self.renders, &other.renders)
        }
    }

    #[component]
    fn BrowseHost(compact: bool, collapsed: bool, out: BrowseOut) -> Element {
        let workspace = use_signal(|| Workspace::Layout);
        let compact_open = use_signal(|| false);
        let settings = use_signal(|| PanelSettings {
            mode: if collapsed {
                PanelMode::Collapsed
            } else {
                PanelMode::Pinned
            },
            width: None,
        });
        let callback = use_callback(move |_: ()| {
            browse_parts_workspace(workspace, compact_open, settings, compact);
        });
        out.callback.set(Some(callback));
        out.workspace.set(Some(workspace));
        out.compact_open.set(Some(compact_open));
        out.settings.set(Some(settings));
        let _ = workspace();
        out.renders.set(out.renders.get() + 1);
        rsx! {}
    }

    fn mount(compact: bool, collapsed: bool) -> (VirtualDom, BrowseOut) {
        let out = BrowseOut {
            callback: Rc::new(Cell::new(None)),
            workspace: Rc::new(Cell::new(None)),
            compact_open: Rc::new(Cell::new(None)),
            settings: Rc::new(Cell::new(None)),
            renders: Rc::new(Cell::new(0)),
        };
        let mut dom = VirtualDom::new_with_props(
            BrowseHost,
            BrowseHostProps {
                compact,
                collapsed,
                out: out.clone(),
            },
        );
        dom.rebuild_in_place();
        (dom, out)
    }

    #[test]
    fn browse_parts_callback_is_repeatable_across_renders_without_new_hooks() {
        let (mut dom, out) = mount(false, true);
        assert_eq!(out.renders.get(), 1);
        let invoke = || out.callback.get().unwrap().call(());

        // First invocation flips workspace + pins the browser panel.
        invoke();
        dom.render_immediate(&mut dioxus_core::NoOpMutations);
        assert_eq!(out.renders.get(), 2);
        assert_eq!(*out.workspace.get().unwrap().peek(), Workspace::Parts);
        assert_eq!(out.settings.get().unwrap().peek().mode, PanelMode::Pinned);

        // Repeated invocations across re-renders are no-ops: no panic, no extra
        // hooks appended, no further renders.
        for _ in 0..3 {
            invoke();
            dom.render_immediate(&mut dioxus_core::NoOpMutations);
        }
        assert_eq!(out.renders.get(), 2);
        assert_eq!(*out.workspace.get().unwrap().peek(), Workspace::Parts);
    }

    #[test]
    fn browse_parts_compact_mode_opens_compact_panel_without_touching_settings() {
        let (mut dom, out) = mount(true, true);
        out.callback.get().unwrap().call(());
        dom.render_immediate(&mut dioxus_core::NoOpMutations);
        assert_eq!(*out.workspace.get().unwrap().peek(), Workspace::Parts);
        assert!(*out.compact_open.get().unwrap().peek());
        assert_eq!(
            out.settings.get().unwrap().peek().mode,
            PanelMode::Collapsed
        );
    }
}
