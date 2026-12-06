//! Vendored from Lucide's `icons/*.svg` at commit
//! `20aef31db93fe4d9f398dbb15b120d99c48eef95` (ISC; see `web/assets/licenses/lucide-LICENSE.txt`).
//! Check, ChevronDown, and Loader are derived from Feather and retain its MIT notice there.

use crate::ui::class_merge::merge_classes;
use dioxus::prelude::*;

macro_rules! icon {
    ($name:ident, $($path:literal),+ $(,)?) => {
        #[component]
        pub fn $name(#[props(into, optional)] class: Option<String>) -> Element {
            let class = merge_classes!("size-4", class.as_deref().unwrap_or(""));
            rsx! {
                svg {
                    "data-slot": "icon",
                    class,
                    "aria-hidden": "true",
                    view_box: "0 0 24 24",
                    fill: "none",
                    stroke: "currentColor",
                    stroke_width: "var(--icon-stroke, 2)",
                    stroke_linecap: "round",
                    stroke_linejoin: "round",
                    $(path { d: $path })+
                }
            }
        }
    };
}

icon!(AlignBottom, "M3 20h18", "M7 6v10", "M12 9v7", "M17 6v10",);
icon!(AlignCenter, "M12 3v18", "M5 7h14", "M7 12h10", "M5 17h14",);
icon!(AlignLeft, "M4 3v18", "M8 7h10", "M8 12h7", "M8 17h10",);
icon!(AlignMiddle, "M3 12h18", "M7 5v14", "M12 7v10", "M17 5v14",);
icon!(AlignRight, "M20 3v18", "M6 7h10", "M9 12h7", "M6 17h10",);
icon!(AlignTop, "M3 4h18", "M7 8v10", "M12 8v7", "M17 8v10",);
icon!(ArrowLeft, "M19 12H5", "m12 19-7-7 7-7");
icon!(
    ArrowLeftRight,
    "m16 3 4 4-4 4",
    "M20 7H4",
    "m8 21-4-4 4-4",
    "M4 17h16",
);
icon!(Check, "M20 6 9 17l-5-5");
icon!(ChevronDown, "m6 9 6 6 6-6");
icon!(ChevronLeft, "m15 18-6-6 6-6");
icon!(ChevronRight, "m9 18 6-6-6-6");
icon!(ChevronUp, "m18 15-6-6-6 6");
icon!(ChevronsUpDown, "m7 15 5 5 5-5", "m7 9 5-5 5 5");
icon!(
    CircleDot,
    "M12 4a8 8 0 1 0 0 16 8 8 0 1 0 0-16Z",
    "M12 9a3 3 0 1 0 0 6 3 3 0 1 0 0-6Z",
);
icon!(
    Crosshair,
    "M12 5a7 7 0 1 0 0 14 7 7 0 1 0 0-14Z",
    "M12 2v3",
    "M12 19v3",
    "M2 12h3",
    "M19 12h3",
);
icon!(
    Download,
    "M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4",
    "M7 10l5 5 5-5",
    "M12 15V3",
);
icon!(
    Eye,
    "M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12Z",
    "M12 9a3 3 0 1 0 0 6 3 3 0 1 0 0-6Z",
);
icon!(
    EyeOff,
    "M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12Z",
    "M12 9a3 3 0 1 0 0 6 3 3 0 1 0 0-6Z",
    "m3 3 18 18",
);
icon!(
    Hand,
    "M18 11V6a2 2 0 0 0-4 0v5m0-1V4a2 2 0 0 0-4 0v7m0-5a2 2 0 0 0-4 0v8l-1.6-1.6a2 2 0 0 0-2.8 2.8L8 21h8a4 4 0 0 0 4-4v-6a2 2 0 0 0-4 0",
);
icon!(
    Layers,
    "m12 2 10 5-10 5L2 7l10-5Z",
    "m2 12 10 5 10-5",
    "m2 17 10 5 10-5",
);
icon!(
    Link,
    "M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71",
    "M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71",
);
icon!(
    Loader,
    "M12 2v4",
    "m16.2 7.8 2.9-2.9",
    "M18 12h4",
    "m16.2 16.2 2.9 2.9",
    "M12 18v4",
    "m4.9 19.1 2.9-2.9",
    "M2 12h4",
    "m4.9 4.9 2.9 2.9",
);
icon!(LoaderCircle, "M21 12a9 9 0 1 1-6.219-8.56");
icon!(
    Maximize,
    "M8 3H5a2 2 0 0 0-2 2v3m13-5h3a2 2 0 0 1 2 2v3M8 21H5a2 2 0 0 1-2-2v-3m13 5h3a2 2 0 0 0 2-2v-3",
);
icon!(Minus, "M5 12h14");
icon!(
    Pencil,
    "M12 20h9",
    "M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z",
);
icon!(Plus, "M12 5v14", "M5 12h14");
icon!(Redo2, "m15 14 5-5-5-5", "M20 9H9a5 5 0 0 0 0 10h3");
icon!(
    RefreshCw,
    "M3 12a9 9 0 0 1 15-6.7L21 8",
    "M21 3v5h-5",
    "M21 12a9 9 0 0 1-15 6.7L3 16",
    "M3 21v-5h5",
);
icon!(
    Search,
    "M11 4a7 7 0 1 0 0 14 7 7 0 1 0 0-14Z",
    "m20 20-3.5-3.5",
);
icon!(
    Settings,
    "M12 9a3 3 0 1 0 0 6 3 3 0 1 0 0-6Z",
    "M19.4 15a1.7 1.7 0 0 0 .3 1.9l.1.1-2.8 2.8-.1-.1a1.7 1.7 0 0 0-1.9-.3 1.7 1.7 0 0 0-1 1.5V21h-4v-.1A1.7 1.7 0 0 0 9 19.4a1.7 1.7 0 0 0-1.9.3l-.1.1-2.8-2.8.1-.1a1.7 1.7 0 0 0 .3-1.9 1.7 1.7 0 0 0-1.5-1H3v-4h.1A1.7 1.7 0 0 0 4.6 9a1.7 1.7 0 0 0-.3-1.9l-.1-.1 2.8-2.8.1.1A1.7 1.7 0 0 0 9 4.6a1.7 1.7 0 0 0 1-1.5V3h4v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.9-.3l.1-.1 2.8 2.8-.1.1a1.7 1.7 0 0 0-.3 1.9 1.7 1.7 0 0 0 1.5 1H21v4h-.1a1.7 1.7 0 0 0-1.5 1Z",
);
icon!(
    SlidersHorizontal,
    "M21 4h-7",
    "M10 4H3",
    "M21 12h-9",
    "M8 12H3",
    "M21 20h-5",
    "M12 20H3",
    "M14 2v4",
    "M8 10v4",
    "M16 18v4",
);
icon!(
    Trash2,
    "M3 6h18",
    "M8 6V4h8v2",
    "M6 6l1 14h10l1-14",
    "M10 11v6",
    "M14 11v6",
);
icon!(
    TriangleAlert,
    "M10.29 3.86 1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0Z",
    "M12 9v4",
    "M12 17h.01",
);
icon!(Undo2, "M9 14 4 9l5-5", "M4 9h11a5 5 0 0 1 0 10h-3");
icon!(X, "M18 6 6 18", "m6 6 12 12");
