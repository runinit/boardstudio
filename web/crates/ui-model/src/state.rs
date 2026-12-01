//! Workspace, view and layout state that the page shell provides as Dioxus context and
//! feature crates read.
use crate::Workspace;
use crate::case_generation_lifecycle::AutomaticCaseGeneration;
use crate::instance_selection;
use boardstudio_application::{Scope, SnapshotToken};
use boardstudio_web_runtime::operation_outcomes::OutcomeSlot;
use dioxus::prelude::*;
use std::{cell::RefCell, collections::BTreeSet, rc::Rc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutOwnerIdentity {
    pub scope: Option<Scope>,
    pub token: Option<SnapshotToken>,
    pub revision: Option<u64>,
    pub workspace: Workspace,
}

impl LayoutOwnerIdentity {
    pub fn scoped_owner(&self) -> Option<crate::owner::ScopedOwner> {
        Some(
            crate::owner::ScopedOwner::new(self.scope.clone()?, self.token?, self.revision?)
                .with_workspace(self.workspace),
        )
    }

    pub fn lineage_owner(&self) -> Option<crate::owner::ScopedOwner> {
        Some(crate::owner::ScopedOwner::lineage(self.scope.clone()?).with_workspace(self.workspace))
    }
}

/// Transient amber at-rest preview for one Inspector number field (ticket
/// 16): the part IDs a change to the hovered or focused field would move,
/// plus the canvas hint ("Moves N keys (n per half)"). It is view state
/// only; it never reaches the document, history, saves or the selection.
/// Distinct from the violet dashed Relations reference highlight and from
/// the whole-scene amber of an active transform drag.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldPreviewState {
    pub parts: Vec<String>,
    pub hint: String,
}

#[derive(Clone, Copy)]
pub struct FieldPreview(pub Signal<Option<FieldPreviewState>>);

impl FieldPreview {
    pub fn show(mut self, state: FieldPreviewState) {
        // A handler can fire after the Editor owning the signal has unmounted.
        if let Ok(mut preview) = self.0.try_write() {
            *preview = Some(state);
        }
    }

    /// Clears the preview only while it still belongs to `parts`, so leaving
    /// one field never clears the preview of another that has focus. A field
    /// that unmounts with its owner may find the signal gone, which is not
    /// an error.
    pub fn release(self, parts: &[String]) {
        let owned = self
            .0
            .try_peek()
            .is_ok_and(|current| current.as_ref().is_some_and(|state| state.parts == parts));
        if owned {
            self.clear();
        }
    }

    pub fn clear(self) {
        let lit = self.0.try_peek().is_ok_and(|current| current.is_some());
        if !lit {
            return;
        }
        let mut signal = self.0;
        if let Ok(mut current) = signal.try_write() {
            *current = None;
        }
    }
}

/// The accepted document and scene one field preview resolves against.
/// Provided per render by the Editor root; the hovered field computes its
/// own affected set from these instead of the Inspector plumbing carrying
/// the document to every number field.
#[derive(Clone)]
pub struct FieldPreviewSource {
    pub document: std::sync::Arc<boardstudio_model::model::ProjectDoc>,
    pub scene: std::sync::Arc<boardstudio_model::model::SceneDelta>,
}

/// Live `Rc<RefCell<_>>` context slot for [`FieldPreviewSource`] so long-lived
/// `try_use_context` consumers always read the latest document/scene.
#[derive(Clone)]
pub struct FieldPreviewSourceSlot(pub Rc<RefCell<Option<FieldPreviewSource>>>);

impl FieldPreviewSourceSlot {
    pub fn current(&self) -> Option<FieldPreviewSource> {
        self.0.borrow().clone()
    }
}

/// Render-updated context slot that notifies subscribers after commit without
/// writing any reactive signal during render.
pub struct ReactiveSlot<T: 'static> {
    value: Rc<RefCell<T>>,
    version: Signal<u64>,
}

impl<T: 'static> Clone for ReactiveSlot<T> {
    fn clone(&self) -> Self {
        Self {
            value: self.value.clone(),
            version: self.version,
        }
    }
}

impl<T: Clone + 'static> ReactiveSlot<T> {
    pub fn current(&self) -> T {
        let _ = self.version.read();
        self.value.borrow().clone()
    }
}

pub fn use_reactive_slot<T: Clone + 'static>(value: T) -> ReactiveSlot<T> {
    let cell = use_hook(|| Rc::new(RefCell::new(value.clone())));
    *cell.borrow_mut() = value;
    let render_seq = use_hook(|| Rc::new(std::cell::Cell::new(0_u64)));
    let seq = render_seq.get().wrapping_add(1);
    render_seq.set(seq);
    let mut version = use_signal(|| seq);
    use_effect(use_reactive((&seq,), move |(seq,)| {
        if *version.peek() != seq {
            version.set(seq);
        }
    }));
    ReactiveSlot {
        value: cell,
        version,
    }
}

/// Render-updated context slot that bumps its version only when `value`
/// changes according to [`PartialEq`], preventing unchanged parent renders
/// from cascading into subscribers.
pub fn use_reactive_slot_eq<T: Clone + PartialEq + 'static>(value: T) -> ReactiveSlot<T> {
    let cell = use_hook(|| Rc::new(RefCell::new(value.clone())));
    let render_seq = use_hook(|| Rc::new(std::cell::Cell::new(0_u64)));
    let changed = {
        let mut slot = cell.borrow_mut();
        if *slot != value {
            *slot = value;
            true
        } else {
            false
        }
    };
    let seq = if changed {
        let next = render_seq.get().wrapping_add(1);
        render_seq.set(next);
        next
    } else {
        render_seq.get()
    };
    let mut version = use_signal(|| seq);
    use_effect(use_reactive((&seq,), move |(seq,)| {
        if *version.peek() != seq {
            version.set(seq);
        }
    }));
    ReactiveSlot {
        value: cell,
        version,
    }
}

/// Transient Relations highlight: the part IDs a hovered or focused Relations reference marks
/// on the Layout canvas. It is view state only; it never reaches the document, history, saves
/// or the selection.
#[derive(Clone, Copy)]
pub struct RelationHighlight(pub Signal<Option<Vec<String>>>);

impl RelationHighlight {
    pub fn show(mut self, part_ids: &[String]) {
        // A handler can fire after the Editor owning the signal has unmounted.
        if let Ok(mut highlight) = self.0.try_write() {
            *highlight = Some(part_ids.to_vec());
        }
    }

    /// Clears the highlight only while it still belongs to `part_ids`, so leaving one reference
    /// never clears the highlight of another that has focus. A reference that unmounts with its
    /// owner may find the signal gone, which is not an error.
    pub fn release(self, part_ids: &[String]) {
        let owned = self
            .0
            .try_peek()
            .is_ok_and(|current| current.as_deref() == Some(part_ids));
        if owned {
            self.clear();
        }
    }

    pub fn clear(self) {
        let lit = self.0.try_peek().is_ok_and(|current| current.is_some());
        if !lit {
            return;
        }
        let mut signal = self.0;
        if let Ok(mut current) = signal.try_write() {
            *current = None;
        }
    }
}

#[derive(Clone, Copy)]
pub struct WorkspaceState(pub Signal<Workspace>);

/// The two semantic tabs sharing the single workspace right panel.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PanelSide {
    Objects,
    Inspector,
}

impl PanelSide {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Objects => "Objects",
            Self::Inspector => "Inspect",
        }
    }

    pub const fn tab_value(self) -> &'static str {
        match self {
            Self::Objects => "objects",
            Self::Inspector => "inspector",
        }
    }

    pub const fn storage_side(self) -> &'static str {
        match self {
            Self::Objects => "left",
            Self::Inspector => "right",
        }
    }
}

/// Single source of truth for the workspace right panel: the selected tab, or
/// `None` while collapsed. Replaces the former mutually-exclusive booleans, so
/// no reconciliation effect is needed to keep two signals in agreement.
#[derive(Clone, Copy)]
pub struct CompactPanelState {
    pub active: Signal<Option<PanelSide>>,
}

impl CompactPanelState {
    /// Select `side` (`None` collapses), notifying subscribers only on change.
    pub fn select(mut self, side: Option<PanelSide>) {
        if *self.active.peek() != side {
            self.active.set(side);
        }
    }

    /// The selected tab without subscribing.
    pub fn peek(self) -> Option<PanelSide> {
        *self.active.peek()
    }
}
/// The explicit UI preference is separate from Session's effective instance.
#[derive(Clone, Copy)]
pub struct InstanceSelection(pub Signal<Option<instance_selection::Preference>>);

/// Shared Case generation signals. The live-preview/automatic-generation
/// switch lives solely in `automatic.enabled` (the old duplicate
/// `live_preview` signal was merged into [`AutomaticCaseGeneration`]): the
/// toolbar toggle writes it, and the viewport and panel subscribe via
/// `automatic.read().enabled()`.
#[derive(Clone, Copy)]
pub struct CaseGenerationState {
    pub automatic: Signal<AutomaticCaseGeneration>,
}

impl InstanceSelection {
    pub fn is_current(self, model: &boardstudio_application::ReadModel) -> bool {
        instance_selection::is_current(model, self.0.read().as_ref())
    }

    pub fn reconcile(
        mut self,
        session_epoch: boardstudio_application::SessionEpoch,
        document_id: String,
        explicit_id: String,
    ) {
        self.0.set(Some(instance_selection::Preference {
            session_epoch,
            document_id,
            explicit_id,
        }));
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn use_test_case_generation_state() {
    let automatic = use_signal(AutomaticCaseGeneration::new);
    use_context_provider(|| CaseGenerationState { automatic });
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ProjectMenuPage {
    Project,
    Settings,
}

#[derive(Clone, Copy)]
pub struct ResolvedAppearance(pub Memo<&'static str>);

#[derive(Clone, Copy)]
pub struct LayerVisibility {
    pub hidden: Signal<BTreeSet<String>>,
    pub modules_hidden: Signal<BTreeSet<String>>,
    pub footprints: Signal<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LayoutSnapSettings {
    /// Zero disables the grid, positive values are fractions of pitch, negative values are mm.
    pub snap_fraction: f64,
    pub geometry_snap: bool,
    pub gap_snap: bool,
    /// Kept as an editable draft; blank or invalid input uses the current context's fallback.
    pub gap_override: String,
}

impl Default for LayoutSnapSettings {
    fn default() -> Self {
        Self {
            snap_fraction: 0.25,
            geometry_snap: true,
            gap_snap: true,
            gap_override: String::new(),
        }
    }
}

/// Retained cell coordinates let mode changes preserve the full matrix scope after Row/Column
/// contexts intentionally omit one coordinate. The root owns and clears this with its live owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeCellAnchor {
    pub matrix_id: String,
    pub row: u32,
    pub column: u32,
}

/// Appearance preference: "system", "light" or "dark" (`ResolvedAppearance` is light or dark).
#[derive(Clone, Copy)]
pub struct AppearanceState(pub Signal<&'static str>);
/// Theme preference: "original" or "shadcn".
#[derive(Clone, Copy)]
pub struct ThemeState(pub Signal<&'static str>);
#[derive(Clone, Copy)]
pub struct PreferenceStorageWarning(pub Signal<bool>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupGuideRequest {
    pub project_id: String,
    pub request_id: String,
    pub start_at_project: bool,
}

#[derive(Clone)]
pub struct PendingNewKeyboard {
    pub project_id: String,
    pub outcome: OutcomeSlot,
}

/// A catalogue choice the Parts browser hands to the Layout placement owner.
#[derive(Clone, Debug, PartialEq)]
pub enum ComponentPlacementAction {
    AddObject {
        definition_id: String,
        kind: boardstudio_model::model::PartKind,
    },
    AddMirrorOnlyObject {
        definition_id: String,
        kind: boardstudio_model::model::PartKind,
    },
    AddSourceObject {
        module_definition_id: String,
        definition: boardstudio_model::model::PartDefinition,
    },
    PartsInspector {
        definition_id: String,
        kind: boardstudio_model::model::PartKind,
    },
}

/// Shared project-lifetime 2D/3D assembly view mode read by Layout, Keymap,
/// Keycaps, PCB, and Parts without depending on Layout's workspace state.
#[derive(Clone, Copy)]
pub struct Assembly3dMode(pub Signal<bool>);

/// Shared project-lifetime selection kind read by Layout and PCB.
#[derive(Clone, Copy)]
pub struct ActiveSelectionKind(pub Signal<crate::tree::LayoutSelectionKind>);

/// Shared project-lifetime retained tree cell anchor slot.
#[derive(Clone)]
pub struct TreeCellAnchorSlot(
    pub std::rc::Rc<std::cell::RefCell<Option<crate::tree::OwnedTreeCellAnchor>>>,
);

/// Currently mounted 2D SVG canvas element (registered on canvas mount and
/// cleared on unmount) so finding navigation can measure the active canvas
/// directly without a centralized session owning the SVG ref.
#[derive(Clone)]
pub struct ActiveSvgSurface(
    pub std::rc::Rc<std::cell::RefCell<Option<boardstudio_web_host::dom::SvgElement>>>,
);

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use dioxus::core::VirtualDom;
    use std::cell::Cell;

    #[derive(Clone)]
    struct Ptr<T>(Rc<T>);

    impl<T> PartialEq for Ptr<T> {
        fn eq(&self, other: &Self) -> bool {
            Rc::ptr_eq(&self.0, &other.0)
        }
    }

    #[component]
    fn SlotConsumer(renders: Ptr<Cell<usize>>, seen: Ptr<Cell<u32>>) -> Element {
        let slot = use_context::<ReactiveSlot<u32>>();
        renders.0.set(renders.0.get() + 1);
        seen.0.set(slot.current());
        rsx! {}
    }

    #[component]
    fn SlotHost(
        value_cell: Ptr<Cell<Option<Signal<u32>>>>,
        tick_cell: Ptr<Cell<Option<Signal<u32>>>>,
        consumer_renders: Ptr<Cell<usize>>,
        consumer_seen: Ptr<Cell<u32>>,
    ) -> Element {
        let value = use_signal(|| 10_u32);
        let tick = use_signal(|| 0_u32);
        value_cell.0.set(Some(value));
        tick_cell.0.set(Some(tick));
        let _ = tick();
        let slot = use_reactive_slot_eq(value());
        use_context_provider(|| slot);
        rsx! {
            SlotConsumer {
                renders: consumer_renders,
                seen: consumer_seen,
            }
        }
    }

    #[test]
    fn reactive_slot_eq_skips_version_bump_when_value_is_unchanged() {
        let value_cell = Ptr(Rc::new(Cell::new(None)));
        let tick_cell = Ptr(Rc::new(Cell::new(None)));
        let consumer_renders = Ptr(Rc::new(Cell::new(0)));
        let consumer_seen = Ptr(Rc::new(Cell::new(0)));

        let mut dom = VirtualDom::new_with_props(
            SlotHost,
            SlotHostProps {
                value_cell: value_cell.clone(),
                tick_cell: tick_cell.clone(),
                consumer_renders: consumer_renders.clone(),
                consumer_seen: consumer_seen.clone(),
            },
        );
        dom.rebuild_to_vec();
        assert_eq!(consumer_renders.0.get(), 1);
        assert_eq!(consumer_seen.0.get(), 10);

        let mut value = value_cell.0.get().expect("host initialized value");
        let mut tick = tick_cell.0.get().expect("host initialized tick");

        // Flush any post-mount effects before asserting baseline.
        dom.render_immediate_to_vec();
        assert_eq!(consumer_renders.0.get(), 1);

        // Unrelated parent re-renders with an identical slot value must not bump version.
        tick.set(1);
        dom.render_immediate_to_vec();
        dom.render_immediate_to_vec();
        tick.set(2);
        dom.render_immediate_to_vec();
        dom.render_immediate_to_vec();
        assert_eq!(
            consumer_renders.0.get(),
            1,
            "unchanged slot values must not re-render ReactiveSlot subscribers"
        );

        // Changing the slot value bumps version in the post-commit effect and notifies the subscriber.
        value.set(42);
        dom.render_immediate_to_vec();
        dom.render_immediate_to_vec();
        assert_eq!(consumer_renders.0.get(), 2);
        assert_eq!(consumer_seen.0.get(), 42);

        // Another unchanged parent render stays quiet.
        tick.set(3);
        dom.render_immediate_to_vec();
        dom.render_immediate_to_vec();
        assert_eq!(consumer_renders.0.get(), 2);
    }
}
