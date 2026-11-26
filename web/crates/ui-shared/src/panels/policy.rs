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
    fn panel_settings_decode_independently_and_resizes_clamp_to_each_side() {
        use PanelMode::{Collapsed, Pinned};
        let settings = |mode, width| PanelSettings { mode, width };
        // (side, stored mode, stored width) -> decoded settings
        let cases = [
            (
                PanelSide::Objects,
                Some("future-mode"),
                Some(500.0),
                settings(Pinned, Some(420.0)),
            ),
            (
                PanelSide::Objects,
                Some("autohide"),
                Some(250.0),
                settings(Pinned, Some(250.0)),
            ),
            (
                PanelSide::Inspector,
                Some("autohide"),
                Some(340.0),
                settings(Pinned, Some(340.0)),
            ),
            (
                PanelSide::Inspector,
                Some("collapsed"),
                None,
                settings(Collapsed, None),
            ),
            (
                PanelSide::Inspector,
                Some("autohide"),
                Some(f64::INFINITY),
                settings(Pinned, None),
            ),
            (
                PanelSide::Objects,
                Some("pinned"),
                Some(0.0),
                settings(Pinned, Some(200.0)),
            ),
            (
                PanelSide::Inspector,
                Some("pinned"),
                Some(600.0),
                settings(Pinned, Some(480.0)),
            ),
            (
                PanelSide::Objects,
                None,
                Some(350.0),
                settings(Pinned, Some(350.0)),
            ),
            (
                PanelSide::Objects,
                Some("invalid"),
                None,
                PanelSettings::default_pinned(),
            ),
        ];
        for (side, mode, width, expected) in cases {
            assert_eq!(
                decode_settings(side, mode, width),
                expected,
                "{side:?} {mode:?} {width:?}"
            );
        }

        // Resizing respects both the panel's own and the available workspace bounds.
        assert_eq!(PanelSide::Objects.resize_width(350.0, 520.0), 350.0);
        assert_eq!(PanelSide::Objects.resize_width(420.0, 360.0), 360.0);
        assert_eq!(PanelSide::Inspector.resize_width(100.0, 500.0), 280.0);
        assert_eq!(PanelSide::Inspector.resize_width(600.0, 700.0), 480.0);
    }
}

#[cfg(test)]
mod behavior_tests;
