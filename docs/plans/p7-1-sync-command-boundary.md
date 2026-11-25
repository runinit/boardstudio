# P7-1 Plan: Eliminate Sync-as-Async Actor/RPC Ceremony

**Baseline:** `dev` @ `45dcf08bb`
**Status:** Proposed (sequencing pending confirmation)
**Downstream Consumer:** P7-2 (`AppStore` fine-grained Dioxus signals)

---

## 1. Problem Statement & Target Architecture

`CoreEngine` already executes synchronously in-process inside `application::Session`, and `Session::mutate()` already commits edits synchronously into `self.model.accepted` before scheduling background IndexedDB persistence (`Effect::Persist`). Four layers of Web Worker / actor-RPC ceremony still remain on synchronous paths:

1. **In-process `ArtifactRequest` / `ArtifactReply` RPC marshalling** across 8 production sites in `web/crates/runtime/src/` (`physical_pcb::artifact_reply` → `artifact::handle(request.clone())`).
2. **Synchronous `Event` → `Session::submit` → `Vec<Effect>` (`Effect::Settled`) → `OperationOutcomes` round-tripping** for all 17 synchronous commands (`ResolveEdit`, `Undo`, `Redo`, `SelectParts`, `Navigate`, `SetCamera`, `PreviewEdit`, `ClearPreview`, `ReviewElectricalRemap`, `ExportCommit`, gestures, `CancelGeneration`), plus `EditOutcome` / `Settlement` ceremony whose sole remaining prod caller (`board_setup_controller.rs`) parks an already-settled synchronous result in a Dioxus `use_effect`.
3. **Heap-boxed `EditResolver` + redundant sync-click `ScopedOwner`/`LiveOwner` plumbing** layered over synchronous UI handlers.
4. **Coarse `Notifier = Rc<dyn Fn()>` + bespoke `subscribe_durability` split**, forcing `workbench.rs` to bump one global `Signal<u64>` on every change instead of updating dirty slices for P7-2's `AppStore`.

```mermaid
flowchart LR
  subgraph Before["Before (dev @ 45dcf08bb)"]
    UI1["UI Handler"] --> SC1["ScopedCommit + LiveOwner + EditResolver"]
    SC1 --> RT1["Runtime::commit / submit_observed"]
    RT1 --> EV1["Event::ResolveEdit { operation_id }"]
    EV1 --> S1["Session::submit -> Vec&lt;Effect&gt;"]
    S1 --> EF1["Effect::Settled + Effect::Persist"]
    EF1 --> OO1["observed_outcome() / OperationOutcomes"]
    RT1 --> AR1["ArtifactRequest -> artifact::handle -> match ArtifactReply"]
    RT1 --> SUB1["notify() -> global Signal&lt;u64&gt;"]
  end

  subgraph After["After (P7-1 -> P7-2 Ready)"]
    UI2["UI Handler"] --> RT2["Runtime::commit_with / undo / select_parts / ..."]
    RT2 --> S2["Session::commit_edit(&mut self, ...) -> CommandOutcome&lt;T&gt;"]
    S2 --> OUT2["result: Result&lt;T, String&gt;\ndirty: DirtySlices\neffects: Vec&lt;Effect&gt;"]
    OUT2 -->|"sync return"| UI2
    OUT2 -->|"DirtySlices"| SUB2["subscribe(Fn(DirtySlices)) -> P7-2 AppStore"]
    OUT2 -->|"async I/O only"| IO2["IndexedDB / CadWorker / Export / rAF"]
    RT2 --> ART2["artifact::import_footprint / export_pcb / ... -> Result&lt;T, ArtifactError&gt;"]
  end
```

---

## 2. Workstream 1: Direct Typed `artifact` API & `CoreRequest`/`CoreReply` Inventory

### 2.1 Ground-Truth Audit (`dev` @ `45dcf08bb`)

| Surface | Callers on `dev` | Classification | P7-1 Action |
|---|---|---|---|
| `CoreRequest`, `CoreReply`, `CoreEngine::handle`, `CoreEngine::request` | `core/examples/{core_request,prepare_case}.rs`, `core/tests/{contracts,core,keymap_edits,splay_reconciliation,support,...}.rs`, `web/src/page_suite_tests/boundary_parity_tests.rs:20` (`[dev-dependencies]` only in `web/Cargo.toml:50`) | **Test / CLI / Golden Parity only** (already behind `#[cfg(feature = "wire-json")]`) | **Keep behind `wire-json`** for golden transcript parity (`core/tests/fixtures/boundary/transcript.json`). **Delete dead variants** `CoreReply::ElectricalApplied` & `CoreReply::ElectricalHandoffProtected` (`core/crates/model/src/model/mechanical.rs:302-311`, `core/crates/model/src/wire.rs:50-51`). |
| `ArtifactRequest`, `ArtifactReply`, `artifact::handle`, `artifact::request` | **Prod (8 sites in `web/crates/runtime/src/`)** + **Python importer tooling** (`scripts/artifact_driver.py`, `scripts/import-vik-modules.py`, `scripts/import-kicad-parts.py`, `scripts/test-import-kicad-parts.py` via `core/examples/artifact_request.rs`) + **Tests** (`core/tests/*`, `core/crates/artifact/tests/mechanical_extract_request.rs`, `web/crates/runtime/src/source_pcb_export_tests.rs:14`) | **Prod still compiles enums without `wire-json`; Python CLI & tests require `wire-json`** | **Replace all 8 prod sites** with direct typed `artifact::*` functions. **Gate `ArtifactRequest`, `ArtifactReply`, and `artifact::handle` behind `#[cfg(feature = "wire-json")]`**. Migrate `source_pcb_export_tests.rs:14` to `artifact::read_board_source` and **drop `wire-json`** from `web/crates/runtime/Cargo.toml:32`. |

### 2.2 Production `ArtifactRequest` / `ArtifactReply` Call Sites to Migrate

| File & Lines | Current RPC Variant | Direct Typed Replacement |
|---|---|---|
| `web/crates/runtime/src/runtime.rs:719-734` (`import_footprint`) | `ArtifactRequest::ImportFootprint` | `boardstudio_core::artifact::import_footprint(&source, &definition_id)` |
| `web/crates/runtime/src/runtime.rs:738-755` (`extract_mechanical_profile`) | `ArtifactRequest::ExtractMechanical` | `boardstudio_core::artifact::extract_mechanical(&source, &mappings, max_deviation_mm)` |
| `web/crates/runtime/src/physical_pcb.rs:23-33` (`install_source_pcb`) | `ArtifactRequest::ReadBoardSource` | `boardstudio_core::artifact::read_board_source(&source, placement, flipped)` |
| `web/crates/runtime/src/pcb_handoff.rs:80-104` | `ArtifactRequest::ExportPcb` | `boardstudio_core::artifact::export_pcb(prepare_request)` |
| `web/crates/runtime/src/export_footprints.rs:50-74` | `ArtifactRequest::ExportPcb` | `boardstudio_core::artifact::export_pcb(prepare_request)` |
| `web/crates/runtime/src/runtime/layout_preview.rs:247-285` | `ArtifactRequest::PreviewBoard` (×2) + `board_preview` | `boardstudio_core::artifact::preview_board(&source, revision)` |
| `web/crates/runtime/src/runtime/scene_preview.rs:678-686` | `ArtifactRequest::PreviewPcb` (via `board_preview`) | `boardstudio_core::artifact::preview_pcb(request)` |
| `web/crates/runtime/src/runtime/mechanical_export.rs:239-250` | `ArtifactRequest::ExportMechanicalPlate` | `boardstudio_core::artifact::export_mechanical_plate(&document, &contours)` |
| `web/crates/runtime/src/runtime/mechanical_export.rs:360-375` | `ArtifactRequest::ExportOutline` | `boardstudio_core::artifact::export_outline(outline_request)` *(already direct at `effects.rs:304`)* |

**Deleted helpers:** `physical_pcb::artifact_reply` (`physical_pcb.rs:109-121`), `Runtime::board_preview` (`layout_preview.rs:276-285`), and dead `id == request_id` correlation checks.

### 2.3 Target Signatures

`core/crates/model/src/model/mechanical.rs`:
```rust
impl ArtifactError {
    /// Formats top-level message followed by diagnostic messages (replaces `artifact_reply` flattening).
    pub fn format_with_diagnostics(&self) -> String { /* ... */ }
}

#[cfg(feature = "wire-json")]
pub enum ArtifactRequest { /* unchanged */ }

#[cfg(feature = "wire-json")]
pub enum ArtifactReply { /* unchanged */ }
```

`core/crates/artifact/src/artifact/mod.rs`:
```rust
pub fn read_board_source(source: &str, placement: Pose2, flipped: bool) -> Result<ModuleBoard, ArtifactError>;
pub fn import_module_board(
    source: &str,
    definition_id: &str,
    name: &str,
    provenance: HardwareSource,
    family: String,
    variant: String,
    repair: Option<ModuleCircuitRepair>,
) -> Result<ModuleDefinition, ArtifactError>;
pub fn export_mechanical_plate(document: &ProjectDoc, contours: &[Contour]) -> Result<ExportArtifact, ArtifactError>;
pub fn extract_mechanical(
    source: &str,
    mappings: &[MechanicalPurposeMapping],
    max_deviation_mm: f64,
) -> Result<MechanicalExtraction, ArtifactError>;
pub fn preview_board(source: &str, revision: u64) -> Result<PcbPreview, ArtifactError>;
pub fn compile_footprints(jobs: &[FootprintCompileJob]) -> Result<Vec<CompiledFootprint>, ArtifactError>;
pub fn import_footprint(source: &str, definition_id: &str) -> Result<CompiledFootprint, ArtifactError>;
pub use kicad::{export as export_pcb, preview as preview_pcb};
pub use outline::export_outline;

#[cfg(feature = "wire-json")]
pub fn handle(request: ArtifactRequest) -> ArtifactReply { /* thin delegator */ }

#[cfg(feature = "wire-json")]
pub fn request(json: &str) -> String { /* preserved for scripts/artifact_driver.py & tests */ }
```

---

## 3. Workstream 2: Synchronous `Session` / `Runtime` Command Boundary

### 3.1 Classification of All 22 `Event` Variants

#### Group A — 17 Synchronous Commands (retire `Event` variant, `OperationId`, and `Effect::Settled`)
| Current `Event` Variant | Target `Session` Method | Return Payload `T` in `CommandOutcome<T>` | Possible Async Side Effects |
|---|---|---|---|
| `Event::ResolveEdit` | `commit_edit(&mut self, label: &str, resolve: impl FnOnce(&AcceptedSnapshot) -> Resolution)` | `CommitOutcome` (`Committed(AcceptedSnapshot)` \| `Unchanged(AcceptedSnapshot)`) | `Persist`, `CancelJob`, `CancelExport`, `CancelFrame`, `ReleasePointer` |
| `Event::Undo` | `undo(&mut self)` | `AcceptedSnapshot` | `Persist`, `CancelJob`, `CancelExport`, `CancelFrame`, `ReleasePointer` |
| `Event::Redo` | `redo(&mut self)` | `AcceptedSnapshot` | `Persist`, `CancelJob`, `CancelExport`, `CancelFrame`, `ReleasePointer` |
| `Event::ReviewElectricalRemap` | `review_electrical_remap(&mut self, base_revision: u64, board_id: String, expected_fingerprint: String)` | `AcceptedSnapshot` | `Persist`, `CancelJob`, `CancelExport`, `CancelFrame`, `ReleasePointer` |
| `Event::ExportCommit` | `export_commit(&mut self, export_operation_id: OperationId, token: SnapshotToken, scope: Scope, commit: ExportCommitRequest)` | `AcceptedSnapshot` | `Persist`, `CancelJob`, `CancelFrame`, `ReleasePointer` |
| `Event::PreviewEdit` | `preview_edit(&mut self, transaction_id: String, target_ids: Vec<String>, operation: EditOperation)` | `()` | None |
| `Event::ClearPreview` | `clear_preview(&mut self, token: SnapshotToken, revision: u64, board_id: &str, transaction_id: &str)` | `bool` (`true` = current/cleared, `false` = superseded) | None |
| `Event::SelectParts` | `select_parts(&mut self, part_ids: Vec<String>, range_part_ids: Vec<String>, mode: SelectionMode)` | `()` | None |
| `Event::SelectMatrixCell` | `select_matrix_cell(&mut self, selection: MatrixCellSelection)` | `bool` (`true` = applied, `false` = superseded) | None |
| `Event::Navigate` | `navigate(&mut self, board_id: String, instance_id: Option<String>)` | `()` | `CancelJob`, `CancelExport`, `CancelFrame`, `ReleasePointer` |
| `Event::SetCamera` | `set_camera(&mut self, center: Vec2, zoom: f64)` | `()` | None |
| `Event::CancelGeneration` | `cancel_generation(&mut self)` | `()` | `CancelJob` |
| `Event::GestureBegin` | `begin_gesture(&mut self, req: GestureBegin)` | `bool` | `CapturePointer` |
| `Event::GestureSample` | `gesture_sample(&mut self, pointer_id: i64, positions: Vec<Position>, pixels_per_world: Option<f64>, alt: bool)` | `()` | `RequestFrame` |
| `Event::GestureFrame` | `gesture_frame(&mut self, generation: u64)` | `()` | None |
| `Event::GestureEnd` | `gesture_end(&mut self, pointer_id: i64, final_positions: Vec<Position>, pixels_per_world: Option<f64>, alt: bool)` | `GestureEndOutcome` (`Committed(AcceptedSnapshot)` \| `Unchanged` \| `Inactive`) | `Persist`, `CancelJob`, `CancelExport`, `CancelFrame`, `ReleasePointer` |
| `Event::GestureCancel` | `gesture_cancel(&mut self, pointer_id: i64)` | `()` | `CancelFrame`, `ReleasePointer` |

#### Group B — 5 Genuinely Async Host Lifecycle Operations (keep `Effect` + `Completion` + `OperationId`/`JobId`/`SaveAttemptId`)
| Current `Event` Variant | Target `Session` Method | Reason Async Is Required | Async Effects / Completions |
|---|---|---|---|
| `Event::Open` | `open(&mut self, operation_id: OperationId, document: ProjectDoc) -> SessionStep` | ADR-0013: must persist to IndexedDB before publishing `accepted` (`pending_open`). | `Effect::Persist` → `Completion::Persist` → `Effect::Settled` |
| `Event::RetrySave` | `retry_save(&mut self, operation_id: OperationId) -> SessionStep` | ADR-0013: retries failed IndexedDB write without replaying Core. | `Effect::Persist` → `Completion::Persist` → `Effect::Settled` |
| `Event::StartGeneration` | `start_generation(&mut self, operation_id: OperationId, scope: Scope) -> SessionStep` | Spawns/runs `CadWorker` job (`JobId`). | `Effect::RunGeneration` / `CancelJob` → `Completion::Generation*` → `Effect::Settled` |
| `Event::StartExport` | `start_export(&mut self, operation_id: OperationId, scope: Scope) -> SessionStep` | Runs async IndexedDB asset loads + `CadWorker` + archive pack + download. | `Effect::RunExport` / `CancelExport` → `Completion::Export` → `Effect::Settled` |
| `Event::Close` | `close(&mut self, operation_id: OperationId) -> SessionStep` | ADR-0014: drains in-flight `pending_save` before transitioning `Closing -> Closed`. | Waits on `Completion::Persist` if saving → `Effect::Settled` |

### 3.2 Target `Session` & `Runtime` Types

```rust
// application/src/session/types.rs

/// Zero-dependency bitmask of ReadModel / Runtime state slices mutated by a transition.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DirtySlices(u16);

impl DirtySlices {
    pub const NONE: Self        = Self(0);
    pub const DOCUMENT: Self    = Self(1 << 0); // accepted.document, lifecycle, last_error
    pub const SCENE: Self       = Self(1 << 1); // accepted.scene, display_preview, snap_guide
    pub const SELECTION: Self   = Self(1 << 2); // selected_part_ids, selection_anchor_id, selection_mode
    pub const CAMERA: Self      = Self(1 << 3); // camera
    pub const SCOPE: Self       = Self(1 << 4); // active_board_id, active_instance_id, session_epoch, doc id
    pub const DURABILITY: Self  = Self(1 << 5); // durability
    pub const INTERACTION: Self = Self(1 << 6); // gesture, generation
    // Host/Runtime-only slices:
    pub const PREVIEWS: Self    = Self(1 << 7); // cad_scene, native/layout/gesture/keycaps previews
    pub const STATUS: Self      = Self(1 << 8); // RuntimeReport status, notifications, storage readiness

    pub const fn is_empty(self) -> bool { self.0 == 0 }
    pub const fn contains(self, other: Self) -> bool { (self.0 & other.0) == other.0 }
    pub const fn intersects(self, other: Self) -> bool { (self.0 & other.0) != 0 }
    pub const fn union(self, other: Self) -> Self { Self(self.0 | other.0) }
    pub fn insert(&mut self, other: Self) { self.0 |= other.0; }
}

#[derive(Clone, Debug, Default)]
pub struct SessionStep {
    pub dirty: DirtySlices,
    pub effects: Vec<Effect>,
}

#[derive(Clone, Debug)]
pub struct CommandOutcome<T> {
    pub result: Result<T, String>,
    pub dirty: DirtySlices,
    pub effects: Vec<Effect>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CommitOutcome {
    Committed(AcceptedSnapshot),
    Unchanged(AcceptedSnapshot),
}
```

- `Session` replaces `operation_id.0` in transaction IDs with an internal `next_tx: u64` counter.
- `Runtime::apply_step(step: SessionStep)` skips `spawn_local` completely when `step.effects.is_empty()` (zero microtask allocation on selection, camera pan/zoom, previews, and no-op commits).
- `web/crates/runtime/src/operation_outcomes.rs` shrinks from **267 LOC → ~55 LOC**: delete `observed_outcome`, `commit_result`, `Settlement`, `EditOutcome`, `settlement_of`, `Runtime::resolve_edit`, `OperationOutcomes::scope`, and `retire_edit_scope`; retain `OutcomeSlot` + `OperationOutcomes::{observe, settle}` strictly for async `Open` (`PendingNewKeyboard`, `wait_for_project_open`) and async test hooks.
- Collapse direct sync callers:
  - `web/crates/layout/src/objects/board_setup_controller.rs:79-155`: delete `waiting: Signal<Option<(EditOutcome, ...)>>`, `use_effect`, and `Settlement`; commit synchronously inside `on_add` and invoke `on_navigate.call(...)` immediately.
  - `web/crates/pcb/src/pcb_wiring.rs:437-450`: call `runtime.review_electrical_remap(...)` directly instead of `observe_operation` + `submit(Event::ReviewElectricalRemap)` + immediate `outcome.borrow_mut().take()`.
  - `web/crates/runtime/src/runtime/mechanical_export.rs:458-473`: call `self.export_commit(...)` directly instead of `submit_event(Event::ExportCommit, Some(operation_id))`.

---

## 4. Workstream 3: ADR & Stale-Owner Audit

### 4.1 Genuine Stale Guards vs. Redundant Sync Ceremony

| Category | Examples | Genuine Race? | P7-1 Decision |
|---|---|---|---|
| **Async callbacks & worker replies** | IndexedDB loads, `CadWorker` previews/generation/collision, file uploads (`component_model_editor`, `parts_import_footprint`, `pcb_physical_setup`), async exports | **YES** (ADR-0014, ADR-0016) | **KEEP** strict `Scope` + `SnapshotToken` + lease/generation guards. |
| **Multi-frame gestures & protected commits** | `Gesture`, `export_commit`, `review_electrical_remap` | **YES** (ADR-0005, ADR-0016) | **KEEP** strict `base_revision` / `token` / `export_is_current` checks in `Session`. |
| **Target-eligibility & rebase logic (`EditResolver`)** | 56 files using `EditResolver::new(...)` / `rename_project(...)` | **YES (semantics), NO (boxing)** | **KEEP** `Resolution` + live-snapshot closure contract; **ADD** zero-allocation `commit_with(label, impl FnOnce(&AcceptedSnapshot) -> Resolution)`. Retain `EditResolver` as a lightweight adapter during P7-1 to avoid 56-file UI churn. |
| **Sync-click `EditOutcome` / `waiting` signal** | `board_setup_controller.rs`, `operation_outcomes.rs` | **NO** | **DELETE** outright in P7-1. |
| **Sync-click `LiveOwner` + `scope_generation`** | `scoped_commit.rs` + ~25 files threading `scope_generation: Signal<u64>` | **PARTIAL** (A→B→A board round-trips in Dioxus event closures, ADR-0014) | Add `pub scope_epoch: u64` directly to `application::Scope` (monotonic per `Session`, incremented on `open` and `navigate`) so `Scope == Scope` automatically catches A→B→A visits. Simplify `ScopedCommit` to read `self.runtime.scope()` internally in P7-1; **defer removing `scope_generation: Signal<u64>` prop-drilling to P7-2 (`AppStore`)** so those 25 UI files are only touched once. |

### 4.2 ADR Checklist

- **ADR-0005:** 100% preserved (commits resolve against live `&AcceptedSnapshot`; `preview_edit` hardcodes `EditPhase::Preview`; gestures/exports/remap keep strict captured revisions; retired edits stay silent). Add brief Update note recording replacement of `Event::ResolveEdit`/`Effect::Settled` with direct `Session::commit_edit`.
- **ADR-0006:** Neutral / compatible (no new `ReplaceDocument` resolvers).
- **ADR-0013:** **Existing drift noted on `dev` (`45dcf08bb`):** `Session::open` persists before publishing (`pending_open`), while `Session::mutate` publishes in-memory immediately and persists asynchronously (`Durability::Saving`). P7-1 **preserves exact `dev` behavior** without altering persistence or retry-save semantics; flag this drift for a separate ADR decision.
- **ADR-0014:** 100% preserved (and strengthened by `Scope::scope_epoch`). Update Evidence line after `EditOutcome` removal.
- **ADR-0016 / ADR-0019 / ADR-0022:** 100% preserved (export leases, `StorageToken` conflict checks, and `CadWorker` isolation untouched).

---

## 5. Workstream 4: P7-2 `AppStore` Interface Contract (`DirtySlices`)

### 5.1 Exact Slice Mapping

| Transition | `DirtySlices` Bits |
|---|---|
| `commit_edit` (`Committed`), `undo`, `redo`, `review_electrical_remap`, `export_commit`, `gesture_end` (`Committed`) | `DOCUMENT \| SCENE \| DURABILITY` (+ `SELECTION` if pruned, + `SCOPE` if active board/instance changed, + `INTERACTION` if gesture/job cleared) |
| `commit_edit` (`Unchanged` or rejected without error change) | `NONE` (or `DOCUMENT` if `last_error` changed) |
| `preview_edit`, `gesture_frame`, `clear_preview` (cleared) | `SCENE` |
| `select_parts`, `select_matrix_cell` (applied) | `SELECTION` |
| `set_camera` (changed) | `CAMERA` |
| `navigate` (changed) | `SCOPE` (+ `INTERACTION` if gesture/job cancelled) |
| `begin_gesture`, `gesture_sample`, `gesture_cancel` | `INTERACTION` (+ `SCENE` if `snap_guide`/`display_preview` changed) |
| `start_generation`, `cancel_generation`, `Completion::Generation*` | `INTERACTION` (+ `DOCUMENT` if `last_error` changed) |
| `Completion::Persist` (for already-published edit) | `DURABILITY` (+ `STATUS` if report published; **never** `DOCUMENT` or `SCENE`) |
| `Completion::Persist` (completing `pending_open`) | `DOCUMENT \| SCENE \| SELECTION \| SCOPE \| DURABILITY \| INTERACTION` |
| `close` / `finish_close` | `DOCUMENT \| INTERACTION` (+ `SCENE` if preview cleared) |
| `Runtime` preview caches (`cad_scene`, `layout_preview`, `native_case_preview`, `case_gesture_preview`, `keycaps_cad_preview`) | `PREVIEWS` |
| `Runtime::report`, `alert`, `set_embed_used_models`, storage init | `STATUS` |

### 5.2 Unified Subscriber Signature

```rust
pub type DirtyNotifier = Rc<dyn Fn(DirtySlices)>;

impl Runtime {
    pub fn subscribe(&self, notify: DirtyNotifier);
    pub fn unsubscribe(&self);
    // Deleted: `subscribe_durability`, `unsubscribe_durability`, `runtime_report::PersistDispatch`
}
```

- **In P7-1:** `web/src/presentation/workbench.rs` subscribes once with `DirtyNotifier`, bumping `durability_version` on `DURABILITY` and running scope/selection reconciliation only when `SCOPE | DOCUMENT | SELECTION` is set.
- **In P7-2:** `AppStore` drops in on the exact same `runtime.subscribe(|dirty| store.sync(&runtime, dirty))` contract with zero further `Session` or `Runtime` changes.

---

## 6. Execution Sequencing & Option B Wave Plan

### 6.1 Recommended Strangler-Fig Sequencing (Every Merge Green, Max Parallelism)

```mermaid
flowchart TD
  S1["Slice A: Direct typed artifact API + wire-json gate\n(core/crates/{model,artifact,engine} + 8 runtime sites)"]
  S2["Slice B: Session typed sync/async methods + DirtySlices + Scope::scope_epoch\n(application/ + temporary deprecated submit(Event) shim)"]
  S3["Slice C: Runtime typed methods + DirtySlices subscriber + slim operation_outcomes\n(web/crates/{runtime,test-runtime} + temporary submit(Event) shim)"]
  D1["Slice D1 (parallel):\nui-model, ui-shared, layout-core, layout"]
  D2["Slice D2 (parallel):\npcb, parts, case, workspaces"]
  D3["Slice D3 (parallel):\nweb/src (workbench.rs + editor_session + tests)"]
  S5["Slice E: Delete Event/submit shims + docs/ADRs + full check.py + twiggy"]

  S1 --> S3
  S2 --> S3
  S3 --> D1
  S3 --> D2
  S3 --> D3
  D1 --> S5
  D2 --> S5
  D3 --> S5
```

**Why this sequencing works best:**
1. **Slice A & Slice B are 100% file-disjoint** (`core/crates/{model,artifact,engine}` + artifact-only lines in `runtime` vs `application/`), so they can run **concurrently in Wave 1** (or Slice A can land first in ~15 minutes as an instant WASM win).
2. **Temporary `#[deprecated]` `submit(Event)` shims in Slices B & C** keep the entire workspace compiling and passing at every merge boundary, unlocking **3 parallel disjoint UI worktrees (D1, D2, D3)** in Wave 3.
3. **Slice E** deletes the shims, `Event`, `event_operation`, and `EventLog` cleanly once all 3 UI lanes are merged, then runs the full verification gate.
4. **Relationship to neighboring roadmap tracks:**
   - **P7-1 must land before P7-2 (`AppStore`)** — P7-2 builds directly on `DirtySlices` and `Runtime::subscribe(DirtyNotifier)`.
   - **P7-1 should land before splitting `runtime.rs` / `session.rs`** (`docs/plans/large-file-splits.md`) so we shrink them first instead of splitting dead RPC code.
   - **Defer removing `scope_generation: Signal<u64>` prop-drilling across 25 UI files to P7-2**, since P7-2 already rewrites `EditorContext` / `SelectionAdapter` signal plumbing in those exact files.

### 6.2 Wave Table & Verification Gates

| Wave | Parallel Disjoint Lanes | Targeted Lane Gate | Merge Gate |
|---|---|---|---|
| **Wave 1** | **Lane A:** `core/crates/{model,artifact,engine}` + 8 artifact sites in `web/crates/runtime/src/` + `web/crates/runtime/Cargo.toml`<br>**Lane B:** `application/` (`DirtySlices`, typed `Session` methods, `Scope::scope_epoch`, `submit(Event)` shim, `application/tests/*`) | **A:** `cargo nextest run -p boardstudio-model -p boardstudio-core-artifact -p boardstudio-core-engine -p boardstudio-web-runtime`, `cargo test -p boardstudio_core --features wire-json`, `python3 scripts/test-import-kicad-parts.py`<br>**B:** `cargo nextest run -p boardstudio-application` | `python3 scripts/check.py quick` + `cargo check -p boardstudio-web --target wasm32-unknown-unknown` |
| **Wave 2** | **Lane C:** `web/crates/runtime/` (`effects.rs`, `operation_outcomes.rs`, `runtime_report.rs`, `runtime_test_stub.rs`, `projects.rs`, `exports.rs`, `mechanical_export.rs`, `test_hooks.rs`) + `web/crates/test-runtime/` | `cargo nextest run -p boardstudio-web-runtime -p boardstudio-web-test-runtime` + `cargo check -p boardstudio-web --target wasm32-unknown-unknown` | `python3 scripts/check.py quick` |
| **Wave 3** | **Lane D1:** `web/crates/{ui-model,ui-shared,layout-core,layout}/`<br>**Lane D2:** `web/crates/{pcb,parts,case,workspaces}/`<br>**Lane D3:** `web/src/` | Per-lane `cargo nextest run -p <lane-crates>` (and `cargo check -p boardstudio-web --target wasm32-unknown-unknown` for D3) | `python3 scripts/check.py repo tooling` + `python3 scripts/check.py quick` |
| **Wave 4** | **Lane E (coordinator):** Delete `Event` / `submit` shims & `EventLog`; update `docs/architecture.md`, `ADR-0005`, `ADR-0014`; measure WASM size delta (`twiggy` / `wasm-tools`) | Full `python3 scripts/check.py` (native tests, clippy native + wasm32, browser tests, repo/tooling checks) | Ready for P7-2 (`AppStore`) |

### 6.3 Hard Structural Gates & Advisory Reduction Targets

- **Forbidden symbols in production (`!cfg(feature = "wire-json")`):** `ArtifactRequest`, `ArtifactReply`, `CoreRequest`, `CoreReply`, `artifact_reply`, `board_preview`, `EditOutcome`, `Settlement`, `observed_outcome`, `commit_result`, `PersistDispatch`, `Event`, `event_operation`.
- **Permanent invariants (`AGENTS.md`):**
  - `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` green across `core/crates/*` and `web/crates/runtime`.
  - Zero new UI `Closure::wrap`/`.forget()` leaks; zero sideways `-> case` or upward `-> workbench::editor_session` deps.
  - Net prod LOC delta `<= 0`.
- **Advisory reduction estimate:** **~550–750 net prod LOC removed**, zero `ArtifactRequest`/`ArtifactReply` monomorphizations in prod WASM, zero `spawn_local` / `OperationId` / `Effect::Settled` overhead on synchronous UI actions.

### 6.4 Risk Register

| Risk | Mitigation |
|---|---|
| Python importers break if `artifact::request` is removed instead of gated | Keep `ArtifactRequest`/`ArtifactReply`/`artifact::handle`/`artifact::request` behind `#[cfg(feature = "wire-json")]`; run `python3 scripts/test-import-kicad-parts.py` in Wave 1. |
| Error diagnostic text drift when deleting `artifact_reply` | Implement `ArtifactError::format_with_diagnostics(&self)` with unit test matching prior output verbatim. |
| Missed `DirtySlices` bit causes stale UI render | Snapshot lightweight pre/post field comparisons (`scope`, `selection`, `durability`, `camera`) inside `Session` plus exhaustive `DirtySlices` assertions in `application/tests/`. |
| Re-entrancy when `workbench.rs` calls `rt.select_parts` inside `rt.subscribe` | Always drop `self.session.borrow_mut()` before invoking `notify_dirty(dirty)`; retain `ReentrancyReset` in `workbench.rs`. |
| Native `runtime_test_stub.rs` drifts from WASM `runtime.rs` | Mirror exact typed signatures in Wave 2; gate with both native `cargo nextest` and `wasm32` `cargo check`. |
