# Case Simplification Campaign — Master Handoff Index

| Field | Value |
| --- | --- |
| **Campaign** | BoardStudio Case Generation Simplification & Unified Live Preview (4 Interlocking Tracks) |
| **Base Commit** | `c52789b3c` |
| **Branch** | `dev` |
| **Status** | **Done** — All 4 Tracks Completed & Verified on `dev` |
| **Plans** | 4 track documents (`2,765` lines total across 17 sequential waves) |

---

## 1. Campaign Goals

Transform BoardStudio's ~120k-line case generation stack from a two-generation hybrid (legacy format-8 fields/regions + ADR-0042 `EnclosureArchitecture`/`BodyOp`, 3 disconnected compiler worlds, 4 overlapping case meshers, and ~9k lines of reverse-engineering live preview) into a **simple, reusable, parametric architecture** that preserves every existing QOL feature and finally delivers **true live 3D preview while editing parametric case dimensions**:

1. **Single parametric model (`EnclosureArchitecture`)** — zero dual-authority flat fields, zero silent split-pair sync drift, typed closure mounts, domain-scoped edits (`formatVersion: 10`, ADR-0043).
2. **Single CAD IR (`BodyOp` + `ExactRing` + `BodyRole`)** — one composable `ShellBuilder`, zero `pending_exact_shells`/`FilletOps` post-DFM hot-swaps, zero legacy `CaseFeature`/`build_regions`/`support_owner.rs` boolean engine.
3. **Unified live preview & continuous parametric editing** — compiler-emitted `LivePlacementContext` (no `BodyOp` scraping), one `PlacementDraft` drag pipeline (including first-class live battery preview + `< 10 ms` `BodyPatch`), and **2 clean `BodyOp` meshing tiers** (`boardstudio-body-preview` in `mechanical-worker` for instant slider/cold/companion preview + `cad/core` Exact B-rep in `cad-worker` for settled analytic edges, STEP, STL, and qualification).
4. **Clean crate boundaries & domain-agnostic CAD kernel** — split `modules` and `electronics` off `mechanical-base`, move `gasket/**` into `mechanical-compilers` (killing `ResolveAuthorAssembly` and unifying gasket closures on `JointSpec`), and evict keyboard domain rules (`MIN_BLIND_ROOF_MM`, `MagnetRail`, typing-wedge cap heuristics) out of `cad/core`.

---

## 2. The Four Track Plans

| Track | Document | Waves | Primary Scope | Key Structural Outcomes |
| --- | --- | --- | --- | --- |
| **Track 1** | [`01-bodyop-ir-cutover.md`](01-bodyop-ir-cutover.md) | 4 (`1A`–`1D`) | `BodyOp`-only IR cutover & unified `ShellBuilder` | Collapses 5 `EnclosureDatums::solve_*` overloads into `DatumSolveInput`; adds `core/crates/mechanical-base/src/mechanical/shell_builder.rs`; deletes `exact_lowering.rs`, `pending_exact_shells`, `FilletOps`, 4 dual-mode dispatchers, `CaseKind`/`CaseFeature`/legacy `CaseBody` fields, `cad/core` `build_regions`/`preview_regions`, and `contracts/rust/src/support_owner.rs` (moving PCB drills to `CasePcbSource::drills`). Expected ~−2,400 to −3,400 prod LOC. |
| **Track 2** | [`02-enclosure-architecture-model-cutover.md`](02-enclosure-architecture-model-cutover.md) | 4 (`2A`–`2D`) | `EnclosureArchitecture`-only model & edit cutover | Bumps `formatVersion: 9 → 10` (ADR-0043; 5 JSON fixtures updated, 0 demo JSON files); deletes 10 legacy `MechanicalConfiguration` fields, `Legacy` ownership, `shared_construction`, `tray_shared`, and `"magnet:"` prefix sniffing; folds `InternalClosureHardware` into `CaseClosureSpec::Screws` (fixing Split 42 screw UI visibility); collapses `MechanicalChange` (82 → 21) & `MechanicalDimension` (52 → 8); extracts gasket-tab mutator to `edit/gasket_tabs.rs`. Expected ~−1,400 to −2,200 prod LOC. |
| **Track 3** | [`03-unified-live-preview.md`](03-unified-live-preview.md) | 5 (`3A`–`3E`) | Unified live preview & continuous parametric sliders | Emits `LivePlacementContext` directly from compiler (`snapshot.rs` 747 → ~130 LOC); retires Wave H direct drag onto single `PlacementDraft` + `HardwareProxySpec`; adds live battery proxy + `ui-shared` battery mesh for `< 10 ms` `BodyPatch`; replaces `case_draft_preview.rs` + `cad/core/src/layered/preview*` (~3.5k LOC) with one `boardstudio-body-preview` Tier 1 mesher inside `mechanical-worker` (covering all 11 `BodyOp`s incl. `SubtractSlopedPocket`/`CrossBore`) + `ParametricSliderField` with 0 Undo spam during drag & 1 commit on release. |
| **Track 4** | [`04-mechanical-base-and-cad-core-debloat.md`](04-mechanical-base-and-cad-core-debloat.md) | 4 (`4A`–`4D`) | `mechanical-base` & `cad/core` de-bloat | Splits `boardstudio-core-modules` (~3.6k prod LOC) and `boardstudio-core-electronics` (~1.7k prod LOC, off `mechanical-worker`'s compile graph); moves `gasket/**` (8.8k prod LOC) to `mechanical-compilers` (killing `ResolveAuthorAssembly`, shrinking `mechanical-base` −55%); unifies gasket screws on `JointSpec`, `BlockerSpec`, alignment lips, 2D helpers, and `BezelProbe`; moves blind-roof/magnet checks to `dfm.rs`, adds `target_normal` on `PerimeterChamfer`, deduplicates `brep3d/geom.rs` & `fx_hash`. |

---

## 3. Recommended Execution Order & Cross-Track Seam Map

Each plan is self-contained and handoff-ready, but executing them in the order below eliminates rework and lets later tracks inherit cleaner files automatically:

```mermaid
flowchart LR
    T2["Track 2: EnclosureArchitecture Model Cutover (2A-2D)"]
    T1["Track 1: BodyOp-Only IR Cutover (1A-1D)"]
    T3["Track 3: Unified Live Preview (3A-3E)"]
    T4["Track 4: De-Bloat mechanical-base & cad/core (4A-4D)"]
    T4A["Optional Fast Win: Wave 4A (modules + electronics split)"]

    T4A -. "zero semantic dep; can run anytime" .-> T2
    T2 --> T1 --> T3 --> T4
```

### Why `Track 2 → Track 1 → Track 3 → Track 4` (with optional early Wave `4A`) Is Cleanest

1. **Track 2 before Track 1 & Track 3:**
   - Track 2 never edits `contracts/rust/src/case.rs` (zero conflict with Track 1).
   - Landing Track 2 first locks in `formatVersion: 10` (ADR-0043), single-authority `EnclosureArchitecture`, typed `ClosureMount`, and slimmed `ConstructionFingerprint` before Track 1 touches compilers and before Track 3 builds `LivePlacementContext` and `MechanicalPreviewPatch`.
   - **Watch-out verified by Track 2:** Keep `downward_travel_mm: 0.1` on the 5 converted `internal-gasket-v1` / `adoption-reachability` v10 fixtures so `cargo test --test gasket_features` passes **without** `BLESS_MECHANICAL_FIXTURES` (proving bit-identical `PreparedCaseIR` geometry).
2. **Track 1 before Track 3:**
   - Track 1 ensures **100% of non-`pcb_source` bodies emit `BodyOp`s directly** via `ShellBuilder`, so Track 3's `boardstudio-body-preview` Tier 1 mesher never needs legacy fallback logic.
   - Track 1 intentionally preserves `CaseBody::{z, thickness, wall_height, wall_thickness}` and `CaseIR::contours` as lightweight metadata (and updates `case_draft_preview.rs` from `CaseKind` → `BodyRole` in Wave `1C`) so the app stays 100% green until Track 3 Wave `3D` deletes `case_draft_preview.rs`.
   - **Verified `contracts/rust/Cargo.toml` detail for Wave `1D`:** `num-rational` is referenced only in `contracts/rust/src/support_owner.rs` (deleted in Wave `1D`) and a single `#[cfg(test)]` helper at `contracts/rust/src/lib.rs:237`. If the replacement `ring_topology.rs` keeps exact rational orientation predicates, keep `num-rational`; if it uses robust float predicates, move `num-rational` to `[dev-dependencies]`.
3. **Track 3 before Track 4 (Waves `4B`–`4D`):**
   - Track 3 Wave `3D` deletes `cad/core/src/layered/preview.rs`, `preview/*` (`preview/ops.rs`, `preview/chamfer.rs`, etc.), and `preview_flat_sheet_mesh` (~3,470 LOC). When Track 4 Wave `4D` runs afterward, `validate_blind_ops_preview` and `preview/chamfer.rs` are **already gone** — Wave `4D` only needs to clean `build.rs` and `brep3d/chamfer.rs`.
   - Track 3 Wave `3A` eliminates `live_interference/snapshot.rs`'s gasket/body scraping and emits `LivePlacementContext` directly; when Track 4 Wave `4B` moves `gasket/**` to `mechanical-compilers`, `live_interference` has minimal coupling to update.
   - **Optional post-Track-3 micro-cleanup:** Once Wave `3D` deletes `case_draft_preview.rs` and Wave `3A` deletes `snapshot.rs`'s body scraping, any remaining shadow metadata fields (`CaseBody::{wall_height, wall_thickness}`, `CaseIR::contours`) can be dropped if no remaining readers exist.
4. **Wave `4A` can optionally run first:**
   - Extracting `boardstudio-core-modules` and `boardstudio-core-electronics` (plus `brep3d/geom.rs` and `fx_hash` deduplication) has **zero semantic dependency** on Tracks 1–3 and immediately speeds up workspace incremental builds and removes `electrical`/`keymap` from `boardstudio-mechanical-worker`.

---

## 4. Shared Campaign Guardrails (Apply to Every Track)

Every track plan embeds these non-negotiable rules from `AGENTS.md` and `CODING_STANDARDS.md`:

- **Shared build lock & temp isolation:** Always bind FD 9 explicitly (`exec 9>"$HOME/.cache/tmp/boardstudio-build.lock" && flock 9`) and export `BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp" PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"`. Isolate Chrome `TMPDIR` per run via `browser_tools`.
- **Worktree & disk discipline:** Parallel lanes run strictly file-disjoint in `isolation: "worktree"` and execute crate-scoped checks only; coordinator runs full `python3 scripts/check.py` (and `python3 scripts/build-web.py --providers-only` after any `cad/` edit, plus `python3 scripts/build-web.py` before browser perf benchmarks) on `dev` after merging. Immediately `git worktree remove` merged worktrees and keep `> 50 GiB` free on `df -h .`.
- **Search & tooling discipline:** Search ONLY inside `/home/chris/01_Projects/ts-boardstudio2`; always use `rg` and `fd` (never `find` or `grep`). Format modified `cad/` files surgically with `rustfmt <files>`.
- **Mandatory invariants:**
  - `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` across `core/crates/*`, `cad/core`, and `web/crates/runtime`.
  - Zero new `Closure::wrap`/`.forget()` UI listeners (`ui_shared::DomEventListener` only); never read a `ReactiveSlot` in its owning component; single-armed `Pending*` guard + `use_drop` cancellation; zero `sleep`/`setTimeout` hacks that push work past `raf2`.
  - Never call uncached `resolved_mechanical_cached` in pre-paint UI hooks; never drop retained same-scope 3D/Case scenes on `Durability::Saving`; retain `WARM_POOL`/`WARM_BASE_SCENE` across `instance_id: None <-> Some(...)` switches; never batch overlapping shapes under `FillRule::EvenOdd`; preserve `frame-outline` diagnostic order before `validate_base_inputs`.
  - Preview geometry never becomes STEP/STL manufacturing export input (ADR-0015 / ADR-0016).
  - Structural hard gates via `docs/plans/clean-slate-reduction/check_reduction.py` (`--check-formatted`, `--must-delete`, `--forbid-symbol`, `--max-file-lines`, word-boundary-anchored `--max-pattern`, `LAYER-DIRECTION`, `<= 0` refactor prod delta floor; use `--relocation-mode same-dir --advisory-test` on hybrid feature+refactor tracks so gates never incentivize line-golfing or test merging; check `ls -lh` byte sizes alongside `wc -l` on minified JSON fixtures).
  - Run a 30-second per-wave `Pass XD` diff check (`git diff --stat <wave-base>..HEAD` + wave-scoped `--forbid-symbol` / `--max-file-lines`) after *every* wave merge, not just at track closeout.
  - Mandatory read-only architectural review (`Crux Alpha` free on intermediate waves; `Claude Opus 5.5 high`, `Codex Sol high`, or `Gemini 4 Neon high` at final closeout, `isolation: "shared"`, zero overlapping Cargo jobs) before closing each track/wave.

---

## 5. Campaign Progress & How to Start Any Track

| Track | Status | Merged HEAD / Notes |
| --- | --- | --- |
| **Track 2** | **Done** | `3c0a0eb29` (`formatVersion: 10`, ADR-0043, `-516` prod LOC, 2,902 tests + `case-live` green) |
| **Track 1** | **Done** | `a2ed567b3` (single `BodyOp` IR, ADR-0044, `-987` prod LOC, 14% relocation, Opus verdict **Yes**) |
| **Track 3** | **Done** | `1e3125e00` (`boardstudio-body-preview` Tier 1 mesher + unified `PlacementDraft` live preview, `-613` prod LOC, all 8 legacy preview files deleted) |
| **Track 4** | **Done** | `1d5b06023` (`boardstudio-core-{modules,electronics}` split, `gasket/**` moved to `mechanical-compilers`, `ResolveAuthorAssembly` deleted, `cad/core` domain eviction + `PerimeterChamfer::target_normal`, `-1` prod LOC, Opus 5.5 review fixes + 2,949 native / 429 CAD / `case-live` / `case-placement` green) |

### Post-Campaign Polish Slices & Track 5

| Slice | Document | Status | Scope |
| --- | --- | --- | --- |
| **Polish Slice 1** | [`05-sloped-chamfer-live-preview.md`](05-sloped-chamfer-live-preview.md) | **Done** | Merged on `dev` (`fd7441572` → `f090cb257`): sloped/post-cut `PerimeterChamfer` in `boardstudio-body-preview`, 0 fallbacks in `parity_and_perf`, wedged `BottomChamferMm` live preview test |
| **Polish Slice 2** | [`06-docs-sync-and-casebody-cleanup.md`](06-docs-sync-and-casebody-cleanup.md) | **Done** | Merged on `dev` (`09a5d2898`, `433ad6291` → `f090cb257`): architecture docs synced, `CaseBody::{wall_height, wall_thickness}` deleted, `push_preview_extrude` & geometry-matched `rewrite_extrude_holes` cleaned up |
| **Track 5** | [`07-track-5-ui-and-mechanical-simplification.md`](07-track-5-ui-and-mechanical-simplification.md) | **Done** | Merged on `dev` (`62f0cd7c1` + `40b11755c` → `e0c8d5717`): **5A** Mechanical Internals (`battery.rs`, `dfm/blind_sweep.rs`, `gasket/internal/closures.rs`, dead prism lowering deleted) & **5B** Case UI & Viewport (`placement_session.rs`, 4 `CaseViewportStage` hooks, dead `case_edit_extra` & uncanceled hole loader deleted, `-736` prod LOC, Opus 5.5 approved) |
| **Placement UX** | [`08-placement-slice-dim-and-toolbar.md`](08-placement-slice-dim-and-toolbar.md) | **Done** | Merged on `dev` (`a8652abb5` + `d8ddb2348` → `41eda6eaf`): exact `"XY"` `sectionZMm` layer slicing, `dimNonSelected`, `HighlightSeverity::{Active,Dim}`, first-class `Edit battery` (`group == 2`), and contextual `CasePlacementToolbarControls` (`Apply`/`Cancel`/`Slice layer`/`±15°`/`Pin`/`Unlink`/`Fill run`/`Remove`) inside `ToolDock` |
| **Battery fit and enclosure height** | [`09-battery-fit-and-enclosure-height.md`](09-battery-fit-and-enclosure-height.md) | **Planned** | New-thread handoff covering live fit parity, component access, maximum height, placement search, heatmap, section view and manufacturing options. Start at 1A in plan 09. |

### Original track kickoff (01–04)

1. Confirm clean checkout on `dev` and verify `df -h .` has `> 50 GiB` free.
2. Open the target track file (`01`–`04`) and check its **Metadata Header** + **Cross-Track Seams** against which tracks have already merged onto `dev`.
3. Copy the **Ready-to-Use Coordinator Kickoff Prompt** from Section 8 of that track file into a fresh coordinator session (defaulting to **Gemini 4 Neon High** or **Muse Wonder 1.0 High** to conserve Claude quota).
4. Call `orchestrator_capabilities` once at kickoff and follow the updated provider table in `docs/agents/model-routing.md` (avoid `Flint 1.1` on Rust refactors; require clean committed worktrees + real test command output per lane).
