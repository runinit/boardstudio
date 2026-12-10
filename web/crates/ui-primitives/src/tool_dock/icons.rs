//! SVG artwork from the OpenDesign BoardStudio workbench motion-options mockup.
use dioxus::prelude::*;

/// A glyph from the workbench dock and findings drawer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockIcon {
    ChevronRight,
    ArrowLeft,
    Plus,
    X,
    Check,
    Warning,
    Info,
    Grid,
    Row,
    Column,
    Key,
    Part,
    AlignLeft,
    AlignCenter,
    AlignRight,
    AlignTop,
    AlignMiddle,
    AlignBottom,
    Distribute,
    Stagger,
    Offset,
    Shift,
    Bend,
    Splay,
    Anchor,
    Origin,
    Cube,
    Layers,
    Eye,
    Trash,
    Link,
    Ruler,
    Target,
    Board,
    Keycap,
    Play,
    Refresh,
    Pan,
    Download,
    Crosshair,
    Explode,
    EyeOff,
    Mirror,
    Outline,
    Panel,
}

impl DockIcon {
    pub fn render(self) -> Element {
        let glyph = match self {
            Self::ChevronRight => rsx! {
                path { d: "m9 18 6-6-6-6" }
            },
            Self::ArrowLeft => rsx! {
                path { d: "m15 18-6-6 6-6" }
            },
            Self::Plus => rsx! {
                path { d: "M12 5v14M5 12h14" }
            },
            Self::X => rsx! {
                path { d: "M18 6 6 18M6 6l12 12" }
            },
            Self::Check => rsx! {
                path { d: "m5 12 4 4L19 6" }
            },
            Self::Warning => rsx! {
                path { d: "M12 9v4m0 4h.01M10.3 3.9 2.8 17a2 2 0 0 0 1.7 3h15a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0Z" }
            },
            Self::Info => rsx! {
                circle { cx: "12", cy: "12", r: "9" }
                path { d: "M12 11v5m0-8h.01" }
            },
            Self::Grid => rsx! {
                rect { x: "3", y: "3", width: "7", height: "7", rx: "1" }
                rect { x: "14", y: "3", width: "7", height: "7", rx: "1" }
                rect { x: "3", y: "14", width: "7", height: "7", rx: "1" }
                rect { x: "14", y: "14", width: "7", height: "7", rx: "1" }
            },
            Self::Row => rsx! {
                path { d: "M3 6h18M3 12h18M3 18h18" }
            },
            Self::Column => rsx! {
                path { d: "M6 3v18M12 3v18M18 3v18" }
            },
            Self::Key => rsx! {
                rect { x: "3", y: "6", width: "18", height: "12", rx: "2" }
                path { d: "M7 10h2m2 0h2m2 0h2" }
            },
            Self::Part => rsx! {
                rect { x: "5", y: "5", width: "14", height: "14", rx: "2" }
                circle { cx: "9", cy: "9", r: "1" }
                circle { cx: "15", cy: "15", r: "1" }
                path { d: "M9 15h6" }
            },
            Self::AlignLeft => rsx! {
                path { d: "M4 3v18M8 7h10M8 12h7M8 17h10" }
            },
            Self::AlignCenter => rsx! {
                path { d: "M12 3v18M5 7h14M7 12h10M5 17h14" }
            },
            Self::AlignRight => rsx! {
                path { d: "M20 3v18M6 7h10M9 12h7M6 17h10" }
            },
            Self::AlignTop => rsx! {
                path { d: "M3 4h18M7 8v10M12 8v7M17 8v10" }
            },
            Self::AlignMiddle => rsx! {
                path { d: "M3 12h18M7 5v14M12 7v10M17 5v14" }
            },
            Self::AlignBottom => rsx! {
                path { d: "M3 20h18M7 6v10M12 9v7M17 6v10" }
            },
            Self::Distribute => rsx! {
                path { d: "M4 4v16M20 4v16M10 7h4v10h-4z" }
            },
            Self::Stagger => rsx! {
                path { d: "M3 18h4V9h4v9h4V5h4v13h2" }
            },
            Self::Offset => rsx! {
                path { d: "M4 8h10m-4-4 4 4-4 4M10 16h10m-4-4 4 4-4 4" }
            },
            Self::Shift => rsx! {
                path { d: "M4 12h16m-4-4 4 4-4 4" }
            },
            Self::Bend => rsx! {
                path { d: "M4 18c4 0 4-12 8-12s4 12 8 12" }
            },
            Self::Splay => rsx! {
                path { d: "M5 9a7.5 7.5 0 1 1 0 6M5 4v5h5" }
            },
            Self::Anchor => rsx! {
                circle { cx: "12", cy: "12", r: "4" }
                path { d: "M12 2v6m0 8v6M2 12h6m8 0h6" }
            },
            Self::Origin => rsx! {
                circle { cx: "12", cy: "12", r: "7" }
                path { d: "M12 2v5m0 10v5M2 12h5m10 0h5" }
            },
            Self::Cube => rsx! {
                path { d: "m12 2 9 5v10l-9 5-9-5V7l9-5Z" }
                path { d: "m3 7 9 5 9-5M12 12v10" }
            },
            Self::Layers => rsx! {
                path { d: "m12 3 9 5-9 5-9-5 9-5Z" }
                path { d: "m3 13 9 5 9-5" }
            },
            Self::Eye => rsx! {
                path { d: "M2 12s3.5-6 10-6 10 6 10 6-3.5 6-10 6-10-6-10-6Z" }
                circle { cx: "12", cy: "12", r: "2.5" }
            },
            Self::Trash => rsx! {
                path { d: "M4 7h16m-10 0V4h4v3m-8 0 1 14h10l1-14" }
            },
            Self::Link => rsx! {
                path { d: "M10 13a5 5 0 0 0 7 .5l2-2a5 5 0 0 0-7-7l-1 1" }
                path { d: "M14 11a5 5 0 0 0-7-.5l-2 2a5 5 0 0 0 7 7l1-1" }
            },
            Self::Ruler => rsx! {
                path { d: "M3 15 15 3l6 6L9 21l-6-6Z" }
                path { d: "m7 11 2 2m2-6 2 2m2-6 2 2" }
            },
            Self::Target => rsx! {
                circle { cx: "12", cy: "12", r: "8" }
                circle { cx: "12", cy: "12", r: "3" }
                path { d: "M12 2v3m0 14v3M2 12h3m14 0h3" }
            },
            Self::Board => rsx! {
                rect { x: "3", y: "4", width: "18", height: "16", rx: "2" }
                path { d: "M8 8h2m4 0h2M8 12h2m4 0h2M8 16h2m4 0h2" }
            },
            Self::Keycap => rsx! {
                rect { x: "4", y: "6", width: "16", height: "13", rx: "3" }
                rect { x: "7", y: "9", width: "10", height: "7", rx: "2" }
            },
            Self::Play => rsx! {
                path { d: "m8 5 11 7-11 7V5Z" }
            },
            Self::Refresh => rsx! {
                path { d: "M20 11a8 8 0 1 0-2 6m2-6V5m0 6h-6" }
            },
            Self::Pan => rsx! {
                path { d: "M12 3v18M3 12h18M9 6l3-3 3 3M9 18l3 3 3-3M6 9l-3 3 3 3m12-6 3 3-3 3" }
            },
            Self::Download => rsx! {
                path { d: "M12 3v12m0 0 4-4m-4 4-4-4M4 17v3h16v-3" }
            },
            Self::Crosshair => rsx! {
                circle { cx: "12", cy: "12", r: "8" }
                path { d: "M12 1v6m0 10v6M1 12h6m10 0h6" }
            },
            Self::Explode => rsx! {
                path { d: "M12 20V9m0 0L5 3m7 6 7-6" }
            },
            Self::EyeOff => rsx! {
                path { d: "m3 3 18 18M10.6 6.1A11 11 0 0 1 12 6c6 0 10 6 10 6a18 18 0 0 1-3.4 3.5M6 7.7A18 18 0 0 0 2 12s4 6 10 6a11 11 0 0 0 4-.8" }
            },
            Self::Mirror => rsx! {
                path { d: "M12 3v18M8 7 4 12l4 5m8-10 4 5-4 5" }
            },
            Self::Outline => rsx! {
                rect { x: "3", y: "3", width: "18", height: "18", rx: "2" }
                path { d: "M3 8h18M8 3v18" }
            },
            Self::Panel => rsx! {
                rect { x: "3", y: "4", width: "18", height: "16", rx: "2" }
                path { d: "M15 4v16" }
            },
        };
        rsx! {
            svg {
                class: "dock-icon",
                view_box: "0 0 24 24",
                "aria-hidden": "true",
                {glyph}
            }
        }
    }
}
