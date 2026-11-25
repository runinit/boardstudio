//! Fine-grained reactive `AppStore` bridging `Runtime::subscribe(DirtyNotifier)`
//! to targeted Dioxus `Signal` / `Memo` slices with O(1) pointer-equality short-circuiting.
use std::{ops::Deref, rc::Rc, sync::Arc};

/// `Arc<T>` wrapper whose `PartialEq` is O(1) `Arc::ptr_eq`, safe for Dioxus `Memo` and `Props`.
#[derive(Debug)]
pub struct PtrArc<T: ?Sized>(pub Arc<T>);

impl<T: ?Sized> Clone for PtrArc<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T: ?Sized> PartialEq for PtrArc<T> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<T: ?Sized> Eq for PtrArc<T> {}

impl<T: ?Sized> Deref for PtrArc<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> From<Arc<T>> for PtrArc<T> {
    fn from(value: Arc<T>) -> Self {
        Self(value)
    }
}

/// `Rc<T>` wrapper whose `PartialEq` is O(1) `Rc::ptr_eq`, safe for Dioxus `Memo` and `Props`.
#[derive(Debug)]
pub struct PtrRc<T: ?Sized>(pub Rc<T>);

impl<T: ?Sized> Clone for PtrRc<T> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<T: ?Sized> PartialEq for PtrRc<T> {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl<T: ?Sized> Eq for PtrRc<T> {}

impl<T: ?Sized> Deref for PtrRc<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> From<Rc<T>> for PtrRc<T> {
    fn from(value: Rc<T>) -> Self {
        Self(value)
    }
}

#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
mod reactive {
    use super::{PtrArc, PtrRc};
    use crate::{
        Workspace,
        state::{CompactPanelState, InstanceSelection, LayerVisibility},
    };
    use boardstudio_application::{
        AcceptedSnapshot, CameraState, DirtySlices, Durability, GenerationStatus, GestureView,
        Lifecycle, Scope, SelectionMode, SessionEpoch, SnapshotToken, interactions::SnapGuide,
    };
    use boardstudio_model::model::{ProjectDoc, SceneDelta};
    use boardstudio_web_runtime::runtime::Runtime;
    #[cfg(target_arch = "wasm32")]
    use boardstudio_web_runtime::{
        case_preview::NativePreviewSnapshot, layout_viewer_source::LayoutPreviewSnapshot,
        runtime::CadScene,
    };
    use dioxus::prelude::*;
    use dioxus::signals::{BorrowError, BorrowMutError};
    use std::{borrow::Cow, rc::Rc, sync::Arc};
    #[cfg(any(test, feature = "test-support"))]
    use std::{cell::Cell, collections::BTreeSet};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct SnapshotMeta {
        pub token: SnapshotToken,
        pub session_epoch: SessionEpoch,
        pub revision: u64,
    }

    impl SnapshotMeta {
        pub fn from_accepted(accepted: &AcceptedSnapshot) -> Self {
            Self {
                token: accepted.token,
                session_epoch: accepted.session_epoch,
                revision: accepted.document.revision,
            }
        }
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    pub struct SelectionSlice {
        pub part_ids: Rc<Vec<String>>,
        pub anchor_id: Option<String>,
        pub mode: SelectionMode,
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct StatusSlice {
        pub message: String,
        pub is_alert: bool,
        pub is_transient: bool,
        pub storage_readiness: Result<bool, String>,
        pub embed_used_models: bool,
    }

    impl Default for StatusSlice {
        fn default() -> Self {
            Self {
                message: String::new(),
                is_alert: false,
                is_transient: false,
                storage_readiness: Ok(true),
                embed_used_models: true,
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    #[derive(Clone, Default, PartialEq)]
    pub struct NativeCasePreviewSlice {
        pub snapshot: Option<PtrRc<NativePreviewSnapshot>>,
        pub pending: bool,
        pub error: Option<String>,
        pub key: Option<(Scope, SnapshotToken, u64)>,
    }

    #[cfg(target_arch = "wasm32")]
    #[derive(Clone, Default, PartialEq)]
    pub struct LayoutPreviewSlice {
        pub snapshot: Option<PtrRc<LayoutPreviewSnapshot>>,
        pub pending: bool,
        pub error: Option<String>,
        pub source_generation: Option<u64>,
    }

    #[derive(Clone, Copy)]
    pub struct PreviewSlices {
        #[cfg(target_arch = "wasm32")]
        pub cad_scene: Signal<Option<PtrRc<CadScene>>>,
        #[cfg(target_arch = "wasm32")]
        pub case_gesture_message: Signal<Option<String>>,
        #[cfg(target_arch = "wasm32")]
        pub native_case_preview: Signal<NativeCasePreviewSlice>,
        #[cfg(target_arch = "wasm32")]
        pub layout_preview: Signal<LayoutPreviewSlice>,
        /// Bumped on `DirtySlices::PREVIEWS` so model-delivery row readers re-query without
        /// coupling to non-preview document/selection/camera mutations.
        pub model_delivery_tick: Signal<u64>,
    }

    /// Shell-owned UI signals bundled into [`AppStore`].
    #[derive(Clone, Copy)]
    pub struct ShellSignals {
        pub workspace: Signal<Workspace>,
        pub return_workspace: Signal<Workspace>,
        pub panels: CompactPanelState,
        pub layers: LayerVisibility,
        pub instance_selection: InstanceSelection,
    }

    /// Fine-grained reactive store provided via Dioxus context at the workbench root.
    ///
    /// All fields are `Copy` handles (`Signal`, `Memo`, `CopyValue`), so closures and
    /// `use_callback` capture `AppStore` by value without `.clone()` ceremony.
    #[derive(Clone, Copy)]
    pub struct AppStore {
        runtime: CopyValue<Rc<Runtime>>,

        // --- Session ReadModel slices ---
        pub lifecycle: Signal<Lifecycle>,
        pub snapshot_meta: Signal<Option<SnapshotMeta>>,
        pub document: Signal<Option<PtrArc<ProjectDoc>>>,
        /// Derived memo replacing `resolved_doc_cache` (`Rc<RefCell>`).
        pub resolved_document: Memo<Option<PtrArc<ProjectDoc>>>,
        pub scene: Signal<Option<PtrArc<SceneDelta>>>,
        /// Live drag / edit preview scene; only 2D canvas & preview overlays subscribe.
        pub display_preview: Signal<Option<PtrArc<SceneDelta>>>,
        /// Boolean presence memos so chrome (badges, toolbars) re-renders only on
        /// `None <-> Some` transitions, never on repeated preview/gesture frames.
        pub is_previewing: Memo<bool>,
        pub has_gesture: Memo<bool>,
        pub snap_guide: Signal<Option<SnapGuide>>,
        pub scope: Signal<Option<Scope>>,
        pub selection: Signal<SelectionSlice>,
        pub camera: Signal<CameraState>,
        pub durability: Signal<Durability>,
        pub gesture: Signal<Option<GestureView>>,
        pub generation: Signal<GenerationStatus>,
        pub last_error: Signal<Option<String>>,

        // --- Runtime preview & status slices ---
        pub previews: PreviewSlices,
        pub status: Signal<StatusSlice>,
        /// Bumped strictly on `DirtySlices::NOTIFICATIONS`.
        pub notifications_tick: Signal<u64>,

        // --- Workbench UI shell slices ---
        pub workspace: Signal<Workspace>,
        pub return_workspace: Signal<Workspace>,
        pub panels: CompactPanelState,
        pub layers: LayerVisibility,
        pub instance_selection: InstanceSelection,
    }

    #[cfg(target_arch = "wasm32")]
    fn read_status(runtime: &Runtime) -> StatusSlice {
        StatusSlice {
            message: runtime.status(),
            is_alert: runtime.status_is_alert(),
            is_transient: runtime.status_is_transient(),
            storage_readiness: runtime.storage_readiness(),
            embed_used_models: runtime.embed_used_models(),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn read_status(_runtime: &Runtime) -> StatusSlice {
        StatusSlice::default()
    }

    #[cfg(target_arch = "wasm32")]
    fn read_native_case_preview(runtime: &Runtime) -> NativeCasePreviewSlice {
        NativeCasePreviewSlice {
            snapshot: runtime.native_case_preview().map(PtrRc),
            pending: runtime.native_case_preview_pending(),
            error: runtime.native_case_preview_error(),
            key: runtime.native_case_preview_key(),
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn read_layout_preview(runtime: &Runtime) -> LayoutPreviewSlice {
        LayoutPreviewSlice {
            snapshot: runtime.layout_preview().map(PtrRc),
            pending: runtime.layout_preview_pending(),
            error: runtime.layout_preview_error(),
            source_generation: runtime.layout_source_generation(),
        }
    }

    /// A dropped signal is silently skipped (its owner unmounted), but failing to
    /// lock a live signal (`AlreadyBorrowed` / `AlreadyBorrowedMut`) drops an update
    /// and is a bug, surfaced in debug builds without panicking release builds.
    fn debug_assert_dropped_read(error: &BorrowError) {
        debug_assert!(
            matches!(error, BorrowError::Dropped(_)),
            "AppStore lost an update to a contended live signal: {error}"
        );
    }

    fn debug_assert_dropped_write(error: &BorrowMutError) {
        debug_assert!(
            matches!(error, BorrowMutError::Dropped(_)),
            "AppStore lost an update to a contended live signal: {error}"
        );
    }

    fn set_if_changed<T: PartialEq + 'static>(mut sig: Signal<T>, next: T) {
        let changed = match sig.try_peek() {
            Ok(current) => *current != next,
            Err(error) => {
                debug_assert_dropped_read(&error);
                return;
            }
        };
        if changed {
            match sig.try_write() {
                Ok(mut current) => *current = next,
                Err(error) => debug_assert_dropped_write(&error),
            }
        }
    }

    fn set_arc_opt<T: ?Sized + 'static>(mut sig: Signal<Option<PtrArc<T>>>, next: Option<Arc<T>>) {
        let changed = match sig.try_peek() {
            Ok(current) => match (current.as_ref(), next.as_ref()) {
                (Some(a), Some(b)) => !Arc::ptr_eq(&a.0, b),
                (None, None) => false,
                _ => true,
            },
            Err(error) => {
                debug_assert_dropped_read(&error);
                return;
            }
        };
        if changed {
            match sig.try_write() {
                Ok(mut current) => *current = next.map(PtrArc),
                Err(error) => debug_assert_dropped_write(&error),
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn set_rc_opt<T: ?Sized + 'static>(mut sig: Signal<Option<PtrRc<T>>>, next: Option<Rc<T>>) {
        let changed = match sig.try_peek() {
            Ok(current) => match (current.as_ref(), next.as_ref()) {
                (Some(a), Some(b)) => !Rc::ptr_eq(&a.0, b),
                (None, None) => false,
                _ => true,
            },
            Err(error) => {
                debug_assert_dropped_read(&error);
                return;
            }
        };
        if changed {
            match sig.try_write() {
                Ok(mut current) => *current = next.map(PtrRc),
                Err(error) => debug_assert_dropped_write(&error),
            }
        }
    }

    fn bump_tick(mut sig: Signal<u64>) {
        match sig.try_write() {
            Ok(mut current) => *current = current.wrapping_add(1),
            Err(error) => debug_assert_dropped_write(&error),
        }
    }

    impl AppStore {
        /// Construct `AppStore` hooks initialized from `runtime`'s current state.
        /// Must be called unconditionally inside a Dioxus component/hook body.
        pub fn use_new(runtime: Rc<Runtime>, shell: ShellSignals) -> Self {
            let initial_scope = runtime.scope();
            let (
                initial_lifecycle,
                initial_meta,
                initial_doc,
                initial_scene,
                initial_preview,
                initial_snap_guide,
                initial_selection,
                initial_camera,
                initial_durability,
                initial_gesture,
                initial_generation,
                initial_error,
            ) = runtime.with_model(|m| {
                let meta = m.accepted.as_ref().map(SnapshotMeta::from_accepted);
                let doc = m.accepted.as_ref().map(|a| PtrArc(a.document.clone()));
                let scene = m.accepted.as_ref().map(|a| PtrArc(a.scene.clone()));
                let preview = m.display_preview.clone().map(PtrArc);
                let selection = SelectionSlice {
                    part_ids: Rc::new(m.selected_part_ids.clone()),
                    anchor_id: m.selection_anchor_id.clone(),
                    mode: m.selection_mode,
                };
                (
                    m.lifecycle.clone(),
                    meta,
                    doc,
                    scene,
                    preview,
                    m.snap_guide.clone(),
                    selection,
                    m.camera,
                    m.durability.clone(),
                    m.gesture.clone(),
                    m.generation.clone(),
                    m.last_error.clone(),
                )
            });

            let initial_status = read_status(&runtime);
            #[cfg(target_arch = "wasm32")]
            let (
                initial_cad_scene,
                initial_gesture_msg,
                initial_native_preview,
                initial_layout_preview,
            ) = (
                runtime.cad_scene().map(PtrRc),
                runtime.case_gesture_preview_message(),
                read_native_case_preview(&runtime),
                read_layout_preview(&runtime),
            );

            let runtime_val = use_hook(move || CopyValue::new(runtime));
            let lifecycle = use_signal(move || initial_lifecycle);
            let snapshot_meta = use_signal(move || initial_meta);
            let document = use_signal(move || initial_doc);
            let resolved_document = use_memo(move || {
                document.read().as_ref().map(
                    |raw| match boardstudio_application::resolved_document(&raw.0) {
                        Cow::Borrowed(_) => raw.clone(),
                        Cow::Owned(doc) => PtrArc(Arc::new(doc)),
                    },
                )
            });
            let scene = use_signal(move || initial_scene);
            let display_preview = use_signal(move || initial_preview);
            let is_previewing = use_memo(move || display_preview.read().is_some());
            let snap_guide = use_signal(move || initial_snap_guide);
            let scope = use_signal(move || initial_scope);
            let selection = use_signal(move || initial_selection);
            let camera = use_signal(move || initial_camera);
            let durability = use_signal(move || initial_durability);
            let gesture = use_signal(move || initial_gesture);
            let has_gesture = use_memo(move || gesture.read().is_some());
            let generation = use_signal(move || initial_generation);
            let last_error = use_signal(move || initial_error);

            let previews = PreviewSlices {
                #[cfg(target_arch = "wasm32")]
                cad_scene: use_signal(move || initial_cad_scene),
                #[cfg(target_arch = "wasm32")]
                case_gesture_message: use_signal(move || initial_gesture_msg),
                #[cfg(target_arch = "wasm32")]
                native_case_preview: use_signal(move || initial_native_preview),
                #[cfg(target_arch = "wasm32")]
                layout_preview: use_signal(move || initial_layout_preview),
                model_delivery_tick: use_signal(|| 0u64),
            };
            let status = use_signal(move || initial_status);
            let notifications_tick = use_signal(|| 0u64);

            Self {
                runtime: runtime_val,
                lifecycle,
                snapshot_meta,
                document,
                resolved_document,
                scene,
                display_preview,
                is_previewing,
                has_gesture,
                snap_guide,
                scope,
                selection,
                camera,
                durability,
                gesture,
                generation,
                last_error,
                previews,
                status,
                notifications_tick,
                workspace: shell.workspace,
                return_workspace: shell.return_workspace,
                panels: shell.panels,
                layers: shell.layers,
                instance_selection: shell.instance_selection,
            }
        }

        pub fn runtime(self) -> Rc<Runtime> {
            self.runtime.peek().clone()
        }

        /// Reconstruct an `AcceptedSnapshot` cheaply from `Arc` clones while subscribing
        /// to `snapshot_meta`, `document`, and `scene`.
        pub fn accepted_snapshot(self) -> Option<AcceptedSnapshot> {
            let meta = (self.snapshot_meta)()?;
            let document = self.document.read().as_ref()?.0.clone();
            let scene = self.scene.read().as_ref()?.0.clone();
            Some(AcceptedSnapshot {
                token: meta.token,
                session_epoch: meta.session_epoch,
                document,
                scene,
            })
        }

        /// Non-subscribing `AcceptedSnapshot` read for event handlers / callbacks.
        pub fn peek_accepted_snapshot(self) -> Option<AcceptedSnapshot> {
            let meta = (*self.snapshot_meta.peek())?;
            let document = self.document.peek().as_ref()?.0.clone();
            let scene = self.scene.peek().as_ref()?.0.clone();
            Some(AcceptedSnapshot {
                token: meta.token,
                session_epoch: meta.session_epoch,
                document,
                scene,
            })
        }

        /// Switch the active workspace. Transition side effects (`return_workspace`,
        /// panel defaults, PCB `cancel_scoped`, `CanvasEvent::WorkspaceChanged`) belong
        /// solely to the `WorkbenchApp` shell effect in `web/src/presentation.rs`, so
        /// this only flips the `workspace` signal when it actually changes.
        ///
        /// `_explicit_panel_reveal` is retained so existing callers compile unchanged;
        /// it no longer affects panel behavior.
        pub fn set_workspace(self, next: Workspace, _explicit_panel_reveal: bool) {
            set_if_changed(self.workspace, next);
        }

        pub fn toggle_export(self) {
            let current = self
                .workspace
                .try_peek()
                .map(|w| *w)
                .unwrap_or(Workspace::Layout);
            let next = if current == Workspace::Export {
                self.return_workspace
                    .try_peek()
                    .map(|w| *w)
                    .unwrap_or(Workspace::Layout)
            } else {
                Workspace::Export
            };
            self.set_workspace(next, false);
        }

        /// Push targeted slice updates from `Runtime` into `AppStore` signals.
        ///
        /// Safe inside `DirtyNotifier`: strictly uses `try_peek()` / `try_write()`, drops
        /// the `Session` borrow before mutating signals, and short-circuits unchanged slices.
        pub fn sync_from_runtime(self, dirty: DirtySlices) {
            if dirty.is_empty() {
                return;
            }
            let rt = self.runtime();

            // Snapshot dirty Session fields into stack locals first so `Session`'s RefCell
            // borrow is dropped before any `Signal::try_write()`.
            let need_doc = dirty.intersects(DirtySlices::DOCUMENT | DirtySlices::SCOPE);
            let need_scene =
                dirty.intersects(DirtySlices::SCENE | DirtySlices::DOCUMENT | DirtySlices::SCOPE);
            let need_selection = dirty.contains(DirtySlices::SELECTION);
            let need_camera = dirty.contains(DirtySlices::CAMERA);
            let need_scope = dirty.contains(DirtySlices::SCOPE);
            let need_durability = dirty.contains(DirtySlices::DURABILITY);
            let need_interaction = dirty.contains(DirtySlices::INTERACTION);

            let next_scope = need_scope.then(|| rt.scope());
            let session_updates = if need_doc
                || need_scene
                || need_selection
                || need_camera
                || need_durability
                || need_interaction
            {
                Some(rt.with_model(|m| {
                    let doc_bundle = need_doc.then(|| {
                        (
                            m.lifecycle.clone(),
                            m.last_error.clone(),
                            m.accepted.as_ref().map(SnapshotMeta::from_accepted),
                            m.accepted.as_ref().map(|a| a.document.clone()),
                        )
                    });
                    let scene_bundle = need_scene.then(|| {
                        (
                            m.accepted.as_ref().map(|a| a.scene.clone()),
                            m.display_preview.clone(),
                            m.snap_guide.clone(),
                        )
                    });
                    let selection = need_selection.then(|| SelectionSlice {
                        part_ids: Rc::new(m.selected_part_ids.clone()),
                        anchor_id: m.selection_anchor_id.clone(),
                        mode: m.selection_mode,
                    });
                    let camera = need_camera.then_some(m.camera);
                    let durability = need_durability.then(|| m.durability.clone());
                    let interaction =
                        need_interaction.then(|| (m.gesture.clone(), m.generation.clone()));
                    (
                        doc_bundle,
                        scene_bundle,
                        selection,
                        camera,
                        durability,
                        interaction,
                    )
                }))
            } else {
                None
            };

            if let Some(scope) = next_scope {
                set_if_changed(self.scope, scope);
            }
            if let Some((doc_bundle, scene_bundle, selection, camera, durability, interaction)) =
                session_updates
            {
                if let Some((lifecycle, last_error, meta, doc)) = doc_bundle {
                    set_if_changed(self.lifecycle, lifecycle);
                    set_if_changed(self.last_error, last_error);
                    set_if_changed(self.snapshot_meta, meta);
                    set_arc_opt(self.document, doc);
                }
                if let Some((scene, display_preview, snap_guide)) = scene_bundle {
                    set_arc_opt(self.scene, scene);
                    set_arc_opt(self.display_preview, display_preview);
                    set_if_changed(self.snap_guide, snap_guide);
                }
                if let Some(selection) = selection {
                    set_if_changed(self.selection, selection);
                }
                if let Some(camera) = camera {
                    set_if_changed(self.camera, camera);
                }
                if let Some(durability) = durability {
                    set_if_changed(self.durability, durability);
                }
                if let Some((gesture, generation)) = interaction {
                    set_if_changed(self.gesture, gesture);
                    set_if_changed(self.generation, generation);
                }
            }

            if dirty.contains(DirtySlices::PREVIEWS) {
                #[cfg(target_arch = "wasm32")]
                {
                    set_rc_opt(self.previews.cad_scene, rt.cad_scene());
                    set_if_changed(
                        self.previews.case_gesture_message,
                        rt.case_gesture_preview_message(),
                    );
                    set_if_changed(
                        self.previews.native_case_preview,
                        read_native_case_preview(&rt),
                    );
                    set_if_changed(self.previews.layout_preview, read_layout_preview(&rt));
                }
                bump_tick(self.previews.model_delivery_tick);
            }

            if dirty.contains(DirtySlices::STATUS) {
                set_if_changed(self.status, read_status(&rt));
            }

            if dirty.contains(DirtySlices::NOTIFICATIONS) {
                bump_tick(self.notifications_tick);
            }
        }
    }

    pub fn use_app_store() -> AppStore {
        use_context::<AppStore>()
    }

    pub fn try_use_app_store() -> Option<AppStore> {
        try_use_context::<AppStore>()
    }

    /// Minimal provider for native/browser unit tests: creates default UI signals,
    /// wires `Runtime::subscribe` → `AppStore::sync_from_runtime`, provides `AppStore`
    /// in context, and unsubscribes on drop. Never compiled into production `wasm32`
    /// builds; out-of-crate tests enable it via the `test-support` feature.
    #[cfg(any(test, feature = "test-support"))]
    pub fn use_app_store_test_provider(runtime: Rc<Runtime>) -> AppStore {
        let workspace = use_signal(|| Workspace::Layout);
        let return_workspace = use_signal(|| Workspace::Layout);
        let panels = CompactPanelState {
            objects_open: use_signal(|| true),
            inspector_open: use_signal(|| true),
        };
        let layers = LayerVisibility {
            hidden: use_signal(BTreeSet::new),
            modules_hidden: use_signal(BTreeSet::new),
            footprints: use_signal(|| false),
        };
        let instance_selection = InstanceSelection(use_signal(|| None));
        let store = AppStore::use_new(
            runtime.clone(),
            ShellSignals {
                workspace,
                return_workspace,
                panels,
                layers,
                instance_selection,
            },
        );
        use_context_provider(|| store);
        let active = use_hook(|| Rc::new(Cell::new(true)));
        use_hook({
            let rt = runtime.clone();
            let active = active.clone();
            move || {
                rt.subscribe(Rc::new(move |dirty: DirtySlices| {
                    if active.get() {
                        store.sync_from_runtime(dirty);
                    }
                }));
            }
        });
        use_drop(move || {
            active.set(false);
            runtime.unsubscribe();
        });
        store
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    mod tests {
        use super::*;
        use boardstudio_application::EditResolver;
        use boardstudio_model::model::{Board, Part, Pose2, Side, Vec2};
        use std::cell::Cell;

        fn test_doc() -> ProjectDoc {
            let mut doc = ProjectDoc::empty("proj-1", "Test Keyboard");
            doc.boards.push(Board {
                id: "board-1".into(),
                name: "Main".into(),
                outline_ids: vec![],
                part_ids: vec!["p1".into()],
                net_ids: vec![],
                thickness: 1.6,
                traces: vec![],
                vias: vec![],
            });
            doc.parts.push(Part {
                id: "p1".into(),
                definition_id: "switch:mx".into(),
                reference: "SW1".into(),
                pose: Pose2 {
                    at: Vec2 { x: 0.0, y: 0.0 },
                    rotation: 0.0,
                },
                side: Side::Front,
                keycap: None,
                outline: None,
                anchor: None,
                locked: None,
                properties: None,
                generator_parameters: None,
            });
            doc
        }

        #[derive(Clone, Default)]
        struct RenderCounts {
            doc: Rc<Cell<usize>>,
            resolved: Rc<Cell<usize>>,
            camera: Rc<Cell<usize>>,
            selection: Rc<Cell<usize>>,
            durability: Rc<Cell<usize>>,
        }

        impl PartialEq for RenderCounts {
            fn eq(&self, other: &Self) -> bool {
                Rc::ptr_eq(&self.doc, &other.doc)
            }
        }

        #[component]
        fn DocReader(counts: RenderCounts) -> Element {
            let store = use_app_store();
            let _ = store.document.read();
            counts.doc.set(counts.doc.get() + 1);
            rsx! {}
        }

        #[component]
        fn ResolvedDocReader(counts: RenderCounts) -> Element {
            let store = use_app_store();
            let _ = store.resolved_document.read();
            counts.resolved.set(counts.resolved.get() + 1);
            rsx! {}
        }

        #[component]
        fn CameraReader(counts: RenderCounts) -> Element {
            let store = use_app_store();
            let _ = store.camera.read();
            counts.camera.set(counts.camera.get() + 1);
            rsx! {}
        }

        #[component]
        fn SelectionReader(counts: RenderCounts) -> Element {
            let store = use_app_store();
            let _ = store.selection.read();
            counts.selection.set(counts.selection.get() + 1);
            rsx! {}
        }

        #[component]
        fn DurabilityReader(counts: RenderCounts) -> Element {
            let store = use_app_store();
            let _ = store.durability.read();
            counts.durability.set(counts.durability.get() + 1);
            rsx! {}
        }

        #[component]
        fn TestHost(runtime: PtrRc<Runtime>, counts: RenderCounts) -> Element {
            let _store = use_app_store_test_provider(runtime.0);
            rsx! {
                DocReader { counts: counts.clone() }
                ResolvedDocReader { counts: counts.clone() }
                CameraReader { counts: counts.clone() }
                SelectionReader { counts: counts.clone() }
                DurabilityReader { counts }
            }
        }

        #[test]
        fn slice_isolation_camera_selection_durability_do_not_rerender_document_readers() {
            let rt = Runtime::new();
            let _ = rt.open_project(test_doc());
            let counts = RenderCounts::default();

            let mut dom = VirtualDom::new_with_props(
                TestHost,
                TestHostProps {
                    runtime: PtrRc(rt.clone()),
                    counts: counts.clone(),
                },
            );
            dom.rebuild_in_place();
            assert_eq!(
                (
                    counts.doc.get(),
                    counts.resolved.get(),
                    counts.camera.get(),
                    counts.selection.get(),
                    counts.durability.get(),
                ),
                (1, 1, 1, 1, 1)
            );

            // 1. Camera mutation: ONLY CameraReader re-renders.
            rt.set_camera(Vec2 { x: 10.0, y: 20.0 }, 2.0).unwrap();
            dom.render_immediate(&mut dioxus_core::NoOpMutations);
            assert_eq!(counts.camera.get(), 2);
            assert_eq!(counts.doc.get(), 1);
            assert_eq!(counts.resolved.get(), 1);
            assert_eq!(counts.selection.get(), 1);
            assert_eq!(counts.durability.get(), 1);

            // 2. Identical camera mutation: NO-OP (0 re-renders).
            rt.set_camera(Vec2 { x: 10.0, y: 20.0 }, 2.0).unwrap();
            dom.render_immediate(&mut dioxus_core::NoOpMutations);
            assert_eq!(counts.camera.get(), 2);

            // 3. Selection mutation: ONLY SelectionReader re-renders.
            rt.select_parts(vec!["p1".into()], vec![], SelectionMode::Replace)
                .unwrap();
            dom.render_immediate(&mut dioxus_core::NoOpMutations);
            assert_eq!(counts.selection.get(), 2);
            assert_eq!(counts.doc.get(), 1);
            assert_eq!(counts.resolved.get(), 1);
            assert_eq!(counts.camera.get(), 2);
            assert_eq!(counts.durability.get(), 1);

            // 4. Held save + edit + release: document changes once; release ONLY updates durability!
            rt.hold_next_save();
            rt.commit(
                "rename",
                EditResolver::rename_project("rename", "Renamed".into()),
            )
            .unwrap();
            dom.render_immediate(&mut dioxus_core::NoOpMutations);
            assert_eq!(counts.doc.get(), 2);
            assert_eq!(counts.resolved.get(), 2);
            assert_eq!(counts.durability.get(), 2);
            assert_eq!(counts.camera.get(), 2);
            assert_eq!(counts.selection.get(), 2);

            rt.release_save();
            dom.render_immediate(&mut dioxus_core::NoOpMutations);
            assert_eq!(counts.durability.get(), 3);
            assert_eq!(
                counts.doc.get(),
                2,
                "save completion must not re-render document readers"
            );
            assert_eq!(counts.resolved.get(), 2);
        }

        #[test]
        fn reentrant_subscriber_update_does_not_panic_or_lose_selection() {
            let rt = Runtime::new();
            let _ = rt.open_project(test_doc());
            let selected_seen = Rc::new(Cell::new(0usize));

            #[derive(Clone)]
            struct ReentrantProps {
                runtime: Rc<Runtime>,
                selected_seen: Rc<Cell<usize>>,
            }
            impl PartialEq for ReentrantProps {
                fn eq(&self, other: &Self) -> bool {
                    Rc::ptr_eq(&self.selected_seen, &other.selected_seen)
                }
            }

            fn reentrant_host(props: ReentrantProps) -> Element {
                let workspace = use_signal(|| Workspace::Layout);
                let return_workspace = use_signal(|| Workspace::Layout);
                let panels = CompactPanelState {
                    objects_open: use_signal(|| true),
                    inspector_open: use_signal(|| true),
                };
                let layers = LayerVisibility {
                    hidden: use_signal(BTreeSet::new),
                    modules_hidden: use_signal(BTreeSet::new),
                    footprints: use_signal(|| false),
                };
                let store = AppStore::use_new(
                    props.runtime.clone(),
                    ShellSignals {
                        workspace,
                        return_workspace,
                        panels,
                        layers,
                        instance_selection: InstanceSelection(use_signal(|| None)),
                    },
                );
                let reentering = use_hook(|| Rc::new(Cell::new(false)));
                use_hook({
                    let rt = props.runtime.clone();
                    let reentering = reentering.clone();
                    move || {
                        let weak = Rc::downgrade(&rt);
                        rt.subscribe(Rc::new(move |dirty: DirtySlices| {
                            store.sync_from_runtime(dirty);
                            if dirty.contains(DirtySlices::DOCUMENT) && !reentering.replace(true) {
                                if let Some(rt) = weak.upgrade() {
                                    let _ = rt.select_parts(
                                        vec!["p1".into()],
                                        vec![],
                                        SelectionMode::Replace,
                                    );
                                }
                                reentering.set(false);
                            }
                        }));
                    }
                });
                props
                    .selected_seen
                    .set(store.selection.read().part_ids.len());
                rsx! {}
            }

            let mut dom = VirtualDom::new_with_props(
                reentrant_host,
                ReentrantProps {
                    runtime: rt.clone(),
                    selected_seen: selected_seen.clone(),
                },
            );
            dom.rebuild_in_place();
            assert_eq!(selected_seen.get(), 0);

            rt.commit(
                "rename",
                EditResolver::rename_project("rename", "Next".into()),
            )
            .unwrap();
            dom.render_immediate(&mut dioxus_core::NoOpMutations);
            assert_eq!(selected_seen.get(), 1);
            rt.unsubscribe();
        }

        #[test]
        fn all_session_commands_preserve_slice_isolation_without_borrow_mut_panic() {
            let mut doc = test_doc();
            doc.boards.push(Board {
                id: "board-2".into(),
                name: "Right".into(),
                outline_ids: vec![],
                part_ids: vec![],
                net_ids: vec![],
                thickness: 1.6,
                traces: vec![],
                vias: vec![],
            });
            let rt = Runtime::new();
            let _ = rt.open_project(doc);
            let counts = RenderCounts::default();
            let scope_renders = Rc::new(Cell::new(0usize));
            let lifecycle_renders = Rc::new(Cell::new(0usize));

            #[derive(Clone)]
            struct FullProps {
                runtime: PtrRc<Runtime>,
                counts: RenderCounts,
                scope_renders: Rc<Cell<usize>>,
                lifecycle_renders: Rc<Cell<usize>>,
            }
            impl PartialEq for FullProps {
                fn eq(&self, other: &Self) -> bool {
                    Rc::ptr_eq(&self.scope_renders, &other.scope_renders)
                }
            }

            #[component]
            fn ScopeReader(renders: Rc<Cell<usize>>) -> Element {
                let store = use_app_store();
                let _ = store.scope.read();
                renders.set(renders.get() + 1);
                rsx! {}
            }

            #[component]
            fn LifecycleReader(renders: Rc<Cell<usize>>) -> Element {
                let store = use_app_store();
                let _ = store.lifecycle.read();
                renders.set(renders.get() + 1);
                rsx! {}
            }

            fn full_host(props: FullProps) -> Element {
                let _store = use_app_store_test_provider(props.runtime.0);
                rsx! {
                    DocReader { counts: props.counts.clone() }
                    ResolvedDocReader { counts: props.counts.clone() }
                    CameraReader { counts: props.counts.clone() }
                    SelectionReader { counts: props.counts.clone() }
                    DurabilityReader { counts: props.counts }
                    ScopeReader { renders: props.scope_renders }
                    LifecycleReader { renders: props.lifecycle_renders }
                }
            }

            let mut dom = VirtualDom::new_with_props(
                full_host,
                FullProps {
                    runtime: PtrRc(rt.clone()),
                    counts: counts.clone(),
                    scope_renders: scope_renders.clone(),
                    lifecycle_renders: lifecycle_renders.clone(),
                },
            );
            dom.rebuild_in_place();

            // 1. Rename commit
            rt.commit(
                "rename",
                EditResolver::rename_project("rename", "V2".into()),
            )
            .unwrap();
            dom.render_immediate(&mut dioxus_core::NoOpMutations);
            assert_eq!(counts.doc.get(), 2);
            assert_eq!(counts.camera.get(), 1);
            assert_eq!(scope_renders.get(), 1);

            // 2. Selection
            rt.select_parts(vec!["p1".into()], vec![], SelectionMode::Replace)
                .unwrap();
            dom.render_immediate(&mut dioxus_core::NoOpMutations);
            assert_eq!(counts.selection.get(), 2);
            assert_eq!(counts.doc.get(), 2);

            // 3. Camera
            rt.set_camera(Vec2 { x: 5.0, y: -3.0 }, 1.5).unwrap();
            dom.render_immediate(&mut dioxus_core::NoOpMutations);
            assert_eq!(counts.camera.get(), 2);
            assert_eq!(counts.doc.get(), 2);
            assert_eq!(counts.selection.get(), 2);

            // 4. Undo & Redo
            let _ = rt.undo();
            dom.render_immediate(&mut dioxus_core::NoOpMutations);
            assert_eq!(counts.doc.get(), 3);
            let _ = rt.redo();
            dom.render_immediate(&mut dioxus_core::NoOpMutations);
            assert_eq!(counts.doc.get(), 4);

            // 5. Navigate board (scope change + scope_epoch bump)
            let before_epoch = rt.scope_epoch();
            rt.navigate("board-2".into(), None).unwrap();
            dom.render_immediate(&mut dioxus_core::NoOpMutations);
            assert!(rt.scope_epoch() > before_epoch);
            assert_eq!(scope_renders.get(), 2);

            // 6. Close project
            rt.close();
            dom.render_immediate(&mut dioxus_core::NoOpMutations);
            assert_eq!(rt.model().lifecycle, Lifecycle::Closed);
            assert!(lifecycle_renders.get() >= 2);
            rt.unsubscribe();
        }

        #[derive(Clone, Default)]
        struct MemoCounts {
            preview: Rc<Cell<usize>>,
            gesture: Rc<Cell<usize>>,
        }

        impl PartialEq for MemoCounts {
            fn eq(&self, other: &Self) -> bool {
                Rc::ptr_eq(&self.preview, &other.preview)
            }
        }

        #[derive(Clone, Default)]
        struct MemoOut {
            store: Rc<Cell<Option<AppStore>>>,
        }

        impl PartialEq for MemoOut {
            fn eq(&self, other: &Self) -> bool {
                Rc::ptr_eq(&self.store, &other.store)
            }
        }

        #[component]
        fn PreviewReader(counts: MemoCounts) -> Element {
            let store = use_app_store();
            let _ = store.is_previewing.read();
            counts.preview.set(counts.preview.get() + 1);
            rsx! {}
        }

        #[component]
        fn GestureReader(counts: MemoCounts) -> Element {
            let store = use_app_store();
            let _ = store.has_gesture.read();
            counts.gesture.set(counts.gesture.get() + 1);
            rsx! {}
        }

        #[component]
        fn MemoHost(runtime: PtrRc<Runtime>, counts: MemoCounts, out: MemoOut) -> Element {
            let store = use_app_store_test_provider(runtime.0);
            out.store.set(Some(store));
            rsx! {
                PreviewReader { counts: counts.clone() }
                GestureReader { counts }
            }
        }

        #[test]
        fn preview_and_gesture_presence_memos_dedupe_repeated_frames() {
            let rt = Runtime::new();
            let _ = rt.open_project(test_doc());
            let counts = MemoCounts::default();
            let out = MemoOut::default();

            let mut dom = VirtualDom::new_with_props(
                MemoHost,
                MemoHostProps {
                    runtime: PtrRc(rt.clone()),
                    counts: counts.clone(),
                    out: out.clone(),
                },
            );
            dom.rebuild_in_place();
            assert_eq!((counts.preview.get(), counts.gesture.get()), (1, 1));
            let mut store = out.store.get().unwrap();

            // `is_previewing` flips false -> true once, then stays quiet across
            // repeated drag preview frames carrying distinct scene Arcs.
            let scene = rt.model().accepted.as_ref().unwrap().scene.clone();
            let rescene = Arc::new((*scene).clone());
            assert!(!Arc::ptr_eq(&scene, &rescene));
            store.display_preview.set(Some(PtrArc(scene)));
            dom.render_immediate(&mut dioxus_core::NoOpMutations);
            assert_eq!(counts.preview.get(), 2);
            assert_eq!(counts.gesture.get(), 1);
            store.display_preview.set(Some(PtrArc(rescene)));
            dom.render_immediate(&mut dioxus_core::NoOpMutations);
            assert_eq!(
                counts.preview.get(),
                2,
                "Some(scene2) must not re-render is_previewing subscribers"
            );
            store.display_preview.set(None);
            dom.render_immediate(&mut dioxus_core::NoOpMutations);
            assert_eq!(counts.preview.get(), 3);

            // `has_gesture` dedupes gesture updates the same way.
            let first = GestureView {
                pointer_id: 1,
                generation: 0,
                target_ids: vec!["p1".into()],
                changed: true,
                snap: false,
                alt: false,
            };
            store.gesture.set(Some(first));
            dom.render_immediate(&mut dioxus_core::NoOpMutations);
            assert_eq!(counts.gesture.get(), 2);
            assert_eq!(counts.preview.get(), 3);
            let second = GestureView {
                pointer_id: 1,
                generation: 1,
                target_ids: vec!["p1".into()],
                changed: true,
                snap: true,
                alt: false,
            };
            store.gesture.set(Some(second));
            dom.render_immediate(&mut dioxus_core::NoOpMutations);
            assert_eq!(
                counts.gesture.get(),
                2,
                "updated gesture must not re-render has_gesture subscribers"
            );
            store.gesture.set(None);
            dom.render_immediate(&mut dioxus_core::NoOpMutations);
            assert_eq!(counts.gesture.get(), 3);
            assert_eq!(counts.preview.get(), 3);
            rt.unsubscribe();
        }
    }
}

#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
pub use reactive::*;
