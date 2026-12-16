//! Workspace-transition invalidation for the mounted Parts create action.

use boardstudio_web_ui_model::Workspace;
use dioxus::prelude::*;

#[component]
pub fn PartsViewGenerationOwner(
    workspace: Signal<Workspace>,
    view_generation: Signal<u64>,
) -> Element {
    use_effect(use_reactive((&workspace(),), move |_| {
        // The effect subscribes to workspace only. Reading the generation through `peek` avoids
        // subscribing to the signal that this workspace transition deliberately advances.
        let next_generation = (*view_generation.peek()).saturating_add(1);
        view_generation.set(next_generation);
    }));

    rsx! {}
}

#[cfg(test)]
mod tests {
    use super::PartsViewGenerationOwner;
    use boardstudio_web_ui_model::Workspace;
    use dioxus::prelude::*;
    use std::{cell::Cell, rc::Rc, time::Duration};

    type Probe = Rc<Cell<Option<(Signal<Workspace>, Signal<u64>)>>>;

    fn host() -> Element {
        let probe = use_context::<Probe>();
        let workspace = use_signal(|| Workspace::Parts);
        let generation = use_signal(|| 0_u64);
        probe.set(Some((workspace, generation)));
        rsx! {
            PartsViewGenerationOwner { workspace, view_generation: generation }
        }
    }

    async fn settle(dom: &mut VirtualDom) {
        for _ in 0..30 {
            if tokio::time::timeout(Duration::from_millis(10), dom.wait_for_work())
                .await
                .is_err()
            {
                break;
            }
            dom.render_immediate_to_vec();
        }
    }

    #[tokio::test]
    async fn mounted_workspace_generation_advances_once_without_self_subscribing() {
        let probe = Probe::default();
        let mut dom = VirtualDom::new(host);
        dom.provide_root_context(probe.clone());
        dom.rebuild_in_place();

        let (mut workspace, generation) = probe.get().unwrap();
        for (next, expected, message) in [
            (None, 1, "initial workspace owner is observed once"),
            (None, 1, "generation writes do not rerun the effect"),
            (
                Some(Workspace::Layout),
                2,
                "one workspace transition advances once",
            ),
            (None, 2, "settled workspace does not advance again"),
            (
                Some(Workspace::Parts),
                3,
                "returning to Parts is another transition",
            ),
            (None, 3, "settled return does not advance again"),
        ] {
            if let Some(next) = next {
                workspace.set(next);
            }
            settle(&mut dom).await;
            assert_eq!(*generation.peek(), expected, "{message}");
        }
    }
}
