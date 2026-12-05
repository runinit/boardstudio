# Performance, Large-Board Scaling & Texture Keycap Legends Plan

**Baseline:** `b443c1ecf` (post Wave 1–2 architecture consolidation)  
**Research:** CodeGraph analysis + read-only performance research by Claude Opus 5.5 High.

## Locked Product Decisions
1. **Keycap STL export:** Blank caps (shell + stem only, no 3D booleaned legend relief), **deduplicated to one STL file per unique keycap geometry** with quantity and key-ID mapping in `keycaps.json`.
2. **3D keycap legends:** Single bundled-font `OffscreenCanvas` 2D texture atlas + one merged roof-decal draw call across Layout, Keycaps, and Case (primary legend only; replaces both 5×7 bitmap strips and `lyon`-tessellated `keycap-legend:` CAD bodies). Printable legend sheet export (SVG/PNG) is deferred.
3. **Stress-test boards:** `Stress 200` (`10×20`, enforced budgets) and `Stress 625` (`25×25`, observational + must-not-crash/OOM) available in native benchmarks and hidden in the browser behind `?fixtures=stress` + `scripts/bench-workspaces.py --stress`.

## Non-Negotiable Guardrails
- Keep `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` green across `core/crates/*`, `web/crates/runtime`, and `web/crates/worker-host`.
- Never coarsen canonical `core/` geometry or silently drop rendered UI features for shader/frame gains.
- Measure every browser gain against a fresh `python3 scripts/build-web.py` release build (`raf1`/`raf2`, `maxLoafMs`, `settleMaxLoafMs`, adjacent-tab `ms`, 3-run medians).
- Base all production optimizations on geometry and scene inputs, verified across Split 42, Studio 60, Stress 200, and Stress 625.

---

## Wave 0 — Measurement, Stress Fixtures & WASM Attribution

### Lane 0A: Native Stress Fixtures & Interactive Edit Benchmarks (Codex / GPT-6.2 Sol)
**Owned files:**
- `core/crates/engine/tests/workspace_perf_bench.rs`
- `core/crates/mechanical/tests/finalize_stage_bench.rs`
- `cad/core/examples/case_export_bench.rs`
- `cad/wasm/src/model/keycaps/print_bench_tests.rs`

**Deliverables:**
1. Add `grid_200()` (`10×20` = 200 keys) and `grid_625()` (`25×25` = 625 keys) synthetic boards using existing helpers (with realistic outlines, switch definitions, keycaps, and gasket/closure configurations).
2. Add native benchmark rows for:
   - `resolve_mechanical`, `preview_pcb`, `resolve_keycaps`, `resolve_electrical`, `build_live_snapshot` at 42 / 200 / 625 keys.
   - Gasket edit & closure edit finalize timings at 42 / 200 / 625 keys.
   - 625-cap mixed-legend print row in `print_bench_tests.rs`.
   - Optional stress IR generation path into `BOARDSTUDIO_CASE_BENCH_DIR` (never committed) for `case_export_bench.rs`.

### Lane 0B: Browser Stress Opt-In, Cold-Boot Timing & Gasket Drag First-Move (Antigravity / Gemini 4 Hydrogen)
**Owned files:**
- `web/crates/workspaces/src/demo_projects.rs` (+ tests)
- `web/crates/workspaces/src/library.rs` (only the `?fixtures=stress` opt-in card toggle)
- `web/src/main.rs` (`bs:boot_*` marks)
- `scripts/bench-workspaces.py` (+ `scripts/test-bench-workspaces.py`)

**Deliverables:**
1. Add `Stress 200` (`10×20`) and `Stress 625` (`25×25`) demo builders hidden behind URL query opt-in `?fixtures=stress` (never shown in the default 3-demo tray).
2. Add lightweight `bs:boot_*` performance marks in `web/src/main.rs` and `--scenario boot` + `--stress` flags in `scripts/bench-workspaces.py` (recording `_bg.wasm` `PerformanceResourceTiming`, boot-to-Library-ready, and Case gasket drag first-Move latency).

### Coordinator 0C: Baselines & Release WASM `twiggy` Attribution
- Merge 0A + 0B, run `python3 scripts/build-web.py`, capture `twiggy top --retained` / `dominators` on a release build with name section, and record Wave 0 baselines across Split 42, Studio 60, Stress 200, and Stress 625 into `.evidence/`.

---

## Wave 1 — Highest-ROI Performance Wins (4 Disjoint Parallel Lanes)

- **Lane 1A (Scratch-canvas adoption + remove redundant `fit()`):**
  - Files: `web/crates/host/src/renderer_host/web.rs`, `web/src/shell/router.rs`, `renderer/src/wasm.rs` (`fit`)
  - Add `SCRATCH_WARMING` adoptable slot so Case claims an in-flight prewarm canvas instead of spawning a second unwarmed WebGL context; skip `fit()` / `apply_state` when initial submit already fitted or `focused_ids` is empty.
  - Expected: Split 42 `settle=0` `first_draw` 84 → ~14 ms, no duplicate `renderer_new`/`warm_programs`, `maxLoafMs` 178 → ~70–90 ms.
- **Lane 1B (Blank-cap deduplicated STL export):**
  - Files: `cad/wasm/src/model/keycaps/{printing,adapter}.rs` (+ tests/bench), `web/crates/runtime/src/runtime/export_bytes.rs`, `web/crates/runtime/src/keycap_package.rs`
  - Drop 0.03 mm booleaned legend relief from printable STLs (`printing::mesh_for_spec` returns cached shell+stem only, keyed by geometry key), deduplicate specs by unique geometry key before CAD dispatch, and emit **one STL per unique keycap geometry** with count + key-ID list in `keycaps.json`.
  - Expected: cold mixed-legend print **2.01 s → tens of ms**; 625-key board exports ~5 unique STLs instead of 625.
- **Lane 1C (Keepout spatial index + probe dedupe):**
  - Files: `core/crates/mechanical/src/mechanical/{keepouts,placement,stages}.rs`
  - Add a spatial grid/AABB index to `KeepoutMap` (replacing linear `entries.iter().all(...)` inside 161×161 grid sampling) and deduplicate the uncached `placement::closures` calls inside `run_bezel_probe` vs `seed_closure_and_suspension_mounts` (bit-identical suggested mounts).
- **Lane 1D (O(N) part-pose & `motion.rs::keycaps()` index + `motion.rs` test split):**
  - Files: `core/crates/kernel/src/matrix/layout/adoption.rs`, `core/crates/kernel/src/matrix/part_anchors.rs`, `core/crates/mechanical/src/mechanical/gasket/internal/motion.rs` (+ new `motion/tests.rs`)
  - Replace O(N²) per-part `part_half_offset` / `is_member_or_companion` matrix scans and `board.part_ids.contains` / `definitions.find` with O(1) indexed lookups; split inline `#[cfg(test)]` out of `motion.rs`.

---

## Wave 2 — Texture Keycap Legends & Remaining LoAFs (3 Disjoint Parallel Lanes)

- **Lane 2A (Single `OffscreenCanvas` 2D legend atlas + merged roof-decal shader):**
  - Move `dish_sag`/`surface_z` into `boardstudio-contracts`, rasterize one bundled-font legend atlas per scene on the host page, render all legends as one merged decal draw call (`renderer/src/wasm/legend.rs`) with alpha-test + section clip, and delete the 5×7 bitmap glyph mesh generator.
- **Lane 2B (Drop `keycap-legend:` CAD bodies):**
  - Remove `keycap-legend:<id>` body generation & `lyon`/TTF from `cad/wasm/src/model/keycaps/{mesh_template,adapter,lettering}.rs` and worker/UI consumers; key CAD keycap template cache by geometry only.
- **Lane 2C (Exact-first CAD draw + keyed Layout-3D idle prefetch):**
  - Skip `sleep(120)` in `case/src/cad_presentation.rs` when no canvas has mounted yet so exact CAD draws first when ready, and idle-prefetch a keyed Layout-3D canvas (`Layout 3D → Case` post-LoAF 55–68 → ~30 ms; `Layout 2D → 3D` LoAF 51–62 → <30 ms).

---

## Wave 3 — Data-Gated Scale & WASM Follow-Ups (Only if Wave 0/1 Data Demands It)
- **3A:** Batch procedural keycaps/housings into merged per-material meshes with per-object pick ranges (625-key 3D frame rate).
- **3B:** Narrow `CaseWorkspace` signal reads (`workspace.rs:164-173`).
- **3C:** Move main-thread artifact export/import calls off the page WASM per 0C `twiggy` table.
- **3D:** Fix any 2D workspace O(N²) `part_ids` hotspots flagged at 200/625 keys.

---

## Wave Status Tracker
- [x] **Wave 0** — Lanes 0A (`705edb42c`), 0B (`21f4c8d78`) + GPU boot (`452 ms`), Stress 200 (`170 ms` open / `334 ms` cold Case), Stress 625 (`402 ms` open / `627 ms` cold Case) & native stress baselines
- [x] **Wave 1** — Lanes 1A (`79fcda336`, `546c6371e`), 1B (`7c09424f6` — Stress 625 print `31,469 → 90.6 ms` / 347×), 1C+1D (`086b5b2d4` — Stress 625 rigid closure `78.5/77.3 → 21.5/4.7 ms` / 16.6× warm, bit-identical digests) + Split 42 `settle=1000` `Layout 2D→3D` & `Layout 3D→Case` LoAFs eliminated (`0.0 ms`) + Sonnet 5.5 High review & Medium fixes
- [x] **Wave 2** — Lanes 2B (`10f4db8bc`, `9669e582d` — dropped `keycap-legend:` CAD bodies, `DejaVuSans.ttf`, `lyon`/`ttf-parser`; `boardstudio_cad_wasm_bg.wasm` now `7,942 KiB` raw / `2,795 KiB` gz), 2A (`c2171f521` — shared `keycap_roof` + `OffscreenCanvas` 2D legend atlas + single-draw-call WebGL2 decal shader, deleted 5×7 `glyph.rs`), Pass XD (`53af03f`), 2C (`98217b089` — exact-first Case CAD + preserved partial `SCRATCH_WARMING` + single-sequence `gasket-drag`) + Opus 5.5 High review fixes (`2e3be6a4` — Blocker B1 V-flip with WebGL2 pixel test, M1/M2/M3/L1/L2/L3/L6/L7) + `{ willReadFrequently: true }` (`bs:scene_packet` `22.1 → 8.6 ms`) & `gasket-drag` pointer-capture fix (`66.8 ms` median). GPU verified: Split 42 `settle=1000` 0.00 ms `postMaxLoafMs`/`settleMaxLoafMs` across all rows; Stress 200 cold Case `333.9 → 263.1 ms` (-21%), `Layout 3D → Keycaps 3D` `45.5 ms` (`0.0 ms` LoAF); Stress 625 cold Case `626.6 → 575.9 ms`, `Layout 3D → Keycaps 3D` `62.4 ms`, zero crash/OOM.
- [ ] **Wave 3** — Data-gated follow-ups
