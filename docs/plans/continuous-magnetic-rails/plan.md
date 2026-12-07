# Continuous Magnetic Rails & Circular Magnet Closures — Plan

**Base commit:** `bb9a3235b` (`dev`)
**Branch / Root:** `dev` (`/home/chris/01_Projects/ts-boardstudio2`)
**Coordinator:** Antigravity Orchestrator (Neon) (`antigravity` / `gemini-pro-orchestrator-neon`, `thought_level: "low"`)

---

## Wave Tracker

| Sub-Wave | Focus | Status | Commit(s) | Notes |
| --- | --- | --- | --- | --- |
| **Lock** | Lock design & multi-wave plan on `dev` before branching worktrees | Done | `HEAD` | `docs/plans/continuous-magnetic-rails/plan.md` |
| **CMR-1a** | Foundational format-9 schema, gasket magnetic rail & circular magnet compiler, exact lowering & DFM | Done | `b47bf77ff` | `check.py repo tooling` + `quick` (2493 native + 431 CAD tests) green |
| **CMR-1b** | Parallel Core subsystems: CAD B-Rep/preview, `mirrored-half`/edits, `live_interference::placement_draft` | Done | `66b3bd4a9`, `b1b68230b`, `e671bcab3` | 3 disjoint worktrees + Pass XD + Codex Sol Review #1 fixes; `quick` (2521 native + 434 CAD + 51 WASM) & `test-cad-browser.py` green |
| **CMR-2** | Parallel 3D UX & QA: renderer/live-preview/handles, settings/placement dock, native & Chrome `case-live` tours | Done | `2c774225c`, `9c935a630`, `e3b6ae4bf`, `d69be88ab`..`22a914c2f` | 3 disjoint worktrees + Pass XD + live-placement/tour stabilization |
| **Closeout** | Final Codex Sol + Opus 5.5 High fixes, full verification gate & Wave Tracker update | Done | `b3b5e2fd1`..`52add2e17` | Codex Sol Review #2–#10 + Opus 5.5 High M1–M3/L1–L4 fixes & re-check approved (`be01544de`, `52add2e17`; 0 Blocker / 0 High / 0 Medium / 0 Low); gate green (`.evidence/cmr2-opus-fixes-gate.log`: 2589 native, 434 CAD, 37 renderer, WASM, `case-live` & `case-placement` PASS) |

---

## Locked Product & Architecture Decisions

All decisions below are user-approved and locked for this track:

1. **Rail Path Geometry & Circular Magnets:**
   - **Straight-run rigid segments:** Each continuous magnetic rail lies along one uninterrupted straight perimeter run (using `placement::runs()` from `core/crates/mechanical-base/src/mechanical/gasket/internal/placement.rs`), automatically splitting/trimming around corners, port openings, and gasket towers.
   - **Circular magnets included at full first-class parity (two forms):**
     1. **Discrete circular magnet pockets (`CaseClosureSpec::Magnets`):** Full editable dimensions (`diameter_mm`, `depth_mm`, `step_height_mm`, `radial_clearance_mm`, `min_per_half`), radial envelope & step-lip septum safety, BOM specs, and full 3D placement UX (opposed upper/lower cylindrical 3D proxies, drag, 0.1/1.0 mm nudge, pin/unpin, regenerate unpinned, obstacle highlighting, mirrored half preview, single-Undo Apply).
     2. **Continuous magnetic rails (`CaseClosureSpec::MagneticRails`) with `MagneticRailProfile::{Bar, DiscArray}`:**
        - `Bar` (default): Continuous rectangular or stadium-rounded recess channel (`BodyOp::SubtractPrism`) for rigid NdFeB bar/strip magnets (e.g. `20×3×2 mm`, `30×3×2 mm`).
        - `DiscArray`: Continuous solid outboard rail block (`BodyOp::UnionPrism`) along the straight run populated with an evenly spaced linear array of opposed blind circular disc pockets (`BodyOp::SubtractCylinder`, Ø`diameter_mm + allowance` × `depth_mm`, pitch `>= diameter_mm + min_wall_mm` or explicit `disc_spacing_mm`), with exact per-rail disc count in the BOM and the same 3D slide/length editing UX.
2. **Channel End-Cap Policy (CNC vs. 3D Print):**
   - `MagneticRailEndCap::{Auto, Rounded, Square}` (default `Auto`).
   - `Auto` emits semicircular `ExactSegment::Arc` stadium ends (`radius = channel_width / 2`) for `PlateMethod::Cnc` and square bar pockets for `PlateMethod::Printed`; explicit `Square` under CNC emits a DFM internal-corner warning.
   - `DiscArray` pockets are inherently circular (`BodyOp::SubtractCylinder`), so CNC endmill diameter vs. pocket diameter is checked directly by existing hole DFM rules.
3. **3D Direct-Manipulation Handles:**
   - Center slide handle (`ViewerHandleTarget::MagneticRail { rail_id }`, spanning `rail.length` along `tangent`) + numeric `Length` field (and `Fill run` / `Pin` / `Remove` actions) in `HardwarePlacementPanel`. Keeps dragging 100% pose-only on GPU without overlapping corner handles.
   - Discrete circular magnet pockets reuse `ViewerHandleTarget::Mount` (closure collection, or dedicated `ViewerHandleTarget::MagnetPocket` if distinct styling is needed) with full-size opposed upper/lower cylinder proxies.
4. **Enclosure Architecture Scope:**
   - `EnclosureArchitecture::Gasket` only for this track (where `CaseClosureSpec` already lives alongside floating carrier + interlocking `StepRabbet`).
5. **Document Format Compatibility:**
   - **Strictly Format-9 additive (NO `formatVersion` bump).** `document_format::CURRENT_VERSION` stays `9` per ADR-0042; all new fields/variants use `#[serde(default, skip_serializing_if = ...)]` and tagged enums.

---

## Core & CAD Geometry Specification

### 1. Canonical Data Model (Format-9 Additive)

- **`core/crates/model/src/model/enclosure.rs`:**
  - `MagneticRailEndCap { #[default] Auto, Rounded, Square }` (`kebab-case`)
  - `MagneticRailProfile` (`tag = "kind"`, `rename_all = "kebab-case"`, `rename_all_fields = "camelCase"`):
    - `Bar { #[serde(default)] end_cap: MagneticRailEndCap }`
    - `DiscArray { #[serde(default = "default_rail_disc_spacing_mm")] spacing_mm: f64 }` (center-to-center pitch along the rail; validated `>= strip_width_mm + 2.0 * recess_clearance_mm + min_wall_mm`)
  - `CaseClosureSpec::MagneticRails`:
    - `strip_width_mm: f64` (default `3.0`: bar width or disc diameter)
    - `strip_depth_mm: f64` (default `2.1`: single-half blind pocket depth from parting seam)
    - `recess_clearance_mm: f64` (default `0.10`: per-side lateral/end or radial fit clearance)
    - `min_wall_mm: f64` (`#[serde(default = "default_rail_min_wall_mm")]`, default `1.0`)
    - `min_segment_length_mm: f64` (`#[serde(default = "default_rail_min_length_mm")]`, default `15.0`)
    - `step_height_mm: f64` (default `3.0`)
    - `radial_clearance_mm: f64` (default `0.20`)
    - `profile: MagneticRailProfile` (`#[serde(default)]`, defaults to `Bar { end_cap: Auto }`)
  - Shared automatically across mirrored split halves via `SharedEnclosureSpec.architecture`.
- **`core/crates/model/src/model/mechanical.rs`:**
  - `MechanicalConfiguration::magnetic_rails: Option<Vec<MagneticRailAnchor>>` (`#[serde(default, skip_serializing_if = "Option::is_none")]`)
  - `MagneticRailAnchor { id, region_id, outline_key, anchor: f64, length: Option<f64>, placement: Option<GasketPlacement>, unlinked: bool }`
  - `MechanicalAssembly::magnetic_rails: Vec<ResolvedMagneticRail>` (`#[serde(default, skip_serializing_if = "Vec::is_empty")]`) carrying resolved midpoint `at`, `channel_center`, `tangent`, `normal`, `length`, `channel_width`, `pocket_depth`, `land_width`, `lower_z_band`, `upper_z_band`, `profile`, `disc_centers: Vec<Vec2>` (populated for `DiscArray`, empty for `Bar`), `placement`, `pair_id`, `mirror_axis`, `unlinked`, `fit_error`.
- **`core/crates/model/src/model/document.rs` & `core/crates/model/src/mechanical/change.rs`:**
  - `MechanicalFeatureKind::MagneticRail` and `MechanicalFeatureValue::MagneticRail { rail: MagneticRailAnchor }`.
  - `MechanicalChange::SetMagneticRailPlacement { rails: Vec<MagneticRailAnchor> }` and `MechanicalChange::ResetMagneticRailPlacement`.
- **`contracts/rust/src/case.rs`:**
  - `FeatureSemantic::MagnetRail` (for bar rail channels and disc-array rail pockets) and `FeatureSemantic::MagnetPocket` (for discrete circular pockets, tagged on `build_magnet_features` too).
  - `CaseFeature::PrismPocket { id: String, ring: ExactRing, z: f64, height: f64 }` so arc-capped stadium channels lower cleanly through `lower_legacy_features_to_ops` into `BodyOp::SubtractPrism` without losing exact `ExactSegment::Arc` segments.

### 2. Three Critical Geometric Invariants (Caught During Discovery)

1. **Radial Envelope & Step-Lip Septum Guarantee (`envelope.rs` + `compilers/gasket.rs`):**
   - Both `CaseClosureSpec::Magnets` (discrete circular) and `CaseClosureSpec::MagneticRails` (bar & disc-array) must be factored into `envelope.rs`'s `cavity_offset` / `outer_offset` computation (not just screw `closure_radius`).
   - The interlocking `StepRabbet` in `compilers/gasket.rs` occupies `[outer_offset - groove_inner_offset, outer_offset]` where `groove_inner_offset = (wall + radial_clearance).max(step_width + radial_clearance + 0.4)`.
   - Every magnet pocket/channel must sit strictly **inboard** of the step groove with a solid septum `>= min_wall_mm`:
     - `rail_inner = if O-ring { env.front + o_ring_cs + env.clearance } else { env.front }`
     - `channel_radial_band = [rail_inner + min_wall_mm, rail_inner + min_wall_mm + channel_width]`
     - `outer_offset >= rail_inner + min_wall_mm + channel_width + min_wall_mm + groove_inner_offset`
   - Vertical blind integrity: `env.parting - pocket_depth >= env.floor_z + min_wall_mm` (lower floor) and `env.parting + pocket_depth <= bezel_top - min_wall_mm` (upper blind roof).
2. **Coordinated Planning Order (`internal.rs`):**
   - For `CaseClosureSpec::MagneticRails`:
     1. Resolve user-authored (`GasketPlacement::User`) `MagneticRailAnchor`s first and mark their lands as occupied exclusion zones for `plan_supports()`.
     2. Run `plan_supports()` + `reconcile_mirrors()`.
     3. Auto-fill remaining uninterrupted straight perimeter runs (from `placement::runs()`) between gasket towers/pockets (`+ clearance + min_wall_mm`), keepouts (USB-C/TRRS/power/reset ports, authored openings, components, keycaps, PCB, switches), and corner wall-narrowing margins, emitting one rail segment per clear interval `>= min_segment_length_mm`.
   - For `CaseClosureSpec::Magnets` (discrete circular): keep existing site-based resolution, upgrading its wall check to also verify the radial septum to `groove_inner_offset` and lower floor `>= env.floor_z + MAGNET_MIN_WALL_MM`.
   - Both `Magnets` and `MagneticRails` suppress `closure_mounts` PCB hole projection in `compilers/gasket.rs` (`!is_magnetic_closure`).
3. **CAD Exact B-Rep & Fast Preview (`cad/core`):**
   - `BodyOp::UnionPrism` (`magnet-rail-land:{id}`) + `BodyOp::SubtractPrism` (`magnet-rail-lower:{id}`, `magnet-rail-upper:{id}`, `FeatureSemantic::MagnetRail`) for `Bar` rails (with exact `ExactSegment::Arc` end caps when rounded).
   - `BodyOp::UnionPrism` (`magnet-rail-land:{id}`) + evenly spaced opposed `BodyOp::SubtractCylinder` pairs (`magnet-rail-disc-lower:{id}:{i}`, `magnet-rail-disc-upper:{id}:{i}`, `FeatureSemantic::MagnetRail`) for `DiscArray` rails.
   - `cad/core/src/layered/build.rs` validates blind-pocket roof/floor containment for `FeatureSemantic::MagnetRail | FeatureSemantic::MagnetPocket` and preserves exact cylindrical/arc faces in STEP AP214 and manifold meshes in STL and `preview_ops`.
   - Mandatory `python3 scripts/build-web.py --providers-only` refresh of `cad/wasm/pkg` after `cad/` or `contracts/rust` edits.

---

## Provider & Lane Routing

Follow `docs/agents/model-routing.md` (default service tier only; max 3 concurrent worktrees; every delegate brief MUST specify **Gortex first** for code exploration and restrict search roots to `/home/chris/01_Projects/ts-boardstudio2` only):

| Sub-Wave | Lane | Provider / Model / Options | Isolation | Strictly Disjoint Owned Paths |
| --- | --- | --- | --- | --- |
| **CMR-1a** | **CMR-1a** | `antigravity` / `gemini-4-hydrogen` (`thought_level: "high"`) | `worktree` | `contracts/rust/src/case.rs`, `core/crates/model/src/model/{enclosure,mechanical,document}.rs`, `core/crates/model/src/mechanical/change.rs`, `core/crates/kernel/src/case.rs`, `core/crates/kernel/src/case/readers.rs`, `core/crates/mechanical-base/src/mechanical/{exact_lowering,dfm,features}.rs`, `core/crates/mechanical-base/src/mechanical/gasket/internal.rs`, `core/crates/mechanical-base/src/mechanical/gasket/internal/**`, `core/crates/mechanical-compilers/src/compilers/gasket.rs`, `core/crates/mechanical/src/mechanical/tests/{gasket_tests,dfm_tests}.rs` |
| **CMR-1b** | **CMR-1b-1** | `antigravity` / `gemini-4-hydrogen` (`thought_level: "high"`) | `worktree` | `cad/core/src/layered/{build.rs,preview/ops.rs}`, `cad/core/tests/**`, `cad/wasm/src/model/generated/**` |
| **CMR-1b** | **CMR-1b-2** | `claudeAgent` / `claude-opus-5-5` (`effort: "medium"`) | `worktree` | `core/crates/mirrored-half/src/**`, `core/crates/mechanical/src/mechanical/edit/**`, `core/crates/engine/src/apply/**`, `core/crates/engine/tests/mechanical_through_engine.rs` |
| **CMR-1b** | **CMR-1b-3** | `codex` / `gpt-6.2-sol` (`reasoningEffort: "high"`) | `worktree` | `core/crates/mechanical/src/mechanical/live_interference/{types,snapshot,lowering,geometry,placement_draft,placement_draft_tests}.rs` |
| **Review #1** | **Rev-1** | `codex` / `gpt-6.2-sol` (`reasoningEffort: "high"`) | `shared` | Read-only architectural & geometry audit of Wave CMR-1 |
| **CMR-2** | **CMR-2A** | `antigravity` / `gemini-4-hydrogen` (`thought_level: "high"`) | `worktree` | `renderer/src/wasm/{scene.rs,live_preview_tests.rs}`, `web/crates/case/src/{case_live_preview,case_handles,case_gesture_math,case_viewport}.rs`, `web/crates/case/src/case_viewport/{placement_draft,gesture}.rs` |
| **CMR-2** | **CMR-2B** | `claudeAgent` / `claude-opus-5-5` (`effort: "medium"`) | `worktree` | `web/crates/case/src/mechanical_settings/{gasket,visual_cards,hardware_placement}.rs`, `web/crates/case/src/{mechanical_settings,mechanical_pair}.rs` |
| **CMR-2** | **CMR-2C** | `muse` / `muse-wonder-1.0` (`reasoningEffort: "high"`) | `worktree` | `scripts/run-drag-browser.py`, `web/crates/case/src/mechanical_settings/tests.rs`, `core/tests/gasket_features.rs` |
| **Review #2** | **Rev-2** | `codex` / `gpt-6.2-sol` (`reasoningEffort: "high"`) | `shared` | Read-only architectural, UX & invariant audit of full merged diff |

---

## Detailed Lane Specifications

### Wave CMR-1a — Foundational Schema, Compiler, Lowering & DFM
- Implement format-9 additive schema (`CaseClosureSpec::MagneticRails`, `MagneticRailProfile::{Bar, DiscArray}`, `MagneticRailEndCap`, `MagneticRailAnchor`, `ResolvedMagneticRail`, `MechanicalFeatureKind::MagneticRail`, `MechanicalFeatureValue::MagneticRail`, `MechanicalChange::{SetMagneticRailPlacement, ResetMagneticRailPlacement}`, `FeatureSemantic::{MagnetRail, MagnetPocket}`, `CaseFeature::PrismPocket`).
- Update `envelope.rs` so BOTH `CaseClosureSpec::Magnets` (discrete circular) and `CaseClosureSpec::MagneticRails` reserve full radial width + step-lip septum (`groove_inner_offset + min_wall_mm`) and O-ring outboard clearance when applicable.
- Add `core/crates/mechanical-base/src/mechanical/gasket/internal/magnetic_rails.rs`:
  - Coordinated planning order (`user-pinned rails` -> `plan_supports` -> `auto-fill straight runs` around gasket towers, ports, keepouts, corners).
  - Lower `Bar` rails to `SupportPrism` (`UnionPrism`) + opposed `PrismPocket` (`SubtractPrism` with exact `ExactSegment::Arc` stadium ends when `Rounded` or `Auto + CNC`).
  - Lower `DiscArray` rails to `SupportPrism` (`UnionPrism`) + evenly spaced opposed `RoundSeat` (`SubtractCylinder`) pairs along the rail centerline.
  - Upgrade discrete `build_magnet_features` to enforce `env.parting - pocket_depth >= env.floor_z + MAGNET_MIN_WALL_MM`, radial septum to step groove, and tag pockets with `FeatureSemantic::MagnetPocket`.
  - Emit accurate `generated_materials` BOM specs for discrete discs, bar rails (`L × W × D`), and disc-array rails (`N × 2` discs per rail).
- Add DFM rules in `dfm.rs` (CNC square-end warning, CNC tool-diameter check, MJF/SLS `< 2.0 mm` powder clearance, pocket floor/roof thickness) and coverage validation (`magnetic-rail-coverage:{id}`).
- Update `compilers/gasket.rs` (`exact_shell_ops_for_lip_step` + `closure_mounts` suppression for both `Magnets` and `MagneticRails`).
- Update `kernel/src/case.rs` & `readers.rs` + `exact_lowering.rs` for `CaseFeature::PrismPocket` and `FeatureSemantic::{MagnetRail, MagnetPocket}`.
- Unit tests in `gasket_tests.rs` & `dfm_tests.rs` covering: Bar (Square + CNC Rounded), DiscArray, Discrete circular magnets, O-ring coexistence, step-lip non-interference, port splitting, and JSON format-9 backwards compatibility.
- **Delegate check:** `cargo test -p boardstudio-model -p boardstudio-core-kernel -p boardstudio-core-mechanical-base -p boardstudio-core-mechanical-compilers -p boardstudio-core-mechanical && cargo clippy -p boardstudio-core-mechanical --all-targets -- -D warnings`.
- **Coordinator merge pass:** Merge CMR-1a, remove worktree, refresh `cad/wasm/pkg` if `contracts/rust` changed, run `cargo fmt --all --check && python3 scripts/check.py repo tooling && python3 scripts/check.py quick`.

### Wave CMR-1b — Parallel Core Subsystems (3 Disjoint Worktrees)

- **Lane CMR-1b-1 (CAD B-Rep & Fast Preview):**
  - Handle `CaseFeature::PrismPocket` in legacy fallback (`cad/core/src/layered/build.rs`) and add blind-pocket roof/floor validation for `FeatureSemantic::{MagnetRail, MagnetPocket}`.
  - Verify `preview/ops.rs` renders square & arc-capped `SubtractPrism` channels and `DiscArray` cylinders identically to B-Rep.
  - Add CAD integration tests proving watertight manifold STL and exact STEP AP214 cylindrical/arc faces for: (a) Bar rail (square + rounded stadium), (b) DiscArray rail, (c) Discrete circular magnet pockets, all with `StepRabbet` interlocking lip on bottom + top-case.
  - **Delegate check:** `cargo test --manifest-path cad/Cargo.toml`.

- **Lane CMR-1b-2 (`mirrored-half`, Mechanical Edits & Engine):**
  - Implement `SetMagneticRailPlacement` and `ResetMagneticRailPlacement` in `core/crates/mechanical/src/mechanical/edit/`.
  - Wire `MechanicalFeatureKind::MagneticRail` through `core/crates/mirrored-half/` (`reflect::mechanical`, `project`, `ops`) and `core/crates/engine/src/apply/` so linked rails reflect cleanly across split halves, support `Make local`, `Omit`, and `Rejoin`, and commit atomically in one Undo step.
  - Add engine integration tests in `core/crates/engine/tests/mechanical_through_engine.rs` for single-board and mirrored split pairs (both `MagneticRails` and discrete `Magnets`).
  - **Delegate check:** `cargo test -p boardstudio-mirrored-half -p boardstudio-core-mechanical -p boardstudio-core-engine`.

- **Lane CMR-1b-3 (`live_interference::placement_draft`):**
  - Extend `PlacementItem` with `MagneticRail { rail: ResolvedMagneticRail }` and ensure discrete circular `CaseClosureSpec::Magnets` closure sites expose opposed upper/lower pocket Z bands (`MagnetPocketGeometry` or extended `ScrewBoreGeometry`/dedicated `MagnetPocket` variant so discrete circular magnets show true opposed lower+upper pockets in 3D, not a screw through-bore!).
  - Extend `PlacementGeometry` with `MagneticRail(MagneticRailGeometry)` (carrying `profile`, `channel_footprint`, `land_footprint`, `disc_centers`, `lower_z_band`, `upper_z_band`, `land_z_band`) and `MagnetPocket(MagnetPocketGeometry)` (opposed lower/upper cylinder Z bands + pocket/land radius).
  - Add `PlacementObstacleKind::{SiblingMagneticRail, StepLip}` (`"alignment step lip"`).
  - Extend `LiveClearanceSnapshot` (`snapshot.rs`) to capture resolved `magnetic_rails`, step-lip groove band, and magnet closure Z bands.
  - Implement live evaluation (`lowering.rs`, `geometry.rs`, `placement_draft.rs`): obstacle attribution against ports (`"USB-C opening"`), gaskets, PCB, switches, keycaps, case wall, step lip, and sibling rails/pockets; `MirrorPartner::project` for rails & discrete pockets; `regenerate_unpinned` preserving pinned rails/pockets/gaskets; `commit_edits` lowering to single-Undo `ApplyMechanicalEdits` batch.
  - Comprehensive unit tests in `placement_draft_tests.rs`.
  - **Delegate check:** `cargo test -p boardstudio-core-mechanical live_interference`.

- **Coordinator Pass XD (Wave CMR-1 Closeout):**
  - Merge `CMR-1b-1`, `CMR-1b-2`, `CMR-1b-3`; immediately `git worktree remove` all three worktrees; check `df -h .` > 50 GiB.
  - Refresh CAD provider: `python3 scripts/build-web.py --providers-only`.
  - Run `cargo fmt --all --check && python3 scripts/check.py repo tooling && python3 scripts/check.py quick` and `python3 cad/scripts/test-cad-browser.py`.
  - Launch **Read-Only Review #1** (`codex` / `gpt-6.2-sol`, `reasoningEffort: "high"`, `isolation: "shared"`), fix any Blocker/High/Medium findings directly, and re-verify before Wave CMR-2.

### Wave CMR-2 — 3D Live Preview, Placement UX, Settings & Browser Tours (3 Disjoint Worktrees)

- **Lane CMR-2A (Renderer, 3D Proxies, Handles & `PlacementDraftController`):**
  - `renderer/src/wasm/scene.rs`: distinct base material color for `mag-rail-*` and `mag-pocket-*` live proxies; add `live_preview_tests.rs` coverage for opposed upper/lower rail & circular pocket proxies + pose-only updates + explosion groups.
  - `web/crates/case/src/case_live_preview.rs`: build full-size opposed upper/lower 3D proxy meshes (and mirrored partner proxies) for `PlacementGeometry::MagneticRail` (`Bar` box/stadium mesh and `DiscArray` land + disc cylinders) and `PlacementGeometry::MagnetPocket` (opposed lower+upper cylinders), reusing GPU buffers with `Rigid2d`/`Translation` pose-only matrices during drags.
  - `web/crates/case/src/case_handles.rs` & `case_gesture_math.rs`: `ViewerHandleTarget::MagneticRail { rail_id }`, track-constrained `move_magnetic_rail`, clamped `resize_magnetic_rail` / `fill_rail_run`.
  - `web/crates/case/src/case_viewport/placement_draft.rs`, `gesture.rs`, `case_viewport.rs`: wire rail drag, 0.1/1.0 mm track nudging, `set_rail_length`, `fill_rail_run`, `remove_rail`, `ConstructionFingerprint` coverage for `CaseClosureSpec::{Magnets, MagneticRails}` + `magnetic_rails`, stale-draft blocking, single-Undo Apply, and Cancel/Escape camera + visibility restore.
  - **Delegate check:** `cargo test -p boardstudio-renderer -p boardstudio-web-case && cargo check -p boardstudio-renderer --target wasm32-unknown-unknown --all-targets`.

- **Lane CMR-2B (Case Settings UI & `HardwarePlacementPanel`):**
  - `web/crates/case/src/mechanical_settings/visual_cards.rs`: add `CaseSectionDiagram::ClosureMagneticRails` SVG schematic.
  - `web/crates/case/src/mechanical_settings/gasket.rs`:
    - Expand `ClosureKind` to `Screws | Magnets | MagneticRails`.
    - Replace hardcoded `"Ø3.0 × 2.1 mm, 3.0 mm step"` on `Magnets` with live `NumericField` controls (`Diameter`, `Depth`, `Step height`, `Radial clearance`, `Min / half`).
    - Add `MagneticRails` controls using shared `ui-shared` primitives: Profile selector (`Bar strip` / `Circular disc array`), `Strip width / Disc diameter`, `Recess depth`, `Fit clearance`, `Step height`, `End cap` (`Auto` / `Rounded` / `Square` for Bar) or `Disc spacing` (`mm` for DiscArray), plus resolved summary (`"{count} rails · {total_mm:.1} mm · {discs} discs"`).
  - `web/crates/case/src/mechanical_settings/hardware_placement.rs` & `mechanical_settings.rs`:
    - Blocker rows for `"Magnetic rail"` and `"Magnet pocket"` with exact obstacle attribution (`"Left half · Magnetic rail at 42.0, 0.0 · USB-C opening"`).
    - Selected rail controls: X/Y position + `Length (mm)` `NumericField` + `Fill run` / `Pin`/`Unpin` / `Remove` actions; `PlacementDiffSummary` counts length edits as `moved`.
  - `web/crates/case/src/mechanical_pair.rs`: display `MechanicalFeatureKind::MagneticRail` rows with Linked / Local / Omitted / Rejoin parity.
  - **Delegate check:** `cargo test -p boardstudio-web-case && cargo clippy -p boardstudio-web-case --all-targets -- -D warnings`.

- **Lane CMR-2C (Native Integration & Chrome `case-live` / `case-placement` Browser Tours):**
  - `core/tests/gasket_features.rs`: end-to-end Core + prepared CaseIR tests for Bar rails, DiscArray rails, and Discrete circular magnets across single-board and split-mirrored boards.
  - `web/crates/case/src/mechanical_settings/tests.rs`: native integration tests for `ClosureKind` switching (preserving tuned dimensions), rail slide/length/pin/regenerate/stale-recovery/single-Undo Apply/Cancel restore, and discrete circular magnet placement.
  - `scripts/run-drag-browser.py`: extend `case-placement` / `case-live` browser tour to cover switching to Magnetic Rails (`Bar` & `DiscArray`) and discrete circular Magnets, verifying translucent dual-half 3D preview, live drag/nudge into obstacle highlight, length edit, Apply (single Undo), and Cancel/Escape restore.
  - **Delegate check:** `cargo test -p boardstudio_core --test gasket_features && cargo test -p boardstudio-web-case && python3 scripts/test-run-drag-browser.py`.

---

## Non-Negotiable Guardrails & Closeout Gate

1. **Safety & clippy lints:** Keep `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` green across `core/crates/*` and `web/crates/runtime`; zero new UI `Closure::wrap`/`.forget()` leaks (use `ui_shared::DomEventListener`).
2. **UI & theme invariants:** Compose `ui-shared` primitives (`NumericField`, `Select`, `VisualChoiceGrid`, `KeyValueRow`, `Button`); keep `web/tailwind.css` passing `scripts/check-theme-contrast.py` across all 6 Theme × Appearance matrices; never read a `ReactiveSlot` inside its provider; preserve `hidden` + `inert` on inactive tabs/collapsed disclosures.
3. **Layer direction & warm caches:** Zero sideways `-> case` deps or upward `-> workbench::editor_session` imports; retain intra-project warm 3D/CAD caches across scope switches; never call uncached `resolved_mechanical_cached` in pre-paint UI hooks.
4. **Build lock, disk hygiene & tiered verification:**
   - Bind FD 9 explicitly (`exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9`, `export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"`).
   - Immediately `git worktree remove` merged worktrees; keep `> 50 GiB` free on `df -h .`.
   - Wave closeout verification (single authoritative run, no redundant fat-LTO release build or duplicate standalone `case-live`):
     - `cargo fmt --all --check`
     - `python3 scripts/check.py repo tooling`
     - `wasm-pack test --headless --chrome renderer`
     - `python3 scripts/check.py --with-case-live`
   - **Mandatory Read-Only Review #2:** Fresh-context `codex` / `gpt-6.2-sol` (`reasoningEffort: "high"`, `isolation: "shared"`) audit before marking Closeout Done.
