//! Projection of the focused Keycaps fit finding onto its accepted Layout scene.
use boardstudio_application::{Scope, SnapshotToken};
use boardstudio_model::model::FindingMarker;
use boardstudio_web_ui_model::Workspace;
use boardstudio_web_ui_shared::svg_points::polygon_points;
use dioxus::prelude::*;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FocusedFinding {
    pub scope: Scope,
    pub token: SnapshotToken,
    pub revision: u64,
    pub finding_id: String,
    pub navigation_id: u64,
}

pub fn next_navigation_id(current: Option<&FocusedFinding>) -> u64 {
    current.map_or(0, |focused| focused.navigation_id.wrapping_add(1))
}

pub fn use_retire_stale_finding(
    mut finding: Signal<Option<FocusedFinding>>,
    workspace: Workspace,
    scope: Option<Scope>,
    token: Option<SnapshotToken>,
    revision: Option<u64>,
    active_board_id: String,
) {
    use_effect(use_reactive(
        (&workspace, &scope, &token, &revision, &active_board_id),
        move |(workspace, scope, token, revision, active_board_id)| {
            // Only clear when a finding is actually present and stale; avoids
            // redundant `Signal::set(None)` writes on mount or unrelated edits.
            if finding.peek().as_ref().is_some_and(|f| {
                !is_current_finding(
                    f,
                    workspace,
                    scope.as_ref(),
                    token,
                    revision,
                    &active_board_id,
                )
            }) {
                finding.set(None);
            }
        },
    ));
}

#[component]
pub fn FocusedFindingMarker(
    workspace: Workspace,
    scope: Option<Scope>,
    token: Option<SnapshotToken>,
    revision: Option<u64>,
    active_board_id: String,
    finding: Option<FocusedFinding>,
    markers: Rc<[FindingMarker]>,
) -> Element {
    let marker = finding.as_ref().and_then(|f| {
        is_current_finding(
            f,
            workspace,
            scope.as_ref(),
            token,
            revision,
            &active_board_id,
        )
        .then(|| {
            markers
                .iter()
                .find(|m| m.finding_id == f.finding_id && m.board_id == f.scope.board_id)
        })
        .flatten()
    });
    if let Some(marker) = marker {
        rsx! {
            g { class: "wb-outline-finding is-focused", "data-finding-id": "{marker.finding_id}",
                for (i, c) in marker.contours.iter().enumerate() {
                    polygon { key: "focused-finding-contour-{i}", points: polygon_points(&c.points) }
                }
            }
        }
    } else {
        rsx! {}
    }
}

pub fn is_current_finding(
    finding: &FocusedFinding,
    workspace: Workspace,
    scope: Option<&Scope>,
    token: Option<SnapshotToken>,
    revision: Option<u64>,
    active_board_id: &str,
) -> bool {
    workspace == Workspace::Layout
        && scope == Some(&finding.scope)
        && token == Some(finding.token)
        && revision == Some(finding.revision)
        && active_board_id == finding.scope.board_id
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use boardstudio_application::SessionEpoch;

    #[test]
    fn current_finding_requires_matching_layout_owner_and_advances_id() {
        let scope = Scope {
            session_epoch: SessionEpoch(1),
            scope_epoch: 0,
            document_id: "doc".into(),
            board_id: "b1".into(),
            instance_id: None,
        };
        let f = FocusedFinding {
            scope: scope.clone(),
            token: SnapshotToken(3),
            revision: 5,
            finding_id: "f1".into(),
            navigation_id: next_navigation_id(None),
        };
        assert_eq!(f.navigation_id, 0);
        assert_eq!(next_navigation_id(Some(&f)), 1);
        assert!(is_current_finding(
            &f,
            Workspace::Layout,
            Some(&scope),
            Some(SnapshotToken(3)),
            Some(5),
            "b1"
        ));
        assert!(!is_current_finding(
            &f,
            Workspace::Keycaps,
            Some(&scope),
            Some(SnapshotToken(3)),
            Some(5),
            "b1"
        ));
        assert!(!is_current_finding(
            &f,
            Workspace::Layout,
            Some(&scope),
            Some(SnapshotToken(4)),
            Some(5),
            "b1"
        ));
    }

    #[test]
    fn retire_stale_finding_skips_redundant_none_writes_and_clears_stale() {
        use std::{
            cell::{Cell, RefCell},
            future::Future,
            task::{Context, Waker},
        };

        #[derive(Clone)]
        struct Probe {
            workspace: Rc<RefCell<Option<Signal<Workspace>>>>,
            finding: Rc<RefCell<Option<Signal<Option<FocusedFinding>>>>>,
            finding_renders: Rc<Cell<usize>>,
        }

        impl PartialEq for Probe {
            fn eq(&self, other: &Self) -> bool {
                Rc::ptr_eq(&self.finding_renders, &other.finding_renders)
            }
        }

        #[component]
        fn FindingReader(finding: Signal<Option<FocusedFinding>>, renders: Rc<Cell<usize>>) -> Element {
            let _ = finding.read();
            renders.set(renders.get() + 1);
            rsx! {}
        }

        #[component]
        fn Host(probe: Probe) -> Element {
            let workspace = use_signal(|| Workspace::Layout);
            let finding = use_signal(|| None::<FocusedFinding>);
            *probe.workspace.borrow_mut() = Some(workspace);
            *probe.finding.borrow_mut() = Some(finding);
            let scope = Scope {
                session_epoch: SessionEpoch(1),
                scope_epoch: 0,
                document_id: "doc".into(),
                board_id: "b1".into(),
                instance_id: None,
            };
            use_retire_stale_finding(
                finding,
                workspace(),
                Some(scope),
                Some(SnapshotToken(3)),
                Some(5),
                "b1".to_owned(),
            );
            rsx! { FindingReader { finding, renders: probe.finding_renders } }
        }

        fn settle(dom: &mut VirtualDom) {
            for _ in 0..8 {
                dom.render_immediate(&mut dioxus_core::NoOpMutations);
                let mut pending = std::pin::pin!(dom.wait_for_work());
                if pending
                    .as_mut()
                    .poll(&mut Context::from_waker(Waker::noop()))
                    .is_pending()
                {
                    break;
                }
            }
        }

        let probe = Probe {
            workspace: Rc::new(RefCell::new(None)),
            finding: Rc::new(RefCell::new(None)),
            finding_renders: Rc::new(Cell::new(0)),
        };
        let mut dom = VirtualDom::new_with_props(Host, HostProps { probe: probe.clone() });
        dom.rebuild_in_place();
        settle(&mut dom);
        assert_eq!(probe.finding_renders.get(), 1);

        let mut ws = probe.workspace.borrow().unwrap();
        let mut finding = probe.finding.borrow().unwrap();
        ws.set(Workspace::Keycaps);
        settle(&mut dom);
        assert_eq!(
            probe.finding_renders.get(),
            1,
            "switching workspace while finding is None must not write None again"
        );

        ws.set(Workspace::Layout);
        settle(&mut dom);
        let scope = Scope {
            session_epoch: SessionEpoch(1),
            scope_epoch: 0,
            document_id: "doc".into(),
            board_id: "b1".into(),
            instance_id: None,
        };
        finding.set(Some(FocusedFinding {
            scope,
            token: SnapshotToken(3),
            revision: 5,
            finding_id: "f1".into(),
            navigation_id: 0,
        }));
        settle(&mut dom);
        assert_eq!(probe.finding_renders.get(), 2);

        ws.set(Workspace::Keycaps);
        settle(&mut dom);
        assert!(finding.peek().is_none());
        assert_eq!(probe.finding_renders.get(), 3);
    }
}
