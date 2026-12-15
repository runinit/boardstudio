//! Render viewer-owned layer controls in the dock without moving DOM or owning visibility.
use dioxus::prelude::*;

#[derive(Clone, Copy)]
struct LayerDock {
    content: Signal<Option<(ScopeId, Element)>>,
    present: Signal<bool>,
}

impl LayerDock {
    fn set_present(mut self, is_present: bool) {
        if *self.present.peek() != is_present {
            self.present.set(is_present);
        }
    }
}

pub fn use_layer_dock_provider() {
    let content = use_signal(|| None);
    let present = use_signal(|| false);
    use_context_provider(|| LayerDock { content, present });
}

/// Standalone viewers retain their controls when there is no workbench outlet.
pub fn use_docked_layers(content: Element) -> Element {
    let dock = try_consume_context::<LayerDock>();
    let owner = dioxus::dioxus_core::current_scope_id();
    use_effect(use_reactive((&content,), move |(content,)| {
        if let Some(mut dock) = dock {
            dock.content.set(Some((owner, content)));
            dock.set_present(true);
        }
    }));
    use_drop(move || {
        if let Some(mut dock) = dock {
            let owned = dock
                .content
                .try_peek()
                .is_ok_and(|current| current.as_ref().is_some_and(|(scope, _)| *scope == owner));
            if owned {
                let _ = dock.content.try_write().map(|mut slot| *slot = None);
                if dock.present.try_peek().is_ok_and(|is_present| *is_present) {
                    let _ = dock.present.try_write().map(|mut present| *present = false);
                }
            }
        }
    });
    if dock.is_some() {
        rsx! {}
    } else {
        content
    }
}

#[must_use]
pub fn has_docked_layers() -> bool {
    // WorkspaceChrome skips this lookup when the settled 2D stage supplies its own layers.
    try_consume_context::<LayerDock>().is_some_and(|dock| *dock.present.read())
}

#[component]
pub fn LayerDockOutlet() -> Element {
    let dock = use_context::<LayerDock>();
    rsx! { div { class: "empty:hidden", {dock.content.read().as_ref().map(|(_, content)| content.clone())} } }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use dioxus::core::VirtualDom;
    use std::cell::Cell;
    use std::rc::Rc;

    #[derive(Clone)]
    struct Ptr<T>(Rc<T>);

    impl<T> PartialEq for Ptr<T> {
        fn eq(&self, other: &Self) -> bool {
            Rc::ptr_eq(&self.0, &other.0)
        }
    }

    #[component]
    fn PresenceObserver(renders: Ptr<Cell<usize>>, last_present: Ptr<Cell<bool>>) -> Element {
        renders.0.set(renders.0.get() + 1);
        last_present.0.set(has_docked_layers());
        rsx! {}
    }

    #[component]
    fn DockedViewer(label: Signal<String>) -> Element {
        let text = label();
        use_docked_layers(rsx! { span { "{text}" } })
    }

    #[component]
    fn Host(
        mounted_cell: Ptr<Cell<Option<Signal<bool>>>>,
        label_cell: Ptr<Cell<Option<Signal<String>>>>,
        observer_renders: Ptr<Cell<usize>>,
        last_present: Ptr<Cell<bool>>,
    ) -> Element {
        use_layer_dock_provider();
        let mounted = use_signal(|| false);
        let label = use_signal(|| "v1".to_owned());
        mounted_cell.0.set(Some(mounted));
        label_cell.0.set(Some(label));
        rsx! {
            PresenceObserver { renders: observer_renders, last_present }
            LayerDockOutlet {}
            if mounted() {
                DockedViewer { label }
            }
        }
    }

    #[test]
    fn layer_dock_presence_signal_only_notifies_on_none_some_transitions() {
        let mounted_cell = Ptr(Rc::new(Cell::new(None)));
        let label_cell = Ptr(Rc::new(Cell::new(None)));
        let observer_renders = Ptr(Rc::new(Cell::new(0)));
        let last_present = Ptr(Rc::new(Cell::new(false)));

        let mut dom = VirtualDom::new_with_props(
            Host,
            HostProps {
                mounted_cell: mounted_cell.clone(),
                label_cell: label_cell.clone(),
                observer_renders: observer_renders.clone(),
                last_present: last_present.clone(),
            },
        );
        dom.rebuild_to_vec();
        assert!(!last_present.0.get());
        assert_eq!(observer_renders.0.get(), 1);

        let mut mounted = mounted_cell.0.get().expect("host initialized mounted");
        let mut label = label_cell.0.get().expect("host initialized label");

        mounted.set(true);
        dom.render_immediate_to_vec();
        dom.render_immediate_to_vec();
        assert!(last_present.0.get());
        assert_eq!(
            observer_renders.0.get(),
            2,
            "None -> Some transition notifies presence observer once"
        );

        label.set("v2".to_owned());
        dom.render_immediate_to_vec();
        dom.render_immediate_to_vec();
        label.set("v3".to_owned());
        dom.render_immediate_to_vec();
        dom.render_immediate_to_vec();
        assert!(last_present.0.get());
        assert_eq!(
            observer_renders.0.get(),
            2,
            "updating docked content must not re-render has_docked_layers observers"
        );

        mounted.set(false);
        dom.render_immediate_to_vec();
        dom.render_immediate_to_vec();
        assert!(!last_present.0.get());
        assert_eq!(
            observer_renders.0.get(),
            3,
            "Some -> None transition notifies presence observer once"
        );
    }
}
