//! Mounted production dock integration, without application/runtime fixtures.
#![allow(dead_code)]
use boardstudio_web_ui_model::{
    Workspace,
    state::{CompactPanelState, WorkspaceState},
};
use boardstudio_web_ui_shared::{
    panels::{self, InspectorPanel, ObjectsPanel, PanelSide},
    ui::{
        button::Button,
        popover::{Popover, PopoverContent, PopoverTrigger},
    },
};
use dioxus::prelude::*;

fn fixture() -> Element {
    let mut workspace = use_signal(|| Workspace::Layout);
    use_context_provider(|| WorkspaceState(workspace));
    let panels = CompactPanelState {
        active: use_signal(|| None::<PanelSide>),
    };
    use_context_provider(|| panels);
    let mut clicks = use_signal(|| 0);
    let mut draft = use_signal(String::new);
    rsx! {
        div { class: "flex flex-col w-full h-dvh min-h-0 overflow-hidden",
            header { style: "min-height:56px;display:flex;gap:4px;flex-wrap:wrap;flex-shrink:0",
                for name in Workspace::TABS {
                    Button { onclick: move |_| workspace.set(name), "{name}" }
                }
                Button { onclick: move |_| panels::select_panel(panels, None), "External close panels" }
            }
            section { class: "flex flex-1 flex-col min-h-0",
                div { class: "dock-desk relative flex flex-1 flex-row gap-2 p-2 min-h-0 overflow-hidden bg-background",
                    panels::DockLayout {
                        objects: Some(rsx! {
                    ObjectsPanel {
                        header_action: Some(rsx! { Button { "Add object" } }),
                        p { "Objects content" }
                    }
                        }),
                        inspector: Some(rsx! {
                    InspectorPanel {
                        LocalDraft {}
                        label { "Draft"
                            input { aria_label: "Dock draft", value: draft(), oninput: move |e| draft.set(e.value()) }
                        }
                        Popover { is_modal: false,
                            PopoverTrigger { "Open details" }
                            PopoverContent { aria_label: "Dock details", Button { "Details action" } }
                        }
                        for index in 0..40 { Button { "Inspector action {index}" } }
                    }
                        }),
                    section { class: "order-2 flex-1 min-w-0 min-h-0 overflow-hidden rounded-xl bg-card shadow-sm", role: "region", aria_label: "Canvas",
                        Button { onclick: move |_| clicks += 1, "Canvas action" }
                        output { role: "status", aria_label: "Canvas clicks", "{clicks}" }
                    }

                    }
                }
            }
        }
    }
}

#[component]
fn LocalDraft() -> Element {
    let mut draft = use_signal(String::new);
    rsx! { input { aria_label: "Local dock draft", value: draft(), oninput: move |e| draft.set(e.value()) } }
}

fn main() {
    // The fixture only launches in the browser; native builds keep a stub main.
    #[cfg(target_arch = "wasm32")]
    dioxus_web::launch::launch_virtual_dom(VirtualDom::new(fixture), dioxus_web::Config::new());
}
